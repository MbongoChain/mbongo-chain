//! The producer's forward listener (S3,
//! `docs/architecture/S3_AUTHENTICATED_FORWARDING_PROPOSAL.md` §5): how a
//! follower on another host hands over a transaction (decision D-2, revised).
//!
//! Each connection passes these steps in order, and carries one request:
//!
//! 1. limits, by source address, before any cryptography;
//! 2. TLS 1.3, where the client proves a certificate this producer trusts;
//! 3. the list: that certificate's SHA-256 has to be on it. The list file is
//!    read every [`Limits::list_poll`], and one that cannot be read accepts no
//!    one;
//! 4. [`forward_router`]: two methods, with the producer's ordinary admission.
//!    The list is checked once more when each request is complete, so a node
//!    that was withdrawn while its connection was open is refused.
//!
//! **Two budgets, never shared** (SEC-01,
//! `docs/architecture/S3_FORWARD_LISTENER_ADMISSION_PROPOSAL.md`). A connection
//! is *pending* from its acceptance until its certificate is on the list, and
//! *established* after that. Pending connections have [`Limits::pending`]
//! places, [`Limits::pending_per_source`] for one source address. Established
//! ones have [`Limits::established`], [`Limits::per_follower`] for one
//! certificate. A connection that moves takes its established place first, and
//! only then gives its pending one back, so the connections open are never more
//! than the two budgets together. One that is refused keeps its pending place
//! until it ends.
//!
//! An established connection carries one request after another, so a follower
//! that is connected does not need a handshake to forward. It ends:
//!
//! - when it has been idle for [`Limits::idle`];
//! - at [`Limits::max_age`]: the next answer says `Connection: close`, so the
//!   follower never sends on a connection that is closing. An idle one is left
//!   to the follower's own idle limit, which is shorter;
//! - when its certificate leaves the list, within [`Limits::list_poll`]: at
//!   once, finishing a request in progress within [`Limits::request`]. A
//!   request that crosses that closing is reported as of unknown outcome, never
//!   as refused.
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
use rustls::pki_types::CertificateDer;
use rustls::server::danger::ClientCertVerifier;
use rustls::time_provider::TimeProvider;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::time::{sleep, timeout, timeout_at};
use tokio_rustls::TlsAcceptor;

use crate::backend::forwarder::Notes;
use crate::forward_config::{Fingerprint, Followers, ListenerConfig};

/// What the listener allows, and for how long.
///
/// A follower sends at most [`crate::backend::forwarder::MAX_SECURE_CONNECTIONS`]
/// requests at once, over as many reused connections. Its own budget leaves
/// room for connections that are closing.
#[derive(Clone, Copy)]
pub struct Limits {
    /// Connections that have not yet shown a listed certificate, in all.
    pub pending: usize,
    /// Of those, from one source address.
    pub pending_per_source: usize,
    /// Connections of listed followers, in all.
    pub established: usize,
    /// Of those, with one certificate.
    pub per_follower: usize,
    /// New connections, before any cryptography.
    pub rate: InboundRateConfig,
    /// Longest wait for the first byte of the handshake.
    pub hello: Duration,
    /// Longest time from acceptance to the end of the handshake, and to read
    /// the list.
    pub handshake: Duration,
    /// Longest time for one request's body and its answer.
    pub request: Duration,
    /// Longest wait for the next request on an established connection.
    pub idle: Duration,
    /// Age at which an established connection is told to end, at its next
    /// answer. A new one goes through a full handshake again. The certificate's
    /// dates are also checked at each request, so an expiry does not wait for
    /// this.
    pub max_age: Duration,
    /// How often the list file is read. A withdrawal takes effect within this
    /// time, and the time the read takes.
    pub list_poll: Duration,
    /// Age past which the list last read is not trusted: no node is accepted
    /// until a read completes. A stalled disk then stops forwarding rather
    /// than keep a withdrawn node in.
    pub list_stale: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            pending: 48,
            pending_per_source: 4,
            established: 80,
            per_follower: 8,
            rate: InboundRateConfig {
                global_per_second: 256,
                global_burst: 512,
                source_per_second: 64,
                source_burst: 128,
                ..InboundRateConfig::default()
            },
            hello: Duration::from_secs(1),
            handshake: Duration::from_secs(3),
            request: Duration::from_secs(15),
            idle: Duration::from_secs(60),
            max_age: Duration::from_secs(600),
            list_poll: Duration::from_millis(250),
            list_stale: Duration::from_secs(1),
        }
    }
}

