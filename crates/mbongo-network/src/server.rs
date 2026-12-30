use std::future::Future;

use axum::{
    body::{to_bytes, Body},
    extract::State,
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use serde_json::{json, Value};
use tower_http::cors::{Any, CorsLayer};

use crate::rpc::{
    http_status_for_error, location_request, JsonRpcRequest, JsonRpcResponse, RpcBackend,
    RpcErrorCode, SubmitFailure, FORWARDED_HEADER,
};

/// Largest request [`forward_router`] reads, in bytes. The largest valid
/// transaction takes about a third of it.
pub const MAX_FORWARD_REQUEST_BYTES: usize = 64 * 1024;

/// The methods [`forward_router`] serves: what a follower needs, and no more.
pub const FORWARD_METHODS: [&str; 2] = ["submit_transaction", "get_chain_info"];

/// Shared application state holding the backend implementation.
#[derive(Clone)]
pub struct AppState<B: RpcBackend> {
    backend: B,
}

/// Builds an Axum [`Router`] with the JSON-RPC endpoint and CORS middleware.
pub fn router<B: RpcBackend>(backend: B) -> Router {
    let cors = CorsLayer::new()
        .allow_methods([Method::POST])
        .allow_headers(Any)
        .allow_origin(Any);

    Router::new()
        .route("/rpc", post(handle_rpc::<B>))
        .with_state(AppState { backend })
        .layer(cors)
}

/// Binds a TCP listener on `addr` and serves the JSON-RPC router until shutdown.
///
/// # Errors
///
/// Returns an error if the TCP listener cannot bind or if the server fails.
pub async fn serve_on_addr<B: RpcBackend>(
    addr: std::net::SocketAddr,
    backend: B,
) -> anyhow::Result<()> {
    let app = router(backend);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

/// What the producer decided about the node behind one connection.
///
/// Only `Granted` holds the backend, so a refused node cannot reach it.
#[derive(Clone)]
pub enum ForwardAccess<B> {
    /// An authorized node.
    Granted(B),
    /// Its certificate verifies, and it is not on the producer's list.
    NotAuthorized,
    /// An authorized node, with too many connections open.
    Busy,
}

/// The JSON-RPC a producer serves to the nodes that forward to it (S3,
/// `docs/architecture/S3_AUTHENTICATED_FORWARDING_PROPOSAL.md` §5), over a
/// connection whose peer is already authenticated. One router per connection.
///
/// It serves [`FORWARD_METHODS`], one request at a time, with no batch and no
/// CORS. Every transaction counts as a forwarded one: [`FORWARDED_HEADER`] is
/// not read here, so forging it or leaving it out changes nothing.
///
/// `still_listed` is asked once the whole request has arrived, just before the
/// backend is. The connection may have been open for a while by then, and the
/// node withdrawn meanwhile. A refusal of that kind also ends the connection.
///
/// `withdrawn` ends when the node stops being authorized. A request still
/// waiting for the backend then gets the same refusal, and the backend's work is
/// dropped. That is only true to say because the producer's admission can be
/// dropped at its lock waits alone, and does the rest without a pause: dropped,
/// it admitted nothing. A request that the backend has finished is answered as
/// it went. Nothing admitted is taken back.
///
/// A connection can carry several requests. Each has `request_time`, from its
/// headers to its answer. A request past that has no answer: `abort` is
/// notified, and the caller ends the connection. An answer of failure would be
/// wrong, because the transaction may have been admitted meanwhile.
///
/// Once `last` is set, each answer says `Connection: close`, so the client
/// opens a new connection for its next request. Closing a connection without
/// that word could cross a request already on its way, whose outcome would be
/// unknown.
pub fn forward_router<B, F, L, W, M>(
    access: ForwardAccess<B>,
    still_listed: F,
    withdrawn: W,
    request_time: std::time::Duration,
    abort: std::sync::Arc<tokio::sync::Notify>,
    last: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Router
where
    B: RpcBackend,
    F: Fn() -> L + Clone + Send + Sync + 'static,
    L: Future<Output = bool> + Send + 'static,
    W: Fn() -> M + Clone + Send + Sync + 'static,
    M: Future<Output = ()> + Send + 'static,
{
    Router::new()
        .route("/rpc", post(handle_forward::<B, F, L, W, M>))
        .with_state(ForwardState {
            access,
            still_listed,
            withdrawn,
            request_time,
            abort,
            last,
        })
}

/// What [`forward_router`] gives each request.
#[derive(Clone)]
struct ForwardState<B, F, W> {
    access: ForwardAccess<B>,
    still_listed: F,
    withdrawn: W,
    request_time: std::time::Duration,
    abort: std::sync::Arc<tokio::sync::Notify>,
    last: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

async fn handle_forward<B, F, L, W, M>(
    State(state): State<ForwardState<B, F, W>>,
    body: Body,
) -> Response
where
    B: RpcBackend,
    F: Fn() -> L + Clone + Send + Sync + 'static,
    L: Future<Output = bool> + Send + 'static,
    W: Fn() -> M + Clone + Send + Sync + 'static,
    M: Future<Output = ()> + Send + 'static,
{
    let abort = std::sync::Arc::clone(&state.abort);
    let last = std::sync::Arc::clone(&state.last);
    let answer = tokio::time::timeout(state.request_time, answer_forward(state, body)).await;
    if let Ok(mut answer) = answer {
        if last.load(std::sync::atomic::Ordering::SeqCst) {
            let close = axum::http::HeaderValue::from_static("close");
            answer.headers_mut().insert(axum::http::header::CONNECTION, close);
        }
        return answer;
    }
    abort.notify_one();
    std::future::pending().await
}

async fn answer_forward<B, F, L, W, M>(state: ForwardState<B, F, W>, body: Body) -> Response
where
    B: RpcBackend,
    F: Fn() -> L + Clone + Send + Sync + 'static,
    L: Future<Output = bool> + Send + 'static,
    W: Fn() -> M + Clone + Send + Sync + 'static,
    M: Future<Output = ()> + Send + 'static,
{
    // The body is read before anything is answered, and bounded. An answer
    // sent over an unread body can be lost when the connection closes.
    let ForwardState {
        access,
        still_listed,
        withdrawn,
        ..
    } = state;
    let body = to_bytes(body, MAX_FORWARD_REQUEST_BYTES).await;
    let request = body.ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let id = request.as_ref().and_then(|r| r.get("id")).cloned();
    let refuse = |status, code, message: &str, failure: Option<SubmitFailure>| {
        let data = failure.map(|f| json!({ "kind": f.as_str() }));
        (
            status,
            Json(JsonRpcResponse::error(id.clone(), code, message, data)),
        )
            .into_response()
    };
    let not_authorized = || {
        let mut answer = refuse(
            StatusCode::FORBIDDEN,
            RpcErrorCode::InternalError,
            "this node is not authorized to forward transactions",
            Some(SubmitFailure::NotAuthorized),
        );
        // Nothing more on this connection.
        answer.headers_mut().insert(
            axum::http::header::CONNECTION,
            "close".parse().expect("a header value"),
        );
        answer
    };
    let backend = match access {
        ForwardAccess::Granted(backend) => backend,
        ForwardAccess::NotAuthorized => return not_authorized(),
        ForwardAccess::Busy => {
            return refuse(
                StatusCode::SERVICE_UNAVAILABLE,
                RpcErrorCode::InternalError,
                "too many connections from this node: nothing was admitted",
                Some(SubmitFailure::ProducerError),
            )
        }
    };
    // An object only: `JsonRpcRequest` could also be read from an array, and
    // an array is a batch.
    let Some(request) = request.filter(Value::is_object) else {
        return refuse(
            StatusCode::BAD_REQUEST,
            RpcErrorCode::InvalidRequest,
            "expected one JSON-RPC request object, of at most 64 KiB",
            None,
        );
    };
    let method = request.get("method").and_then(Value::as_str).unwrap_or_default();
    if !FORWARD_METHODS.contains(&method) {
        return refuse(
            StatusCode::NOT_FOUND,
            RpcErrorCode::MethodNotFound,
            "this listener serves submit_transaction and get_chain_info only",
            None,
        );
    }
    // Made before the last check: it checks again as it starts.
    let withdrawn = withdrawn();
    if !still_listed().await {
        return not_authorized();
    }
    // Finished work wins a tie: its answer is the truth.
    let answer = tokio::select! {
        biased;
        answer = process_single(&backend, request, true) => answer,
        () = withdrawn => return not_authorized(),
    };
    let status = answer.error.as_ref().map_or(StatusCode::OK, |e| http_status_for_error(e.code));
    (status, Json(answer)).into_response()
}

async fn handle_rpc<B: RpcBackend>(
    State(state): State<AppState<B>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let forwarded = headers.contains_key(FORWARDED_HEADER);
    let response = if let Some(arr) = body.as_array() {
        let mut responses = Vec::new();
        for item in arr {
            responses.push(process_single(&state.backend, item.clone(), forwarded).await);
        }
        Json(Value::Array(
            responses
                .into_iter()
                .map(|r| {
                    serde_json::to_value(&r).unwrap_or_else(|e| {
                        // Fallback: return a JSON-RPC error object as Value
                        let fallback = JsonRpcResponse::error(
                            r.id.clone(),
                            RpcErrorCode::InternalError,
                            format!("Internal serialization error: {e}"),
                            None,
                        );
                        // This should never fail, but if it does, return a minimal error object
                        serde_json::to_value(fallback).unwrap_or_else(|_| {
                            serde_json::json!({
                                "jsonrpc": "2.0",
                                "error": {
                                    "code": -32603,
                                    "message": "Internal error: failed to serialize error response"
                                },
                                "id": r.id
                            })
                        })
                    })
                })
                .collect(),
        ))
        .into_response()
    } else {
        let resp = process_single(&state.backend, body, forwarded).await;
        let status = if let Some(err) = &resp.error {
            http_status_for_error(err.code)
        } else {
            StatusCode::OK
        };
        (status, Json(resp)).into_response()
    };

    response
}

#[allow(clippy::too_many_lines)]
async fn process_single<B: RpcBackend>(
    backend: &B,
    raw: Value,
    forwarded: bool,
) -> JsonRpcResponse {
    let req: JsonRpcRequest = match serde_json::from_value(raw.clone()) {
        Ok(r) => r,
        Err(err) => {
            let id = raw.get("id").cloned();
            return JsonRpcResponse::error(
                id,
                RpcErrorCode::ParseError,
                format!("parse error: {err}"),
                None,
            );
        }
    };

    if req.jsonrpc != "2.0" || req.method.is_empty() {
        return JsonRpcResponse::error(
            req.id.clone(),
            RpcErrorCode::InvalidRequest,
            "Invalid request: missing fields or wrong jsonrpc version",
            None,
        );
    }

    match req.method.as_str() {
        "ping" => match backend.ping().await {
            Ok(p) => JsonRpcResponse::success(req.id.clone(), json!(p)),
            Err(e) => JsonRpcResponse::error(
                req.id.clone(),
                RpcErrorCode::InternalError,
                e.to_string(),
                None,
            ),
        },
        "get_block_height" => match backend.get_block_height().await {
            Ok(h) => JsonRpcResponse::success(req.id.clone(), json!(h)),
            Err(e) => JsonRpcResponse::error(
                req.id.clone(),
                RpcErrorCode::InternalError,
                e.to_string(),
                None,
            ),
        },
        "submit_transaction" => {
            let Some(params) = req.params else {
                return JsonRpcResponse::error(
                    req.id.clone(),
                    RpcErrorCode::InvalidParams,
                    "missing params",
                    None,
                );
            };
            let tx: mbongo_core::Transaction = match serde_json::from_value(params) {
                Ok(t) => t,
                Err(e) => {
                    return JsonRpcResponse::error(
                        req.id.clone(),
                        RpcErrorCode::InvalidParams,
                        format!("invalid transaction: {e}"),
                        None,
                    )
                }
            };
            let submitted = if forwarded {
                backend.submit_forwarded_transaction(tx).await
            } else {
                backend.submit_transaction(tx).await
            };
            match submitted {
                Ok(hash) => JsonRpcResponse::success(req.id.clone(), json!(hash)),
                Err(e) => JsonRpcResponse::error(
                    req.id.clone(),
                    RpcErrorCode::InternalError,
                    e.to_string(),
                    Some(json!({ "kind": e.submit_failure().as_str() })),
                ),
            }
        }
        "produce_block" => match backend.produce_block().await {
            Ok(hash) => JsonRpcResponse::success(req.id.clone(), json!(hash)),
            Err(e) => JsonRpcResponse::error(
                req.id.clone(),
                RpcErrorCode::InternalError,
                e.to_string(),
                None,
            ),
        },
        "get_latest_block_hash" => match backend.get_latest_block_hash().await {
            Ok(hash) => JsonRpcResponse::success(req.id.clone(), json!(hash)),
            Err(e) => JsonRpcResponse::error(
                req.id.clone(),
                RpcErrorCode::InternalError,
                e.to_string(),
                None,
            ),
        },
        "get_block_by_height" => {
            let Some(params) = req.params else {
                return JsonRpcResponse::error(
                    req.id.clone(),
                    RpcErrorCode::InvalidParams,
                    "missing params",
                    None,
                );
            };
            let height: u64 = match serde_json::from_value(
                params.get("height").cloned().unwrap_or(params.clone()),
            ) {
                Ok(h) => h,
                Err(e) => {
                    return JsonRpcResponse::error(
                        req.id.clone(),
                        RpcErrorCode::InvalidParams,
                        format!("invalid height: {e}"),
                        None,
                    )
                }
            };
            match backend.get_block_by_height(height).await {
                Ok(block) => JsonRpcResponse::success(req.id.clone(), block),
                Err(e) => JsonRpcResponse::error(
                    req.id.clone(),
                    RpcErrorCode::InternalError,
                    e.to_string(),
                    None,
                ),
            }
        }
        // No parameters (RFC 0006 §7). Like the other parameterless methods,
        // any `params` is ignored.
        "get_chain_info" => match backend.get_chain_info().await {
            Ok(info) => JsonRpcResponse::success(req.id.clone(), info.to_json()),
            Err(e) => JsonRpcResponse::error(
                req.id.clone(),
                RpcErrorCode::InternalError,
                e.to_string(),
                None,
            ),
        },
        // The backend, and so the store, is reached only with a valid hash
        // (RFC 0007 §5.2).
        "get_transaction_location" => {
            let Some(hash) = location_request(req.params.as_ref()) else {
                return JsonRpcResponse::error(
                    req.id.clone(),
                    RpcErrorCode::InvalidParams,
                    "params must be an object with one member, `hash`: 0x and 64 lowercase \
                     hex characters",
                    None,
                );
            };
            match backend.get_transaction_location(hash).await {
                Ok(location) => JsonRpcResponse::success(req.id.clone(), location.to_json(&hash)),
                Err(e) => JsonRpcResponse::error(
                    req.id.clone(),
                    RpcErrorCode::InternalError,
                    e.to_string(),
                    Some(json!({ "reason": e.as_str() })),
                ),
            }
        }
        _ => JsonRpcResponse::error(
            req.id.clone(),
            RpcErrorCode::MethodNotFound,
            format!("Method not found: {}", req.method),
            None,
        ),
    }
}
