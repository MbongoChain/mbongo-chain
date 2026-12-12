//! Forwarding of submitted transactions to the block producer (S3 PR 3,
//! `docs/architecture/S3_TRANSACTION_SERVICE_DESIGN.md` §2 and §3).
//!
//! A node that is not the producer holds no transaction. It sends each one to
//! the producer's JSON-RPC, once, and answers with the producer's hash or with
//! the class of the failure ([`SubmitFailure`]). It never retries: a retry is
//! the client's decision, and for an unknown outcome the client has to look at
//! the chain first.
//!
//! There are two routes, and neither ever stands in for the other (S1 plan,
//! decision D-2):
//!
//! - [`Forwarder::loopback`]: plain HTTP to the producer's ordinary RPC, on
//!   this host. That RPC has no authentication and serves `produce_block`, so
//!   any other address is refused at start;
//! - [`Forwarder::secure`]: TLS 1.3 to the producer's forward listener, with a
//!   certificate on each side (`forward_config`).

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use mbongo_core::{ChainId, Hash, Transaction};
use mbongo_network::rpc::{BackendError, SubmitFailure, FORWARDED_HEADER};
use reqwest::redirect::Policy;
use serde_json::{json, Value};
use tokio::sync::Semaphore;
use tokio::time::Instant;

/// Forwards in flight at once. One more is refused, not queued.
pub const MAX_IN_FLIGHT: usize = 32;
/// Requests to the producer's forward listener at once. A forward waits for
/// its turn, within its deadline.
pub const MAX_SECURE_REQUESTS: usize = 2;
/// Connections kept idle for reuse. With the requests in progress, a follower
/// holds at most [`MAX_SECURE_CONNECTIONS`]. The client may open a new
/// connection when a reused one is not ready yet, and drops it after: the
/// listener's 8 places per follower leave room for those.
const SECURE_IDLE_CONNECTIONS: usize = 2;
/// Connections a follower holds in the usual course: those in use and those
/// kept idle.
pub const MAX_SECURE_CONNECTIONS: usize = MAX_SECURE_REQUESTS + SECURE_IDLE_CONNECTIONS;
/// How long an idle connection is kept. Shorter than the listener's own limit,
/// so the follower closes first.
const SECURE_IDLE: Duration = Duration::from_secs(30);
/// Longest answer read from the producer, in bytes.
pub const MAX_RESPONSE_BYTES: usize = 64 * 1024;
/// Longest message passed on from the producer, in characters.
const MAX_MESSAGE_CHARS: usize = 1024;
/// Longest wait for a connection, within the total deadline.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// What [`BackendError`] puts before its message. Removed from the producer's
/// message, so that passing it on does not repeat it.
const ERROR_PREFIX: &str = "internal backend error: ";

/// Least time between two log lines of one kind.
const NOTE_EVERY: Duration = Duration::from_secs(10);

