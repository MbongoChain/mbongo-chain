use async_trait::async_trait;
use axum::{
    extract::{Path, Query, State},
    http::Method,
    response::IntoResponse,
    routing::get,
    Json, Router,
};
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::json;
use thiserror::Error;
use tower_http::cors::{Any, CorsLayer};
use utoipa::OpenApi;

/// Backend trait that REST handlers delegate to for chain data access.
#[async_trait]
pub trait ApiBackend: Clone + Send + Sync + 'static {
    /// Returns the most recent blocks, up to `limit`.
    async fn list_blocks(&self, limit: u32) -> Result<Vec<BlockSummary>, ApiError>;
    /// Returns full details for the block identified by `hash`.
    async fn get_block(&self, hash: String) -> Result<BlockDetail, ApiError>;
    /// Returns the transaction identified by `hash`.
    async fn get_transaction(&self, hash: String) -> Result<Transaction, ApiError>;
    /// Returns account state for the given `address`.
    async fn get_account(&self, address: String) -> Result<Account, ApiError>;
    /// Returns the current validator set.
    async fn list_validators(&self) -> Result<Vec<Validator>, ApiError>;
    /// Returns what this node says of itself now.
    async fn node_status(&self) -> Result<NodeStatus, ApiError>;
    /// Returns what this node knows of the transaction `hash`. An unknown one
    /// is an answer, not an error.
    async fn transaction_status(&self, hash: String) -> Result<TransactionStatus, ApiError>;
}

/// Errors produced by REST API operations.
#[derive(Debug, Error)]
pub enum ApiError {
    /// The requested resource does not exist.
    #[error("not found")]
    NotFound,
    /// The caller supplied invalid input.
    #[error("invalid input: {0}")]
    Invalid(String),
    /// An unexpected internal failure.
    #[error("internal error: {0}")]
    Internal(String),
}

/// Abbreviated block data returned by the list endpoint.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BlockSummary {
    /// Hex-encoded block hash.
    pub hash: String,
    /// Block height (zero-indexed).
    pub height: u64,
    /// Unix timestamp of block production.
    pub timestamp: u64,
}

/// Full block metadata returned by the detail endpoint.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BlockDetail {
    /// Hex-encoded block hash.
    pub hash: String,
    /// Block height (zero-indexed).
    pub height: u64,
    /// Unix timestamp of block production.
    pub timestamp: u64,
    /// Hex-encoded hash of the parent block.
    pub parent_hash: String,
    /// Number of transactions included in this block.
    pub tx_count: u32,
}

/// A single transaction with optional inclusion metadata.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Transaction {
    /// Hex-encoded transaction hash.
    pub hash: String,
    /// Sender address.
    pub from: String,
    /// Recipient address, if any.
    pub to: Option<String>,
    /// Transferred value as a decimal string.
    pub value: String,
    /// Hash of the block containing this transaction, if confirmed.
    pub block_hash: Option<String>,
    /// Height of the block containing this transaction, if confirmed.
    pub block_height: Option<u64>,
}

/// Account balance and nonce snapshot.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Account {
    /// Hex-encoded account address.
    pub address: String,
    /// Current balance as a decimal string.
    pub balance: String,
    /// Number of transactions sent from this account.
    pub nonce: u64,
}

/// Validator status entry.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Validator {
    /// Hex-encoded validator address.
    pub address: String,
    /// Voting power weight.
    pub voting_power: u64,
    /// Current status label (e.g. `"active"`, `"jailed"`).
    pub status: String,
}

/// What a node says of itself. It speaks for this node only, and nothing in it
/// is a statement about the network.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct NodeStatus {
    /// `"producer"` or `"follower"`.
    pub role: String,
    /// Whether the node can do its work now. A producer: it may produce. A
    /// follower: it has a peer. It does not say that a follower is at the tip,
    /// which a node cannot know.
    pub ready: bool,
    /// Why it is not ready: `catching_up`, `production_stopped`,
    /// `operator_needed` or `no_peers`.
    pub not_ready: Vec<String>,
    /// Whether it takes transactions: a producer, or a follower with a route
    /// to one. It does not say that the route works.
    pub accepts_transactions: bool,
    /// Height of the last block this node committed.
    pub height: u64,
    /// Hex-encoded hash of that block.
    pub head_hash: String,
    /// Connected peers.
    pub peers: u64,
    /// The highest height a connected peer reported, if one did. Unverified:
    /// any peer can report any height.
    pub unverified_peer_height: Option<u64>,
    /// This node's mempool. A follower's stays empty.
    pub mempool: MempoolStatus,
    /// Transactions that left the mempool and were not in a block, by reason,
    /// since the node started.
    pub evictions: BTreeMap<String, u64>,
    /// Transactions sent to the producer, by outcome, since the node started.
    pub forwards: BTreeMap<String, u64>,
    /// Unix time of the last one the producer accepted.
    pub last_forwarded_at: Option<u64>,
}

/// How full the mempool is.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct MempoolStatus {
    /// Transactions pending.
    pub pending: u64,
    /// The most it takes.
    pub max_pending: u64,
}

