//! The producer's forward listener (S3,
//! `docs/architecture/S3_AUTHENTICATED_FORWARDING_PROPOSAL.md` §5): how a
//! follower on another host hands over a transaction (decision D-2, revised).
//!
//! Each connection passes these steps in order, and carries one request:
//!
//! 1. limits, by source address, before any cryptography;
//! 2. TLS 1.3, where the client proves a certificate this producer trusts;
//! 3. the list: that certificate's SHA-256 has to be on it. The list is read
//!    again for each connection, and one that cannot be read accepts no one;
//! 4. [`forward_router`]: two methods, with the producer's ordinary admission.
//!    The list is read once more when the request is complete, so a node that
//!    was withdrawn while its connection was open is refused.
//!
//! It opens no other way in. The ordinary RPC keeps its own address.

use std::collections::HashMap;
use std::hash::Hash;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use mbongo_network::rate_limit::{source_key, InboundRateConfig, RateLimiter, SourceKey};
use mbongo_network::{forward_router, ForwardAccess, RpcBackend};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_rustls::TlsAcceptor;

use crate::backend::forwarder::Notes;
use crate::forward_config::{Fingerprint, Followers, ListenerConfig};

/// What the listener allows at once.
///
/// A follower sends at most 32 transactions at once
/// (`forwarder::MAX_IN_FLIGHT`), each on its own connection. The limits leave
/// it some room for connections that are closing. There is no limit on
/// handshakes as such: a few idle sources could hold it against every follower.
#[derive(Clone, Copy)]
pub struct Limits {
    /// Connections in all.
    pub connections: usize,
    /// Connections from one source address, authenticated or not.
    pub per_source: usize,
    /// Connections of one authorized follower.
    pub per_follower: usize,
    /// New connections, before any cryptography.
    pub rate: InboundRateConfig,
    /// Longest handshake, and longest wait for the request's headers.
    pub handshake: Duration,
    /// Longest time for the request and its answer.
    pub exchange: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connections: 128,
            per_source: 48,
            per_follower: 40,
            rate: InboundRateConfig {
                global_per_second: 256,
                global_burst: 512,
                source_per_second: 64,
                source_burst: 128,
                ..InboundRateConfig::default()
            },
            handshake: Duration::from_secs(5),
            exchange: Duration::from_secs(15),
        }
    }
}

/// How many of something each key holds, up to a limit. A key that holds
/// nothing takes no room.
struct Slots<K> {
    limit: usize,
    held: Arc<Mutex<HashMap<K, usize>>>,
}

/// One slot, given back when dropped.
struct Slot<K: Eq + Hash> {
    key: K,
    held: Arc<Mutex<HashMap<K, usize>>>,
}

impl<K: Eq + Hash + Copy> Slots<K> {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            held: Arc::default(),
        }
    }

    fn take(&self, key: K) -> Option<Slot<K>> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let count = held.get(&key).copied().unwrap_or(0);
        if count >= self.limit {
            return None;
        }
        held.insert(key, count + 1);
        Some(Slot {
            key,
            held: Arc::clone(&self.held),
        })
    }
}

impl<K: Eq + Hash> Drop for Slot<K> {
    fn drop(&mut self) {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = held.get_mut(&self.key) {
            *count -= 1;
            if *count == 0 {
                held.remove(&self.key);
            }
        }
    }
}

struct Shared<B> {
    config: ListenerConfig,
    limits: Limits,
    backend: B,
    total: Slots<()>,
    sources: Slots<SourceKey>,
    followers: Slots<Fingerprint>,
    notes: Notes,
}