/// Warnings that others can cause, written at most once every [`NOTE_EVERY`]
/// for each kind. One kind never hides another.
#[derive(Default)]
pub(crate) struct Notes(Mutex<HashMap<&'static str, (std::time::Instant, u64)>>);

impl Notes {
    /// Warns of `kind`, with `detail`.
    pub(crate) fn warn(&self, kind: &'static str, detail: &str) {
        let now = std::time::Instant::now();
        let quiet = {
            let mut kinds = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            match kinds.get_mut(kind) {
                Some((last, quiet)) if now.duration_since(*last) < NOTE_EVERY => {
                    *quiet = quiet.saturating_add(1);
                    return;
                }
                _ => kinds.insert(kind, (now, 0)).map_or(0, |(_, quiet)| quiet),
            }
        };
        log::warn!("{kind}: {detail} ({quiet} more of these since the last line)");
    }
}

/// The route to the producer.
pub struct Forwarder {
    url: reqwest::Url,
    http: reqwest::Client,
    /// Total time for one submission, the network check included.
    timeout: Duration,
    /// The network this node runs. The producer must run the same one.
    chain_id: ChainId,
    /// Whether the target answered with this `chain_id` since the last time
    /// it failed to answer properly.
    same_chain: AtomicBool,
    permits: Semaphore,
    /// On the secure route, the connections a forward may use at once.
    connections: Option<Semaphore>,
    notes: Notes,
}

/// Why a request to the target gave no JSON-RPC answer.
enum NoAnswer {
    /// No connection: the target saw nothing.
    NotSent(String),
    /// The request may have arrived.
    Unknown(String),
    /// Something answered, but not a JSON-RPC server within the limits.
    Bad(String),
}

/// One JSON-RPC answer, checked for its envelope only.
enum Answer {
    Result(Value),
    Error {
        kind: Option<String>,
        message: String,
    },
}

impl Forwarder {
    /// A route to the producer whose JSON-RPC is at `url`, for a node of the
    /// network `chain_id`. Nothing is sent before the first submission.
    ///
    /// # Errors
    ///
    /// If `url` is not `http://<loopback address>[:port]/rpc`, with no
    /// credentials, query or fragment.
    pub fn loopback(url: &str, timeout: Duration, chain_id: ChainId) -> Result<Self, String> {
        let url = loopback_rpc_url(url)?;
        Self::build(reqwest::Client::builder(), url, timeout, chain_id)
    }

    /// A route to the producer's forward listener at `url`, for a node of the
    /// network `chain_id`. `tls` carries this node's certificate and whom it
    /// trusts (`forward_config::ProducerEndpoint`). Nothing is sent before the
    /// first submission, and nothing ever without TLS.
    ///
    /// # Errors
    ///
    /// If the HTTP client cannot be built.
    pub fn secure(
        url: reqwest::Url,
        tls: rustls::ClientConfig,
        timeout: Duration,
        chain_id: ChainId,
    ) -> Result<Self, String> {
        // Connections are kept and reused: a connected follower needs no
        // handshake to forward. A request is sent only on a connection that
        // works; if one closed before the request left, the client opens
        // another, and nothing was sent twice.
        let builder = reqwest::Client::builder()
            .use_preconfigured_tls(tls)
            .https_only(true)
            .pool_max_idle_per_host(SECURE_IDLE_CONNECTIONS)
            .pool_idle_timeout(SECURE_IDLE);
        let mut route = Self::build(builder, url, timeout, chain_id)?;
        route.connections = Some(Semaphore::new(MAX_SECURE_REQUESTS));
        Ok(route)
    }

    fn build(
        builder: reqwest::ClientBuilder,
        url: reqwest::Url,
        timeout: Duration,
        chain_id: ChainId,
    ) -> Result<Self, String> {
        // The loopback route opens a connection for each request. Its pool is
        // set below; a later setting of the secure route's is kept.
        let builder = if builder_has_pool(&url) {
            builder
        } else {
            builder.pool_max_idle_per_host(0)
        };
        let http = builder
            .connect_timeout(CONNECT_TIMEOUT.min(timeout / 2))
            .redirect(Policy::none())
            .no_proxy()
            .http1_only()
            .build()
            .map_err(|e| format!("cannot build the HTTP client: {e}"))?;
        Ok(Self {
            url,
            http,
            timeout,
            chain_id,
            same_chain: AtomicBool::new(false),
            permits: Semaphore::new(MAX_IN_FLIGHT),
            connections: None,
            notes: Notes::default(),
        })
    }

    /// The target, for the operator.
    pub fn target(&self) -> &str {
        self.url.as_str()
    }

    /// Sends `tx`, whose canonical hash is `hash`, to the producer, once.
    /// `Ok` means that the producer answered with that hash: it admitted the
    /// transaction, holds it pending, or has it in a block.
    pub async fn submit(&self, tx: &Transaction, hash: &Hash) -> Result<String, BackendError> {
        let Ok(_permit) = self.permits.try_acquire() else {
            return Err(BackendError::submission(
                SubmitFailure::NotDelivered,
                format!("too many transactions being forwarded (max {MAX_IN_FLIGHT})"),
            ));
        };
        let deadline = Instant::now() + self.timeout;
        self.check_chain(deadline).await?;
        let outcome = self.call("submit_transaction", Some(json!(tx)), deadline).await;
        let result = read_submission(outcome, hash);
        if let Err(e) = &result {
            // After an answer that did not come from a healthy producer, ask
            // again which network the target runs before the next transaction.
            if !matches!(
                e.submit_failure(),
                SubmitFailure::Rejected | SubmitFailure::AlreadyIncluded
            ) {
                self.same_chain.store(false, Ordering::Relaxed);
            }
            log::debug!("forward of {hash} failed: {e}");
        }
        result
    }

    /// Refuses unless the target runs this node's network. No transaction has
    /// been sent yet, so no failure here leaves its outcome in doubt.
    async fn check_chain(&self, deadline: Instant) -> Result<(), BackendError> {
        if self.same_chain.load(Ordering::Relaxed) {
            return Ok(());
        }
        let misrouted = |why: String| {
            BackendError::submission(
                SubmitFailure::Misrouted,
                format!("the configured producer RPC {why}"),
            )
        };
        let answer = match self.call("get_chain_info", None, deadline).await {
            Ok(answer) => answer,
            Err(NoAnswer::NotSent(why) | NoAnswer::Unknown(why)) => {
                return Err(BackendError::submission(
                    SubmitFailure::NotDelivered,
                    format!("the producer did not answer: {why}"),
                ));
            }
            Err(NoAnswer::Bad(why)) => return Err(misrouted(format!("is not a node: {why}"))),
        };
        let info = match answer {
            Answer::Result(info) => info,
            Answer::Error { kind, message } => {
                return Err(match kind.as_deref() {
                    Some("not_authorized") => not_authorized(),
                    Some("producer_error") => BackendError::submission(
                        SubmitFailure::NotDelivered,
                        format!("the producer did not take it: {}", shorten(&message)),
                    ),
                    _ => misrouted("does not say which network it runs".to_string()),
                })
            }
        };
        let ours = format!("0x{}", self.chain_id);
        match info.get("chain_id").and_then(Value::as_str) {
            Some(theirs) if theirs == ours => {
                self.same_chain.store(true, Ordering::Relaxed);
                Ok(())
            }
            _ => Err(misrouted(format!("does not run this network ({ours})"))),
        }
    }

    /// One request, and one answer or the reason there is none.
    async fn call(
        &self,
        method: &str,
        params: Option<Value>,
        deadline: Instant,
    ) -> Result<Answer, NoAnswer> {
        // On the secure route, one of the few connections. Nothing is sent
        // while waiting for it.
        let _connection = match &self.connections {
            Some(connections) => {
                let wait = tokio::time::timeout_at(deadline, connections.acquire()).await;
                match wait {
                    Ok(Ok(permit)) => Some(permit),
                    _ => return Err(NoAnswer::NotSent("no connection free in time".to_string())),
                }
            }
            None => None,
        };
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(NoAnswer::NotSent("deadline passed".to_string()));
        }
        let mut body = json!({ "jsonrpc": "2.0", "method": method, "id": 1 });
        if let Some(params) = params {
            body["params"] = params;
        }
        let mut response = self
            .http
            .post(self.url.clone())
            .header(FORWARDED_HEADER, "1")
            .timeout(left)
            .json(&body)
            .send()
            .await
            .map_err(|e| {
                if let Some(why) = tls_reason(&e) {
                    // For the operator, who alone can act on it.
                    self.notes.warn("TLS with the producer failed", &why);
                }
                if e.is_connect() {
                    NoAnswer::NotSent("no connection".to_string())
                } else if e.is_timeout() {
                    NoAnswer::Unknown("timed out".to_string())
                } else {
                    NoAnswer::Unknown("connection lost".to_string())
                }
            })?;
        if response.status().is_redirection() {
            return Err(NoAnswer::Bad("it answered with a redirect".to_string()));
        }
        // The status is not read further: the node answers a refused
        // submission with 500 and a JSON-RPC error.
        let mut bytes = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    if bytes.len() + chunk.len() > MAX_RESPONSE_BYTES {
                        return Err(NoAnswer::Bad("its answer is too large".to_string()));
                    }
                    bytes.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Err(_) => return Err(NoAnswer::Unknown("the answer was cut off".to_string())),
            }
        }
        read_envelope(&bytes).ok_or_else(|| NoAnswer::Bad("it is not JSON-RPC".to_string()))
    }
}

