//! The verifier as a service on loopback, and the client that asks it.
//!
//! Requests are signed as for a provider ([`crate::provider::auth`]), for this
//! verifier alone, and only listed accounts are served
//! ([`crate::provider::access`]). The question and the answer arrive in the
//! request, are held in memory for the time of the check, and are written
//! nowhere by this service.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use mbongo_core::{Address, ChainId};
use reqwest::Url;

use crate::chain::ChainClient;
use crate::clock::{Clock, SystemClock};
use crate::data_plane::LocalKey;
use crate::mvp::client::random_bytes;
use crate::private_transport::PrivateEndpoint;
use crate::provider::access::Consumers;
use crate::provider::auth::{
    self, sign_request, verify_request, AuthHeaders, Received, SignedRequest,
};
use crate::provider::service::ErrorBody;

use super::assess::{check_evidence, Evidence, Refusal, Verifier};
use super::report::{Report, SignedReport};

/// The one route.
pub const VERIFY_PATH: &str = "/v1/verify";
/// Largest request.
const MAX_BODY_BYTES: usize = 512 * 1024;
/// Requests held: the one that computes, and those behind it.
const MAX_WAITING: usize = 8;
/// Longest wait for a report.
pub const REPORT_TIMEOUT: Duration = Duration::from_secs(900);

struct Inner<C> {
    verifier: Verifier,
    chain: C,
    callers: Consumers,
    /// Request identifiers seen, with the end of their window.
    seen: Mutex<HashMap<(Address, [u8; 16]), u64>>,
    places: tokio::sync::Semaphore,
    turn: tokio::sync::Mutex<()>,
}

/// The service. Cheap to clone.
pub struct VerifierService<C> {
    inner: Arc<Inner<C>>,
}

impl<C> Clone for VerifierService<C> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

type Denied = (StatusCode, String);

fn denied(status: StatusCode, code: &str) -> Denied {
    (status, code.to_owned())
}

fn error(status: StatusCode, code: &str) -> Response {
    let body = ErrorBody {
        error: code.to_owned(),
    };
    (status, Json(body)).into_response()
}

impl<C: ChainClient + Clone + Send + Sync + 'static> VerifierService<C> {
    /// A service over `verifier`, for the accounts in `callers`.
    pub fn new(verifier: Verifier, chain: C, callers: Consumers) -> Self {
        Self {
            inner: Arc::new(Inner {
                verifier,
                chain,
                callers,
                seen: Mutex::new(HashMap::new()),
                places: tokio::sync::Semaphore::new(MAX_WAITING),
                turn: tokio::sync::Mutex::new(()),
            }),
        }
    }

    /// The router.
    pub fn router(&self) -> Router {
        Router::new()
            .route(VERIFY_PATH, post(verify_route::<C>))
            .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
            .with_state(self.clone())
    }

    fn authorize(&self, uri: &Uri, headers: &HeaderMap, body: &[u8]) -> Result<(), Denied> {
        if uri.query().is_some() {
            return Err(denied(StatusCode::BAD_REQUEST, "AUTH_QUERY_NOT_ALLOWED"));
        }
        let h = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
        let now = SystemClock.now();
        let verified = verify_request(
            AuthHeaders {
                address: h(auth::HEADER_ADDRESS),
                recipient: h(auth::HEADER_RECIPIENT),
                issued_at: h(auth::HEADER_ISSUED_AT),
                expires_at: h(auth::HEADER_EXPIRES_AT),
                request_id: h(auth::HEADER_REQUEST_ID),
                signature: h(auth::HEADER_SIGNATURE),
            },
            Received {
                provider: self.inner.verifier.address(),
                method: "POST",
                path: uri.path(),
                body,
                now,
            },
        )
        .map_err(|e| denied(StatusCode::UNAUTHORIZED, &e.to_string()))?;
        match self.inner.callers.find(&verified.signer) {
            Ok(Some(_)) => {}
            Ok(None) => return Err(denied(StatusCode::FORBIDDEN, "CALLER_NOT_AUTHORIZED")),
            Err(e) => {
                log::error!("verifier: nobody is accepted: {e}");
                return Err(denied(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "CALLERS_UNAVAILABLE",
                ));
            }
        }
        let mut seen = self
            .inner
            .seen
            .lock()
            .map_err(|_| denied(StatusCode::SERVICE_UNAVAILABLE, "VERIFIER_FAILED"))?;
        seen.retain(|_, end| *end >= now);
        if seen
            .insert((verified.signer, verified.request_id), verified.expires_at)
            .is_some()
        {
            return Err(denied(StatusCode::UNAUTHORIZED, "AUTH_REPLAYED"));
        }
        Ok(())
    }

    async fn verify(&self, body: &[u8]) -> Response {
        let Ok(evidence) = serde_json::from_slice::<Evidence>(body) else {
            return error(StatusCode::BAD_REQUEST, "INVALID_REQUEST");
        };
        let Ok(_place) = self.inner.places.try_acquire() else {
            return error(StatusCode::TOO_MANY_REQUESTS, "VERIFIER_BUSY");
        };
        // One at a time: a second request in the same engine is another environment.
        let _turn = self.inner.turn.lock().await;
        let assessed = self
            .inner
            .verifier
            .assess(&self.inner.chain, &evidence, || SystemClock.now())
            .await;
        match assessed {
            Ok(report) => Json(report).into_response(),
            Err(e @ Refusal::Evidence(_)) => {
                error(StatusCode::UNPROCESSABLE_ENTITY, &e.to_string())
            }
            Err(e) => error(StatusCode::SERVICE_UNAVAILABLE, &e.to_string()),
        }
    }
}