/// Serves followers on `listener`. It never returns.
pub async fn run<B: RpcBackend>(
    listener: TcpListener,
    config: ListenerConfig,
    limits: Limits,
    backend: B,
) {
    let acceptor = TlsAcceptor::from(Arc::clone(&config.tls));
    let mut rate = RateLimiter::new(limits.rate, Instant::now());
    let shared = Arc::new(Shared {
        config,
        limits,
        backend,
        total: Slots::new(limits.connections),
        sources: Slots::new(limits.per_source),
        followers: Slots::new(limits.per_follower),
        notes: Notes::default(),
    });
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(e) => {
                // Out of file descriptors, for one: wait for some to close.
                shared.notes.warn("forwarding: cannot accept a connection", &e.to_string());
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        // A connection dropped here has seen no handshake, so the follower
        // knows that nothing was sent.
        let from = peer.ip();
        if rate.try_admit(from, Instant::now()).is_err() {
            shared.notes.warn(
                "forwarding: too many new connections",
                &format!("from {from}"),
            );
            continue;
        }
        let source = source_key(from, limits.rate.ipv6_prefix);
        let (Some(total), Some(one)) = (shared.total.take(()), shared.sources.take(source)) else {
            shared.notes.warn(
                "forwarding: too many open connections",
                &format!("from {from}"),
            );
            continue;
        };
        let (shared, acceptor) = (Arc::clone(&shared), acceptor.clone());
        tokio::spawn(async move {
            let _held = (total, one);
            serve(&shared, &acceptor, stream, from).await;
        });
    }
}

/// One connection, from its handshake to the answer.
async fn serve<B: RpcBackend>(
    shared: &Arc<Shared<B>>,
    acceptor: &TlsAcceptor,
    stream: TcpStream,
    from: IpAddr,
) {
    let notes = &shared.notes;
    let tls = match timeout(shared.limits.handshake, acceptor.accept(stream)).await {
        Ok(Ok(tls)) => tls,
        Ok(Err(e)) => return notes.warn("forwarding: handshake refused", &format!("{from}: {e}")),
        Err(_) => return notes.warn("forwarding: handshake timed out", &from.to_string()),
    };
    // The verifier makes a certificate mandatory. Without one, this ends here.
    let Some(certificate) = tls.get_ref().1.peer_certificates().and_then(<[_]>::first) else {
        return notes.warn("forwarding: no certificate", &from.to_string());
    };
    let fingerprint = Fingerprint::of(certificate);
    let (access, _slot) = authorize(shared, fingerprint, from).await;
    let time = match access {
        ForwardAccess::Granted(_) => shared.limits.exchange,
        // Only an answer is left to give.
        _ => shared.limits.exchange.min(shared.limits.handshake),
    };
    let again = Arc::clone(shared);
    let still_listed = move || {
        let shared = Arc::clone(&again);
        async move { listed(&shared, fingerprint).await.is_some() }
    };
    let connection = http1::Builder::new()
        .keep_alive(false)
        .timer(TokioTimer::new())
        .header_read_timeout(shared.limits.handshake)
        .max_buf_size(16 * 1024)
        .serve_connection(
            TokioIo::new(tls),
            TowerToHyperService::new(forward_router(access, still_listed)),
        );
    if timeout(time, connection).await.is_err() {
        notes.warn("forwarding: a request took too long", &from.to_string());
    }
}

/// The name of the node that holds this certificate, by the list as it is now.
/// An unreadable list names no one.
async fn listed<B: RpcBackend>(shared: &Shared<B>, certificate: Fingerprint) -> Option<String> {
    let path = shared.config.path.clone();
    let read = tokio::task::spawn_blocking(move || Followers::read(&path));
    let list = match timeout(shared.limits.handshake, read).await {
        Ok(Ok(list)) => list,
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("reading it took too long".to_string()),
    };
    match list {
        Ok(list) => list.name_of(certificate).map(str::to_owned),
        Err(e) => {
            let kind = "forwarding: NO NODE IS ACCEPTED, the list cannot be read";
            shared.notes.warn(kind, &e);
            None
        }
    }
}

/// What the holder of this certificate may do.
async fn authorize<B: RpcBackend>(
    shared: &Shared<B>,
    certificate: Fingerprint,
    from: IpAddr,
) -> (ForwardAccess<B>, Option<Slot<Fingerprint>>) {
    let Some(name) = listed(shared, certificate).await else {
        shared.notes.warn(
            "forwarding: a trusted certificate is not accepted",
            &format!("{from}, {certificate}"),
        );
        return (ForwardAccess::NotAuthorized, None);
    };
    let Some(slot) = shared.followers.take(certificate) else {
        let kind = "forwarding: a follower has too many open connections";
        shared.notes.warn(kind, &name);
        return (ForwardAccess::Busy, None);
    };
    log::debug!("forward listener: {name} connected from {from}");
    (ForwardAccess::Granted(shared.backend.clone()), Some(slot))
}

#[cfg(test)]
#[path = "forward_listener_tests.rs"]
mod tests;
