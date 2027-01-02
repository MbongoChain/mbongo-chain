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
//! **Refusals are paced** (#359). A refusal at step 1 comes after the kernel's
//! handshake and after the accept, so counting it saves nothing on that
//! connection. After [`Limits::refusals`] of them the listener stops accepting
//! for [`Limits::refusal_pause`]. The connections that follow wait in the
//! kernel's queue, where they cost this process nothing, and past that queue
//! the kernel drops them. A node that is connecting waits in the same queue.
//! Connections already open are not touched, and neither is the list.
//!
//! It opens no other way in. The ordinary RPC keeps its own address.

use std::collections::HashMap;
use std::hash::Hash;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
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
use tokio::time::{sleep, timeout_at};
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
    /// Connections refused before any cryptography between two pauses of
    /// [`Limits::refusal_pause`].
    pub refusals: u32,
    /// How long the listener then stops accepting. With [`Limits::refusals`],
    /// it bounds the work that refusing can cost, whatever arrives.
    pub refusal_pause: Duration,
    /// Longest time from acceptance to the first byte of the handshake. It
    /// ends no later than [`Limits::handshake`].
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
    /// Once a node is seen to be no longer authorized, the longest its open
    /// connections live: a request already answered may finish being sent in
    /// that time. Past it the connection is dropped, and a follower whose
    /// answer it held learns nothing, an unknown outcome.
    pub close_grace: Duration,
    /// Longest time a write to an established connection may make no
    /// progress, a follower that does not read its answers for instance. The
    /// connection is then dropped.
    pub write_stall: Duration,
    /// Tests only: how long the task of an accepted connection waits before
    /// it starts, as a busy runtime would make it wait.
    #[cfg(test)]
    pub start_delay: Duration,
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
            // At most 6,400 a second. A full queue, 4,096 on Linux, is then
            // gone through in about a second, and a follower waits 2 s for its
            // connection.
            refusals: 32,
            refusal_pause: Duration::from_millis(5),
            hello: Duration::from_secs(1),
            handshake: Duration::from_secs(3),
            request: Duration::from_secs(15),
            idle: Duration::from_secs(60),
            max_age: Duration::from_secs(600),
            list_poll: Duration::from_millis(250),
            list_stale: Duration::from_secs(1),
            close_grace: Duration::from_millis(250),
            write_stall: Duration::from_secs(5),
            #[cfg(test)]
            start_delay: Duration::ZERO,
        }
    }
}

impl Limits {
    /// The most connections open at once.
    pub fn connections(&self) -> usize {
        self.pending + self.established
    }

    /// The longest an established connection lives, whatever happens on it:
    /// its age, then one request and one answer more.
    pub fn lifetime(&self) -> Duration {
        self.max_age + self.request + self.write_stall
    }
}

/// A pending place is given back by `handshake` after its connection was
/// accepted. The work it covers stops this much earlier, so that its release,
/// which follows, is within that time (A4).
const RELEASE_MARGIN: Duration = Duration::from_millis(50);

/// The two deadlines of a pending connection, both counted from its
/// acceptance, never from when its task started (A4): the first byte of the
/// handshake, and the end of the handshake and of a refusal. The first is
/// never later than the second.
fn pending_deadlines(accepted: Instant, limits: &Limits) -> (Instant, Instant) {
    let end = accepted + limits.handshake.saturating_sub(RELEASE_MARGIN);
    (std::cmp::min(accepted + limits.hello, end), end)
}

/// Whether the client's handshake begins by `by`. A connection whose time
/// is already spent is given up at once, without a look at its bytes.
async fn begins_by(stream: &TcpStream, by: tokio::time::Instant) -> bool {
    if tokio::time::Instant::now() >= by {
        return false;
    }
    let mut first = [0u8; 1];
    matches!(timeout_at(by, stream.peek(&mut first)).await, Ok(Ok(1..)))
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
    /// The list as last read, with the time of that read.
    list: watch::Receiver<Arc<ListSnapshot>>,
    /// Judges a certificate again at each request, with the handshake's clock.
    verifier: Arc<dyn ClientCertVerifier>,
    clock: Arc<dyn TimeProvider>,
    /// The longest a pending place was held since it was last reported, in
    /// microseconds.
    longest_pending: Arc<AtomicU64>,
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
    let first = ListSnapshot {
        list: read_list(path.clone()).await,
        read_at: Instant::now(),
    };
    let (changes, list) = watch::channel(Arc::new(first));
    tokio::spawn(watch_list(path, limits.list_poll, changes));
    let shared = Arc::new(Shared {
        limits,
        backend,
        pending: Slots::new(limits.pending),
        pending_sources: Slots::new(limits.pending_per_source),
        established: Slots::new(limits.established),
        followers: Slots::new(limits.per_follower),
        list,
        verifier: Arc::clone(&config.verifier),
        clock: Arc::clone(&config.tls.time_provider),
        longest_pending: Arc::default(),
        notes: Notes::default(),
    });
    tokio::spawn(report_pending(Arc::downgrade(&shared.longest_pending)));
    let mut refused = 0;
    loop {
        if refused >= limits.refusals {
            refused = 0;
            sleep(limits.refusal_pause).await;
        }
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
            refused += 1;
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
            refused += 1;
            continue;
        };
        let pending = PendingPlace {
            places: Some((all, one)),
            accepted,
            longest: Arc::clone(&shared.longest_pending),
        };
        let (shared, acceptor) = (Arc::clone(&shared), acceptor.clone());
        tokio::spawn(async move {
            #[cfg(test)]
            sleep(shared.limits.start_delay).await;
            serve(&shared, &acceptor, stream, from, accepted, pending).await;
        });
    }
}