impl Limits {
    /// The most connections open at once.
    pub fn connections(&self) -> usize {
        self.pending + self.established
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
    limits: Limits,
    backend: B,
    pending: Slots<()>,
    pending_sources: Slots<SourceKey>,
    established: Slots<()>,
    followers: Slots<Fingerprint>,
    /// The list, as the file last held it, or why it could not be read.
    list: watch::Receiver<Arc<Result<Followers, String>>>,
    /// When the last read of the list ended, well or not.
    read_at: Arc<Mutex<Instant>>,
    /// Judges a certificate again at each request, with the handshake's clock.
    verifier: Arc<dyn ClientCertVerifier>,
    clock: Arc<dyn TimeProvider>,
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
    let path = config.path.clone();
    let mut rate = RateLimiter::new(limits.rate, Instant::now());
    let first = read_list(path.clone()).await;
    let read_at = Arc::new(Mutex::new(Instant::now()));
    let (changes, list) = watch::channel(Arc::new(first));
    tokio::spawn(watch_list(
        path,
        limits.list_poll,
        changes,
        Arc::clone(&read_at),
    ));
    let shared = Arc::new(Shared {
        limits,
        backend,
        pending: Slots::new(limits.pending),
        pending_sources: Slots::new(limits.pending_per_source),
        established: Slots::new(limits.established),
        followers: Slots::new(limits.per_follower),
        list,
        read_at,
        verifier: Arc::clone(&config.verifier),
        clock: Arc::clone(&config.tls.time_provider),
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
        let accepted = Instant::now();
        let pending = (shared.pending.take(()), shared.pending_sources.take(source));
        let (Some(all), Some(one)) = pending else {
            shared.notes.warn(
                "forwarding: too many connections waiting for a handshake",
                &format!("from {from}"),
            );
            continue;
        };
        let (shared, acceptor) = (Arc::clone(&shared), acceptor.clone());
        tokio::spawn(async move {
            serve(&shared, &acceptor, stream, from, accepted, (all, one)).await;
        });
    }
}

/// The list in the file at `path`, or why there is none.
async fn read_list(path: std::path::PathBuf) -> Result<Followers, String> {
    let read = tokio::task::spawn_blocking(move || Followers::read(&path)).await;
    read.unwrap_or_else(|e| Err(e.to_string()))
}

/// Reads the list at `path` every `poll`, and publishes it when it changes.
/// Nothing waits on the file but this task, and it reads once at a time, so
/// one read is the most work a slow disk can hold. Past `list_stale` without a
/// read, no node is accepted: see [`listed`].
async fn watch_list(
    path: std::path::PathBuf,
    poll: Duration,
    changes: watch::Sender<Arc<Result<Followers, String>>>,
    read_at: Arc<Mutex<Instant>>,
) {
    while !changes.is_closed() {
        sleep(poll).await;
        let now = read_list(path.clone()).await;
        *read_at.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
        changes.send_if_modified(|list| {
            let changed = **list != now;
            if changed {
                *list = Arc::new(now);
            }
            changed
        });
    }
}

type Pending = (Slot<()>, Slot<SourceKey>);

/// One connection, from its handshake to its end.
async fn serve<B: RpcBackend>(
    shared: &Arc<Shared<B>>,
    acceptor: &TlsAcceptor,
    stream: TcpStream,
    from: IpAddr,
    accepted: Instant,
    pending: Pending,
) {
    let notes = &shared.notes;
    let limits = &shared.limits;
    // Nothing is held for a client that says nothing.
    let mut first = [0u8; 1];
    if !matches!(
        timeout(limits.hello, stream.peek(&mut first)).await,
        Ok(Ok(1..))
    ) {
        return notes.warn("forwarding: no handshake began", &from.to_string());
    }
    let deadline = tokio::time::Instant::from_std(accepted + limits.handshake);
    let tls = match timeout_at(deadline, acceptor.accept(stream)).await {
        Ok(Ok(tls)) => tls,
        Ok(Err(e)) => return notes.warn("forwarding: handshake refused", &format!("{from}: {e}")),
        Err(_) => return notes.warn("forwarding: handshake timed out", &from.to_string()),
    };
    // The verifier makes a certificate mandatory. Without one, this ends here.
    let Some(certificate) = tls.get_ref().1.peer_certificates().and_then(<[_]>::first) else {
        return notes.warn("forwarding: no certificate", &from.to_string());
    };
    let fingerprint = Fingerprint::of(certificate);
    let chain: Arc<[CertificateDer<'static>]> = tls.get_ref().1.peer_certificates().map_or_else(
        || Arc::from([]),
        |all| all.iter().map(|c| c.clone().into_owned()).collect(),
    );
    let (again, chain_again) = (Arc::clone(shared), Arc::clone(&chain));
    let still_listed = move || {
        let (shared, chain) = (Arc::clone(&again), Arc::clone(&chain_again));
        async move { authorized(&shared, fingerprint, &chain) }
    };
    let (again, chain_again) = (Arc::clone(shared), Arc::clone(&chain));
    let withdrawn = move || {
        let (shared, chain) = (Arc::clone(&again), Arc::clone(&chain_again));
        let mut changes = shared.list.clone();
        changes.borrow_and_update();
        async move {
            // A change wakes it at once; staleness and expiry, at the poll.
            while authorized(&shared, fingerprint, &chain) {
                tokio::select! {
                    changed = changes.changed() => if changed.is_err() { return },
                    () = sleep(shared.limits.list_poll) => {}
                }
            }
        }
    };
    let (access, established) = authorize(shared, fingerprint, from);
    let mut builder = http1::Builder::new();
    builder.timer(TokioTimer::new()).max_buf_size(16 * 1024);
    let Some(established) = established else {
        // Refused: one answer, on the pending budget, and the connection ends.
        builder.keep_alive(false).header_read_timeout(limits.handshake);
        let last = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let router = forward_router(
            access,
            still_listed,
            withdrawn,
            limits.handshake,
            Arc::default(),
            last,
        );
        let connection =
            builder.serve_connection(TokioIo::new(tls), TowerToHyperService::new(router));
        let _ = timeout(limits.handshake, connection).await;
        drop(pending);
        return;
    };
    // Established: its own budget is held, so the pending place goes back.
    drop(pending);
    let _established = established;
    builder.keep_alive(true).header_read_timeout(limits.idle);
    let abort = Arc::new(tokio::sync::Notify::new());
    let last = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let router = forward_router(
        access,
        still_listed,
        withdrawn,
        limits.request,
        Arc::clone(&abort),
        Arc::clone(&last),
    );
    let connection = builder.serve_connection(TokioIo::new(tls), TowerToHyperService::new(router));
    tokio::pin!(connection);
    let age = sleep(limits.max_age);
    tokio::pin!(age);
    let mut list_changed = shared.list.clone();
    list_changed.borrow_and_update();
    let mut closing: Option<tokio::time::Instant> = None;
    loop {
        let grace = closing.unwrap_or_else(|| tokio::time::Instant::now() + limits.max_age);
        tokio::select! {
            _ = &mut connection => return,
            // A request took too long: the follower cannot be told what
            // happened, so it is told nothing.
            () = abort.notified() => {
                return notes.warn("forwarding: a request took too long", &from.to_string());
            }
            () = &mut age, if !last.load(std::sync::atomic::Ordering::SeqCst) => {
                // Said in the next answer. Until then the connection serves as
                // before, and the idle limit ends one that stays unused.
                last.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            changed = list_changed.changed(), if closing.is_none() => {
                if changed.is_err() || listed(shared, fingerprint).is_none() {
                    connection.as_mut().graceful_shutdown();
                    closing = Some(tokio::time::Instant::now() + limits.request);
                }
            }
            () = tokio::time::sleep_until(grace), if closing.is_some() => {
                return notes.warn("forwarding: a request took too long", &from.to_string());
            }
        }
    }
}

/// Whether a request from this certificate may go to the producer now: it is
/// on the list as last read, and its dates are valid by the handshake's clock.
/// The handshake checked the rest of the certificate, and nothing else changes
/// while the node runs.
fn authorized<B: RpcBackend>(
    shared: &Shared<B>,
    certificate: Fingerprint,
    chain: &[CertificateDer<'static>],
) -> bool {
    let Some((leaf, rest)) = chain.split_first() else {
        return false;
    };
    let Some(now) = shared.clock.current_time() else {
        return false;
    };
    if let Err(e) = shared.verifier.verify_client_cert(leaf, rest, now) {
        shared.notes.warn(
            "forwarding: a certificate is no longer valid",
            &e.to_string(),
        );
        return false;
    }
    listed(shared, certificate).is_some()
}

/// The name of the node that holds this certificate, by the list as it was
/// last read. An unreadable list, or one not read in time, names no one.
fn listed<B: RpcBackend>(shared: &Shared<B>, certificate: Fingerprint) -> Option<String> {
    let read_at = *shared.read_at.lock().unwrap_or_else(PoisonError::into_inner);
    if read_at.elapsed() > shared.limits.list_stale {
        let kind = "forwarding: NO NODE IS ACCEPTED, the list has not been read in time";
        shared.notes.warn(
            kind,
            &format!("{:?} since the last read", read_at.elapsed()),
        );
        return None;
    }
    let list = Arc::clone(&shared.list.borrow());
    match &*list {
        Ok(list) => list.name_of(certificate).map(str::to_owned),
        Err(e) => {
            let kind = "forwarding: NO NODE IS ACCEPTED, the list cannot be read";
            shared.notes.warn(kind, e);
            None
        }
    }
}

/// The places that an established connection holds.
type Established = (Slot<()>, Slot<Fingerprint>);

/// What the holder of this certificate may do, and, if it is listed, the
/// places of an established connection.
fn authorize<B: RpcBackend>(
    shared: &Shared<B>,
    certificate: Fingerprint,
    from: IpAddr,
) -> (ForwardAccess<B>, Option<Established>) {
    let Some(name) = listed(shared, certificate) else {
        shared.notes.warn(
            "forwarding: a trusted certificate is not accepted",
            &format!("{from}, {certificate}"),
        );
        return (ForwardAccess::NotAuthorized, None);
    };
    let (Some(one), Some(all)) = (
        shared.followers.take(certificate),
        shared.established.take(()),
    ) else {
        let kind = "forwarding: a follower has too many open connections";
        shared.notes.warn(kind, &name);
        return (ForwardAccess::Busy, None);
    };
    log::debug!("forward listener: {name} connected from {from}");
    (
        ForwardAccess::Granted(shared.backend.clone()),
        Some((all, one)),
    )
}

#[cfg(test)]
#[path = "forward_listener_tests.rs"]
mod tests;