/// What this node knows of one transaction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct TransactionStatus {
    /// Hex-encoded transaction hash.
    pub hash: String,
    /// `included`: in a block this node committed. `pending`: in this node's
    /// mempool, which is no promise of inclusion. `forwarded`: the producer
    /// had it at `forwarded_at`, and may have dropped it since.
    /// `outcome_unknown`: it was sent, and the producer may or may not have it.
    /// `forward_failed`: no attempt that this node remembers was admitted.
    /// `evicted`: it left this node's mempool and was not in a block.
    /// `unknown`: this node knows nothing of it, which is not proof that it
    /// does not exist.
    pub status: String,
    /// Why, for `evicted` and `forward_failed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Unix time, for `forwarded`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forwarded_at: Option<u64>,
}

/// Query parameters for the block-list endpoint.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct BlocksQuery {
    /// Maximum number of blocks to return.
    pub limit: Option<u32>,
}

#[derive(Clone)]
struct AppState<B: ApiBackend> {
    backend: B,
}

#[utoipa::path(
    get,
    path = "/blocks",
    params(BlocksQuery),
    responses(
        (status = 200, description = "Recent blocks", body = [BlockSummary])
    )
)]
async fn get_blocks<B: ApiBackend>(
    State(state): State<AppState<B>>,
    Query(q): Query<BlocksQuery>,
) -> impl IntoResponse {
    let limit = q.limit.unwrap_or(10).min(1000);
    match state.backend.list_blocks(limit).await {
        Ok(list) => (axum::http::StatusCode::OK, Json(list)).into_response(),
        Err(ApiError::Invalid(msg)) => (
            axum::http::StatusCode::BAD_REQUEST,
            Json(json!({"error": msg})),
        )
            .into_response(),
        Err(ApiError::NotFound) => (
            axum::http::StatusCode::NOT_FOUND,
            Json(json!({"error": "not found"})),
        )
            .into_response(),
        Err(ApiError::Internal(msg)) => (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": msg})),
        )
            .into_response(),
    }
}

#[utoipa::path(
    get,
    path = "/blocks/{hash}",
    params(("hash" = String, Path, description = "Block hash")),
    responses(
        (status = 200, description = "Block details", body = BlockDetail),
        (status = 404, description = "Block not found")
    )
)]
async fn get_block<B: ApiBackend>(
    State(state): State<AppState<B>>,
    Path(hash): Path<String>,
) -> impl IntoResponse {
    match state.backend.get_block(hash).await {
        Ok(block) => (axum::http::StatusCode::OK, Json(block)).into_response(),
        Err(ApiError::NotFound) => (
            axum::http::StatusCode::NOT_FOUND,
            Json(json!({"error": "not found"})),
        )
            .into_response(),
        Err(ApiError::Invalid(msg)) => (
            axum::http::StatusCode::BAD_REQUEST,
            Json(json!({"error": msg})),
        )
            .into_response(),
        Err(ApiError::Internal(msg)) => (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": msg})),
        )
            .into_response(),
    }
}

#[utoipa::path(
    get,
    path = "/transactions/{hash}",
    params(("hash" = String, Path, description = "Transaction hash")),
    responses(
        (status = 200, description = "Transaction", body = Transaction),
        (status = 404, description = "Not found")
    )
)]
async fn get_transaction<B: ApiBackend>(
    State(state): State<AppState<B>>,
    Path(hash): Path<String>,
) -> impl IntoResponse {
    match state.backend.get_transaction(hash).await {
        Ok(tx) => (axum::http::StatusCode::OK, Json(tx)).into_response(),
        Err(ApiError::NotFound) => (
            axum::http::StatusCode::NOT_FOUND,
            Json(json!({"error": "not found"})),
        )
            .into_response(),
        Err(ApiError::Invalid(msg)) => (
            axum::http::StatusCode::BAD_REQUEST,
            Json(json!({"error": msg})),
        )
            .into_response(),
        Err(ApiError::Internal(msg)) => (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": msg})),
        )
            .into_response(),
    }
}

#[utoipa::path(
    get,
    path = "/accounts/{address}",
    params(("address" = String, Path, description = "Account address")),
    responses(
        (status = 200, description = "Account info", body = Account),
        (status = 404, description = "Not found")
    )
)]
async fn get_account<B: ApiBackend>(
    State(state): State<AppState<B>>,
    Path(address): Path<String>,
) -> impl IntoResponse {
    match state.backend.get_account(address).await {
        Ok(acc) => (axum::http::StatusCode::OK, Json(acc)).into_response(),
        Err(ApiError::NotFound) => (
            axum::http::StatusCode::NOT_FOUND,
            Json(json!({"error": "not found"})),
        )
            .into_response(),
        Err(ApiError::Invalid(msg)) => (
            axum::http::StatusCode::BAD_REQUEST,
            Json(json!({"error": msg})),
        )
            .into_response(),
        Err(ApiError::Internal(msg)) => (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": msg})),
        )
            .into_response(),
    }
}