/// The list in the file at `path`, or why there is none.
async fn read_list(path: std::path::PathBuf) -> Result<Followers, String> {
    let read = tokio::task::spawn_blocking(move || Followers::read(&path)).await;
    read.unwrap_or_else(|e| Err(e.to_string()))
}

/// The list as one read gave it, or why it gave none, and when that read
/// ended. One value, replaced whole: a request never sees the time of one read
/// with the list of another (MB-309-03).
#[derive(Debug)]
struct ListSnapshot {
    list: Result<Followers, String>,
    read_at: Instant,
}

/// Reads the list at `path` every `poll`. Nothing waits on the file but this
/// task, and it reads once at a time, so one read is the most work a slow disk
/// can hold. Past `list_stale` without a read, no node is accepted: see
/// [`listed`].
async fn watch_list(
    path: std::path::PathBuf,
    poll: Duration,
    changes: watch::Sender<Arc<ListSnapshot>>,
) {
    while !changes.is_closed() {
        sleep(poll).await;
        let now = read_list(path.clone()).await;
        publish(&changes, now, Instant::now());
    }
}

/// Publishes one read. The snapshot is always replaced, so that its time is
/// fresh, and watchers are woken only when the list itself changed, a
/// withdrawal for instance. Returns whether they were.
fn publish(
    changes: &watch::Sender<Arc<ListSnapshot>>,
    list: Result<Followers, String>,
    read_at: Instant,
) -> bool {
    let changed = changes.send_if_modified(|last| {
        let changed = last.list != list;
        *last = Arc::new(ListSnapshot { list, read_at });
        changed
    });
    if changed {
        log::debug!(
            "forwarding: a changed list was read, at {} ms since the Unix epoch",
            epoch_ms()
        );
    }
    changed
}

/// A connection's places before authorization, in all and for its source.
/// Dropped, it gives them back, then records how long it held them: the
/// time recorded includes the release.
struct PendingPlace {
    places: Option<(Slot<()>, Slot<SourceKey>)>,
    accepted: Instant,
    longest: Arc<AtomicU64>,
}

impl Drop for PendingPlace {
    fn drop(&mut self) {
        drop(self.places.take());
        let held = u64::try_from(self.accepted.elapsed().as_micros()).unwrap_or(u64::MAX);
        self.longest.fetch_max(held, Ordering::Relaxed);
    }
}

/// Every 10 s, at debug level, the longest a pending place was held in that
/// time, as the producer measured it: the evidence for A4.
async fn report_pending(longest: std::sync::Weak<AtomicU64>) {
    loop {
        sleep(Duration::from_secs(10)).await;
        let Some(longest) = longest.upgrade() else {
            return;
        };
        let held = longest.swap(0, Ordering::Relaxed);
        if held > 0 {
            log::debug!(
                "forwarding: longest hold of a pending place in the last 10 s: {:.3} ms",
                held as f64 / 1000.0
            );
        }
    }
}

