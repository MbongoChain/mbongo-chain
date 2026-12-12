use std::future::Future;

use axum::http::StatusCode;
use mbongo_core::{Address, ChainId, Hash, Transaction};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The network a node runs, as `get_chain_info` reports it (RFC 0006 §7).
///
/// A client compares it with the network it has configured itself, and
/// never takes the network it signs for from this answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainInfo {
    /// The full 32-byte chain identifier, not the P2P prefix.
    pub chain_id: ChainId,
    /// The hash of block 0.
    pub genesis_hash: Hash,
    /// The block producers of the genesis: exactly one in `mbongo-genesis:v1`.
    pub authorities: Vec<Address>,
}

impl ChainInfo {
    /// The `get_chain_info` result: three keys, each value `0x` and lowercase
    /// hex, as `rpc_v0.3` §1 encodes hashes and addresses.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "chain_id": format!("0x{}", self.chain_id),
            "genesis_hash": self.genesis_hash.to_string(),
            "authorities": self
                .authorities
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
        })
    }
}

/// Trait for the RPC server backend. Implementors supply chain data.
pub trait RpcBackend: Clone + Send + Sync + 'static {
    /// Returns the current block height.
    fn get_block_height(&self) -> impl Future<Output = Result<u64, BackendError>> + Send;
    /// Health-check ping.
    fn ping(&self) -> impl Future<Output = Result<&'static str, BackendError>> + Send {
        std::future::ready(Ok("pong"))
    }
    /// Validates and persists a signed transaction. Returns the hex-encoded transaction hash.
    fn submit_transaction(
        &self,
        tx: Transaction,
    ) -> impl Future<Output = Result<String, BackendError>> + Send;

    /// A transaction another node forwarded, which carries
    /// [`FORWARDED_HEADER`]. A producer treats it as any other submission,
    /// which is the default here. A node that would have to forward it again
    /// refuses it, so a wrong target fails instead of looping.
    fn submit_forwarded_transaction(
        &self,
        tx: Transaction,
    ) -> impl Future<Output = Result<String, BackendError>> + Send {
        self.submit_transaction(tx)
    }

    /// Produces a new block containing all pending transactions.
    /// Returns the hex-encoded block hash.
    fn produce_block(&self) -> impl Future<Output = Result<String, BackendError>> + Send;

    /// Returns the hex-encoded hash of the block at the current chain tip.
    /// Read-only; does not modify state.
    fn get_latest_block_hash(&self) -> impl Future<Output = Result<String, BackendError>> + Send;

    /// Returns the full block at the given height as a JSON-serialisable value.
    /// Read-only; does not modify state.
    fn get_block_by_height(
        &self,
        height: u64,
    ) -> impl Future<Output = Result<serde_json::Value, BackendError>> + Send;

    /// Returns the network this node runs, from its stored chain identity
    /// (RFC 0006 §7). Read-only. An error if the identity is unavailable or
    /// inconsistent: never a default network.
    fn get_chain_info(&self) -> impl Future<Output = Result<ChainInfo, BackendError>> + Send;
}

/// The HTTP header a node sets on a transaction it forwards to the producer.
pub const FORWARDED_HEADER: &str = "x-mbongo-forwarded";

/// Why a submission gave no hash, and what the client can do about it.
///
/// Carried in the JSON-RPC `error.data` as `{"kind": "..."}`. The error code
/// stays `-32603`, so a client that ignores `data` sees what it saw before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitFailure {
    /// This node is not the producer, and has no route to it.
    NoRoute,
    /// Refused by this node's own checks. Never sent to the producer.
    Invalid,
    /// Never sent to the producer. Safe to retry.
    NotDelivered,
    /// Sent, with no answer: admitted or not, this node cannot tell.
    OutcomeUnknown,
    /// The producer refused it.
    Rejected,
    /// The producer holds this exact transaction in a block.
    AlreadyIncluded,
    /// The producer failed. The transaction was not admitted.
    ProducerError,
    /// The target is not the producer of this network.
    Misrouted,
    /// The answer proves nothing. Treat it as [`Self::OutcomeUnknown`].
    BadResponse,
    /// The producer knows this node's certificate, and does not accept the
    /// node. The transaction was not admitted, and an operator has to act.
    NotAuthorized,
}