/// Whether the route to `url` keeps connections: the secure one does. The
/// loopback route opens one for each request, because a pooled connection that
/// the producer's ordinary RPC closed meanwhile would blur "not sent" and
/// "unknown", and that RPC has no limit on connections to protect.
fn builder_has_pool(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
}

/// `http://<loopback address>[:port]/rpc`, or why not.
fn loopback_rpc_url(text: &str) -> Result<reqwest::Url, String> {
    let refuse = |why: &str| Err(format!("invalid --producer-rpc-url: {why}"));
    let Ok(url) = reqwest::Url::parse(text) else {
        return refuse("not a URL");
    };
    // The text itself is never printed: a URL can carry credentials.
    if !url.username().is_empty() || url.password().is_some() {
        return refuse("it must not carry credentials");
    }
    if url.scheme() != "http" {
        return refuse("expected http://");
    }
    let host = url.host_str().unwrap_or_default();
    let ip = host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>();
    if !ip.is_ok_and(|ip| ip.is_loopback()) {
        return refuse(
            "the host must be a loopback address, e.g. 127.0.0.1: the producer's RPC has no \
             authentication, so it must not be used across hosts",
        );
    }
    if url.path() != "/rpc" || url.query().is_some() || url.fragment().is_some() {
        return refuse("the path must be /rpc, with no query or fragment");
    }
    Ok(url)
}