/// One connection, from its handshake to its end.
async fn serve<B: RpcBackend>(
    shared: &Arc<Shared<B>>,
    acceptor: &TlsAcceptor,
    stream: TcpStream,
    from: IpAddr,
    accepted: Instant,
    pending: PendingPlace,
) {
    let notes = &shared.notes;
    let limits = &shared.limits;
    // Every stage before authorization spends the time left from acceptance.
    // A task that starts late gets no fresh time, and one that starts after
    // its deadline gives its places back at once.
    let (hello, deadline) = pending_deadlines(accepted, limits);
    let deadline = tokio::time::Instant::from_std(deadline);
    // Nothing is held for a client that says nothing.
    if !begins_by(&stream, tokio::time::Instant::from_std(hello)).await {
        return notes.warn("forwarding: no handshake began", &from.to_string());
    }
    if tokio::time::Instant::now() >= deadline {
        return notes.warn("forwarding: handshake timed out", &from.to_string());
    }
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
        // Within the same time as the handshake, counted from acceptance.
        let _ = timeout_at(deadline, connection).await;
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
    let io = TokioIo::new(Stalled::new(tls, limits.write_stall));
    let connection = builder.serve_connection(io, TowerToHyperService::new(router));
    tokio::pin!(connection);
    let age = sleep(limits.max_age);
    tokio::pin!(age);
    let end = sleep(limits.lifetime());
    tokio::pin!(end);
    let mut list_changed = shared.list.clone();
    list_changed.borrow_and_update();
    let mut check = tokio::time::interval(limits.list_poll);
    check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut closing: Option<tokio::time::Instant> = None;
    loop {
        let grace = closing.unwrap_or_else(|| tokio::time::Instant::now() + limits.lifetime());
        let revoked = tokio::select! {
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
                false
            }
            () = &mut end => {
                return notes.warn("forwarding: a connection reached its longest life", &from.to_string());
            }
            // A withdrawal wakes this at once. A stale list and an expired
            // certificate are seen at the next check.
            changed = list_changed.changed(), if closing.is_none() => {
                changed.is_err() || !authorized(shared, fingerprint, &chain)
            }
            _ = check.tick(), if closing.is_none() => !authorized(shared, fingerprint, &chain),
            // Whatever its answers are doing: the follower learns nothing more.
            () = tokio::time::sleep_until(grace), if closing.is_some() => {
                log::debug!("forwarding: dropped a connection of a node no longer authorized, at {} ms since the Unix epoch", epoch_ms());
                return;
            }
        };
        if revoked {
            log::debug!("forwarding: closing a connection of a node no longer authorized, at {} ms since the Unix epoch", epoch_ms());
            connection.as_mut().graceful_shutdown();
            closing = Some(tokio::time::Instant::now() + limits.close_grace);
        }
    }
}

fn epoch_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

/// An established connection's stream, whose writes must make progress within
/// `stall` (MB-316-01). A follower that stops reading its answers cannot hold
/// its place: the write fails, the connection ends, and a follower whose
/// answer was lost learns nothing, an unknown outcome.
struct Stalled<T> {
    inner: T,
    stall: Duration,
    waiting: Option<std::pin::Pin<Box<tokio::time::Sleep>>>,
}

impl<T> Stalled<T> {
    fn new(inner: T, stall: Duration) -> Self {
        Self {
            inner,
            stall,
            waiting: None,
        }
    }

    /// After a write that could not proceed: an error once it has waited
    /// `stall`, else wait.
    fn stalled<R>(
        &mut self,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<R>> {
        use std::future::Future;
        let stall = self.stall;
        let waiting = self.waiting.get_or_insert_with(|| Box::pin(sleep(stall)));
        match waiting.as_mut().poll(cx) {
            std::task::Poll::Ready(()) => std::task::Poll::Ready(Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the follower did not read its answer in time",
            ))),
            std::task::Poll::Pending => std::task::Poll::Pending,
        }
    }

    fn progress<R>(
        &mut self,
        polled: std::task::Poll<std::io::Result<R>>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<R>> {
        match polled {
            std::task::Poll::Ready(done) => {
                self.waiting = None;
                std::task::Poll::Ready(done)
            }
            std::task::Poll::Pending => self.stalled(cx),
        }
    }
}

impl<T: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for Stalled<T> {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().inner).poll_read(cx, buf)
    }
}

impl<T: tokio::io::AsyncWrite + Unpin> tokio::io::AsyncWrite for Stalled<T> {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        let polled = std::pin::Pin::new(&mut this.inner).poll_write(cx, buf);
        this.progress(polled, cx)
    }

    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let polled = std::pin::Pin::new(&mut this.inner).poll_flush(cx);
        this.progress(polled, cx)
    }

    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let polled = std::pin::Pin::new(&mut this.inner).poll_shutdown(cx);
        this.progress(polled, cx)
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
    let snapshot = Arc::clone(&shared.list.borrow());
    let since = snapshot.read_at.elapsed();
    if since > shared.limits.list_stale {
        let kind = "forwarding: NO NODE IS ACCEPTED, the list has not been read in time";
        shared.notes.warn(kind, &format!("{since:?} since the last read"));
        return None;
    }
    match &snapshot.list {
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