impl SubmitFailure {
    /// The `kind` value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoRoute => "no_route",
            Self::Invalid => "invalid",
            Self::NotDelivered => "not_delivered",
            Self::OutcomeUnknown => "outcome_unknown",
            Self::Rejected => "rejected",
            Self::AlreadyIncluded => "already_included",
            Self::ProducerError => "producer_error",
            Self::Misrouted => "misrouted",
            Self::BadResponse => "bad_response",
            Self::NotAuthorized => "not_authorized",
        }
    }
}

/// Errors returned by [`RpcBackend`] implementations.
#[derive(Debug, Error)]
pub enum BackendError {
    /// An opaque internal error with a human-readable message. From
    /// [`RpcBackend::submit_transaction`], it is a refusal.
    #[error("internal backend error: {0}")]
    Internal(String),
    /// A submission that gave no hash, with its class.
    #[error("internal backend error: {message}")]
    Submission {
        /// What happened to the transaction.
        failure: SubmitFailure,
        /// Human-readable, and not contract.
        message: String,
    },
}

impl BackendError {
    /// A submission failure of this class.
    #[must_use]
    pub fn submission(failure: SubmitFailure, message: impl Into<String>) -> Self {
        Self::Submission {
            failure,
            message: message.into(),
        }
    }

    /// The class of a failed submission: [`SubmitFailure::Rejected`] unless
    /// the backend named another one.
    #[must_use]
    pub const fn submit_failure(&self) -> SubmitFailure {
        match self {
            Self::Internal(_) => SubmitFailure::Rejected,
            Self::Submission { failure, .. } => *failure,
        }
    }
}

/// A single JSON-RPC 2.0 request object.
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct JsonRpcRequest {
    /// Protocol version string; must be `"2.0"`.
    pub jsonrpc: String,
    /// Name of the RPC method to invoke.
    pub method: String,
    /// Optional structured parameters for the method.
    #[serde(default)]
    pub params: Option<serde_json::Value>,
    /// Caller-supplied request identifier, echoed back in the response.
    #[serde(default)]
    pub id: Option<serde_json::Value>,
}

/// A single JSON-RPC 2.0 response object.
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct JsonRpcResponse {
    /// Protocol version string; always `"2.0"`.
    pub jsonrpc: &'static str,
    /// Result payload on success; absent on error.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    /// Error payload on failure; absent on success.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
    /// Request identifier echoed from the corresponding request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<serde_json::Value>,
}

/// Structured error object inside a JSON-RPC response.
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct RpcError {
    /// Numeric error code per the JSON-RPC 2.0 specification.
    pub code: i32,
    /// Short human-readable error description.
    pub message: String,
    /// Optional additional error data.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

/// Standard JSON-RPC 2.0 error codes.
#[derive(Debug, Copy, Clone)]
pub enum RpcErrorCode {
    /// Invalid JSON was received (-32700).
    ParseError,
    /// The request object is not a valid JSON-RPC request (-32600).
    InvalidRequest,
    /// The requested method does not exist (-32601).
    MethodNotFound,
    /// Invalid method parameters (-32602).
    InvalidParams,
    /// Internal server error (-32603).
    InternalError,
}

impl RpcErrorCode {
    /// Returns the numeric code for this error category.
    #[must_use]
    pub fn code(self) -> i32 {
        match self {
            RpcErrorCode::ParseError => -32700,
            RpcErrorCode::InvalidRequest => -32600,
            RpcErrorCode::MethodNotFound => -32601,
            RpcErrorCode::InvalidParams => -32602,
            RpcErrorCode::InternalError => -32603,
        }
    }
}

impl JsonRpcResponse {
    /// Builds a success response with the given result payload.
    #[must_use]
    pub fn success(id: Option<serde_json::Value>, result: serde_json::Value) -> Self {
        JsonRpcResponse {
            jsonrpc: "2.0",
            result: Some(result),
            error: None,
            id,
        }
    }

    /// Builds an error response with the given code, message, and optional data.
    #[must_use]
    pub fn error(
        id: Option<serde_json::Value>,
        code: RpcErrorCode,
        message: impl Into<String>,
        data: Option<serde_json::Value>,
    ) -> Self {
        JsonRpcResponse {
            jsonrpc: "2.0",
            result: None,
            error: Some(RpcError {
                code: code.code(),
                message: message.into(),
                data,
            }),
            id,
        }
    }
}

/// Maps a JSON-RPC error code to the appropriate HTTP status code.
#[must_use]
pub fn http_status_for_error(code: i32) -> StatusCode {
    match code {
        -32700 | -32600 | -32602 => StatusCode::BAD_REQUEST,
        -32601 => StatusCode::NOT_FOUND,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}