async fn verify_route<C: ChainClient + Clone + Send + Sync + 'static>(
    State(service): State<VerifierService<C>>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err((status, code)) = service.authorize(&uri, &headers, &body) {
        return error(status, &code);
    }
    // On its own: a caller that leaves does not stop a run half-way.
    tokio::spawn(async move { service.verify(&body).await })
        .await
        .unwrap_or_else(|_| error(StatusCode::SERVICE_UNAVAILABLE, "VERIFIER_FAILED"))
}

/// Why no report came. **None of these is a verification.**
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RequestError {
    /// The evidence does not hold together on the caller's own chain.
    #[error("{0}")]
    Evidence(#[from] Refusal),
    /// Off loopback, or not an address.
    #[error("VERIFIER_INSECURE_URL")]
    InsecureUrl,
    /// No answer.
    #[error("VERIFIER_UNREACHABLE")]
    Unreachable,
    /// It refused, with its code.
    #[error("VERIFIER_REFUSED: {0}")]
    Refused(String),
    /// A report that is not the expected verifier's, or not about this task.
    #[error("{0}")]
    Report(#[from] super::report::ReportError),
}

/// Asks `verifier` at `base` about one job, and checks its report against the
/// caller's own chain. Loopback only.
pub async fn request_report<C: ChainClient>(
    base: &str,
    verifier: Address,
    key: &LocalKey,
    chain: &C,
    chain_id: ChainId,
    evidence: &Evidence,
) -> Result<(SignedReport, Report), RequestError> {
    let url = Url::parse(base).map_err(|_| RequestError::InsecureUrl)?;
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    let loopback = host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
    if url.scheme() != "http" || !loopback {
        return Err(RequestError::InsecureUrl);
    }
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(REPORT_TIMEOUT)
        .build()
        .map_err(|_| RequestError::Unreachable)?;
    let base = base.trim_end_matches('/').to_owned();
    let way = PrivateEndpoint {
        address: verifier,
        base,
        http,
    };
    request_report_at(&way, key, chain, chain_id, evidence).await
}

/// The same, over a way already established: straight to a verifier on this
/// computer, or through a gateway that cannot read the question, the answer or
/// the report.
pub async fn request_report_at<C: ChainClient>(
    way: &PrivateEndpoint,
    key: &LocalKey,
    chain: &C,
    chain_id: ChainId,
    evidence: &Evidence,
) -> Result<(SignedReport, Report), RequestError> {
    let verifier = way.address;
    let subject = check_evidence(chain, chain_id, evidence).await?.subject;
    let body = serde_json::to_vec(evidence).map_err(|_| RequestError::Unreachable)?;
    let now = SystemClock.now();
    let headers = sign_request(
        key,
        &SignedRequest {
            recipient: verifier,
            method: "POST",
            path: VERIFY_PATH,
            body: &body,
            issued_at: now,
            expires_at: now + 60,
            request_id: random_bytes::<16>(),
        },
    );
    let mut request = way.http.post(format!("{}{VERIFY_PATH}", way.base));
    for (name, value) in headers {
        request = request.header(name, value);
    }
    let response = request.body(body).send().await.map_err(|_| RequestError::Unreachable)?;
    if !response.status().is_success() {
        let status = response.status().as_u16();
        let code = response.json::<ErrorBody>().await;
        return Err(RequestError::Refused(
            code.map_or_else(|_| format!("HTTP_{status}"), |b| b.error),
        ));
    }
    let signed: SignedReport = response.json().await.map_err(|_| RequestError::Unreachable)?;
    let report = signed.verify(verifier, &subject)?;
    Ok((signed, report))
}