/// The JSON-RPC 2.0 answer to request 1, if `bytes` is one.
fn read_envelope(bytes: &[u8]) -> Option<Answer> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    if value.get("jsonrpc")? != "2.0" || value.get("id")? != 1 {
        return None;
    }
    match (value.get("result"), value.get("error")) {
        (Some(result), None) => Some(Answer::Result(result.clone())),
        (None, Some(error)) => {
            error.get("code")?.as_i64()?;
            let kind = error.get("data").and_then(|d| d.get("kind"));
            Some(Answer::Error {
                kind: kind.and_then(Value::as_str).map(str::to_string),
                message: error.get("message")?.as_str()?.to_string(),
            })
        }
        _ => None,
    }
}

/// What the producer's answer says about the transaction `hash`.
fn read_submission(outcome: Result<Answer, NoAnswer>, hash: &Hash) -> Result<String, BackendError> {
    let hash = hash.to_string();
    let (failure, message) = match outcome {
        Ok(Answer::Result(Value::String(theirs))) if theirs == hash => return Ok(hash),
        Ok(Answer::Result(_)) => (
            SubmitFailure::BadResponse,
            "the producer answered with another hash".to_string(),
        ),
        Ok(Answer::Error { kind, message }) => {
            let failure = match kind.as_deref() {
                // A node that names no class refused it.
                None | Some("rejected") => SubmitFailure::Rejected,
                Some("already_included") => SubmitFailure::AlreadyIncluded,
                Some("producer_error") => SubmitFailure::ProducerError,
                Some("misrouted") => SubmitFailure::Misrouted,
                Some("not_authorized") => return Err(not_authorized()),
                // A producer gives no other class, so this proves nothing.
                Some(_) => SubmitFailure::BadResponse,
            };
            (failure, shorten(&message))
        }
        Err(NoAnswer::NotSent(why)) => (
            SubmitFailure::NotDelivered,
            format!("the transaction did not reach the producer: {why}"),
        ),
        Err(NoAnswer::Unknown(why)) => (
            SubmitFailure::OutcomeUnknown,
            format!("the producer may or may not hold the transaction: {why}"),
        ),
        Err(NoAnswer::Bad(why)) => (
            SubmitFailure::BadResponse,
            format!("the producer's answer proves nothing: {why}"),
        ),
    };
    Err(BackendError::submission(failure, message))
}

/// The producer's message, bounded, and without the prefix this node adds.
fn shorten(message: &str) -> String {
    let message = message.strip_prefix(ERROR_PREFIX).unwrap_or(message);
    message.chars().take(MAX_MESSAGE_CHARS).collect()
}

fn not_authorized() -> BackendError {
    BackendError::submission(
        SubmitFailure::NotAuthorized,
        "the producer does not accept this node: the transaction was not admitted, and an \
         operator has to act",
    )
}

/// What TLS says about a failed request, if TLS is why it failed. It can name
/// certificates, and never holds a key.
fn tls_reason(error: &reqwest::Error) -> Option<String> {
    let mut next: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(error) = next {
        if let Some(tls) = error.downcast_ref::<rustls::Error>() {
            return Some(tls.to_string());
        }
        // An I/O error skips the error it wraps, and gives that one's source.
        next = match error.downcast_ref::<std::io::Error>().and_then(std::io::Error::get_ref) {
            Some(inner) => Some(inner),
            None => error.source(),
        };
    }
    None
}

#[cfg(test)]
#[path = "forwarder_tests.rs"]
mod tests;