#[utoipa::path(
    get,
    path = "/validators",
    responses(
        (status = 200, description = "Validators", body = [Validator])
    )
)]
async fn get_validators<B: ApiBackend>(State(state): State<AppState<B>>) -> impl IntoResponse {
    match state.backend.list_validators().await {
        Ok(list) => (axum::http::StatusCode::OK, Json(list)).into_response(),
        Err(ApiError::Internal(msg)) => (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": msg})),
        )
            .into_response(),
        Err(ApiError::Invalid(msg)) => (
            axum::http::StatusCode::BAD_REQUEST,
            Json(json!({"error": msg})),
        )
            .into_response(),
        Err(ApiError::NotFound) => (
            axum::http::StatusCode::NOT_FOUND,
            Json(json!({"error": "not found"})),
        )
            .into_response(),
    }
}

#[utoipa::path(
    get,
    path = "/health",
    responses((status = 200, description = "The process answers. Nothing else is checked"))
)]
async fn get_health() -> impl IntoResponse {
    Json(json!({"status": "ok"}))
}

#[utoipa::path(
    get,
    path = "/ready",
    responses(
        (status = 200, description = "The node can do its work now"),
        (status = 503, description = "It cannot, for the reasons given")
    )
)]
async fn get_ready<B: ApiBackend>(State(state): State<AppState<B>>) -> impl IntoResponse {
    let (ready, reasons) = match state.backend.node_status().await {
        Ok(status) => (status.ready, status.not_ready),
        Err(_) => (false, vec!["storage".to_string()]),
    };
    let code = if ready {
        axum::http::StatusCode::OK
    } else {
        axum::http::StatusCode::SERVICE_UNAVAILABLE
    };
    (code, Json(json!({"ready": ready, "not_ready": reasons})))
}

#[utoipa::path(
    get,
    path = "/status",
    responses(
        (status = 200, description = "What this node says of itself", body = NodeStatus)
    )
)]
async fn get_status<B: ApiBackend>(State(state): State<AppState<B>>) -> impl IntoResponse {
    match state.backend.node_status().await {
        Ok(status) => Json(status).into_response(),
        Err(e) => failure(&e),
    }
}

#[utoipa::path(
    get,
    path = "/transactions/{hash}/status",
    params(("hash" = String, Path, description = "Transaction hash")),
    responses(
        (status = 200, description = "What this node knows of it, `unknown` included",
         body = TransactionStatus),
        (status = 400, description = "Not a transaction hash")
    )
)]
async fn get_transaction_status<B: ApiBackend>(
    State(state): State<AppState<B>>,
    Path(hash): Path<String>,
) -> impl IntoResponse {
    match state.backend.transaction_status(hash).await {
        Ok(status) => Json(status).into_response(),
        Err(e) => failure(&e),
    }
}

/// The error answer the other endpoints give, in one place.
fn failure(error: &ApiError) -> axum::response::Response {
    let (code, message) = match error {
        ApiError::NotFound => (axum::http::StatusCode::NOT_FOUND, "not found"),
        ApiError::Invalid(why) => (axum::http::StatusCode::BAD_REQUEST, why.as_str()),
        ApiError::Internal(why) => (axum::http::StatusCode::INTERNAL_SERVER_ERROR, why.as_str()),
    };
    (code, Json(json!({"error": message}))).into_response()
}

#[derive(utoipa::OpenApi)]
#[openapi(
    paths(
        get_blocks, get_block, get_transaction, get_account, get_validators, get_health, get_ready,
        get_status, get_transaction_status
    ),
    components(schemas(
        BlockSummary, BlockDetail, Transaction, Account, Validator, NodeStatus, MempoolStatus,
        TransactionStatus
    )),
    tags((name = "mbongo-api", description = "Mbongo REST API"))
)]
struct ApiDoc;

/// Builds an Axum [`Router`] with all REST endpoints, Swagger UI, and CORS middleware.
pub fn router<B: ApiBackend>(backend: B) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET])
        .allow_headers(Any);

    let state = AppState { backend };

    let openapi = ApiDoc::openapi();
    let swagger = utoipa_swagger_ui::SwaggerUi::new("/docs").url("/openapi.json", openapi.clone());

    Router::new()
        .route("/blocks", get(get_blocks::<B>))
        .route("/blocks/:hash", get(get_block::<B>))
        .route("/transactions/:hash", get(get_transaction::<B>))
        .route("/accounts/:address", get(get_account::<B>))
        .route("/validators", get(get_validators::<B>))
        .route("/health", get(get_health))
        .route("/ready", get(get_ready::<B>))
        .route("/status", get(get_status::<B>))
        .route(
            "/transactions/:hash/status",
            get(get_transaction_status::<B>),
        )
        .merge(swagger)
        .with_state(state)
        .layer(cors)
}

/// Binds a TCP listener on `addr` and serves the REST router until shutdown.
///
/// # Errors
///
/// Returns an error if the TCP listener cannot bind or if the server fails.
pub async fn serve_on_addr<B: ApiBackend>(
    addr: std::net::SocketAddr,
    backend: B,
) -> anyhow::Result<()> {
    let app = router(backend);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await.map_err(anyhow::Error::from)
}
