use async_trait::async_trait;
use axum::http::StatusCode;
use mbongo_api::rest::{
    self, Account, ApiBackend, ApiError, BlockDetail, BlockSummary, MempoolStatus, NodeStatus,
    Transaction, TransactionStatus, Validator,
};
use serde_json::json;
use tower::ServiceExt;

#[derive(Clone)]
struct MockBackend;

#[async_trait]
impl ApiBackend for MockBackend {
    async fn list_blocks(&self, limit: u32) -> Result<Vec<BlockSummary>, ApiError> {
        Ok((0..limit)
            .map(|i| BlockSummary {
                hash: format!("h{i}"),
                height: i as u64,
                timestamp: 1000 + i as u64,
            })
            .collect())
    }
    async fn get_block(&self, hash: String) -> Result<BlockDetail, ApiError> {
        if hash == "missing" {
            return Err(ApiError::NotFound);
        }
        Ok(BlockDetail {
            hash: hash.clone(),
            height: 1,
            timestamp: 1234,
            parent_hash: "p".into(),
            tx_count: 2,
        })
    }
    async fn get_transaction(&self, hash: String) -> Result<Transaction, ApiError> {
        if hash == "missing" {
            return Err(ApiError::NotFound);
        }
        Ok(Transaction {
            hash,
            from: "a".into(),
            to: Some("b".into()),
            value: "0x1".into(),
            block_hash: Some("bh".into()),
            block_height: Some(1),
        })
    }
    async fn get_account(&self, address: String) -> Result<Account, ApiError> {
        if address == "missing" {
            return Err(ApiError::NotFound);
        }
        Ok(Account {
            address,
            balance: "0x10".into(),
            nonce: 7,
        })
    }
    async fn list_validators(&self) -> Result<Vec<Validator>, ApiError> {
        Ok(vec![Validator {
            address: "v1".into(),
            voting_power: 100,
            status: "active".into(),
        }])
    }
    async fn node_status(&self) -> Result<NodeStatus, ApiError> {
        Ok(status(true))
    }
    async fn transaction_status(&self, hash: String) -> Result<TransactionStatus, ApiError> {
        if hash == "bad" {
            return Err(ApiError::Invalid("not a hash".into()));
        }
        Ok(TransactionStatus {
            hash,
            status: "unknown".into(),
            reason: None,
            forwarded_at: None,
        })
    }
}

fn status(ready: bool) -> NodeStatus {
    NodeStatus {
        role: "follower".into(),
        ready,
        not_ready: if ready {
            vec![]
        } else {
            vec!["no_peers".into()]
        },
        accepts_transactions: false,
        height: 7,
        head_hash: "h7".into(),
        peers: 0,
        unverified_peer_height: None,
        mempool: MempoolStatus {
            pending: 0,
            max_pending: 8,
        },
        evictions: std::collections::BTreeMap::default(),
        forwards: std::collections::BTreeMap::default(),
        last_forwarded_at: None,
    }
}

#[tokio::test]
async fn test_get_blocks_default_limit() {
    let app = rest::router(MockBackend);
    let response = app
        .oneshot(
            axum::http::Request::builder()
                .uri("/blocks")
                .method("GET")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(v.is_array());
    assert_eq!(v.as_array().unwrap().len(), 10);
}

#[tokio::test]
async fn test_get_block_by_hash() {
    let app = rest::router(MockBackend);
    let response = app
        .oneshot(
            axum::http::Request::builder()
                .uri("/blocks/0xabc")
                .method("GET")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(v["hash"], json!("0xabc"));
}

#[tokio::test]
async fn test_transaction_not_found() {
    let app = rest::router(MockBackend);
    let response = app
        .oneshot(
            axum::http::Request::builder()
                .uri("/transactions/missing")
                .method("GET")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_account_ok() {
    let app = rest::router(MockBackend);
    let response = app
        .oneshot(
            axum::http::Request::builder()
                .uri("/accounts/0x1")
                .method("GET")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_validators_list() {
    let app = rest::router(MockBackend);
    let response = app
        .oneshot(
            axum::http::Request::builder()
                .uri("/validators")
                .method("GET")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(v.is_array());
    assert_eq!(v.as_array().unwrap().len(), 1);
}

/// A node that cannot answer for itself, or is not ready.
#[derive(Clone)]
struct Unwell(Option<NodeStatus>);

#[async_trait]
impl ApiBackend for Unwell {
    async fn list_blocks(&self, _: u32) -> Result<Vec<BlockSummary>, ApiError> {
        unreachable!()
    }
    async fn get_block(&self, _: String) -> Result<BlockDetail, ApiError> {
        unreachable!()
    }
    async fn get_transaction(&self, _: String) -> Result<Transaction, ApiError> {
        unreachable!()
    }
    async fn get_account(&self, _: String) -> Result<Account, ApiError> {
        unreachable!()
    }
    async fn list_validators(&self) -> Result<Vec<Validator>, ApiError> {
        unreachable!()
    }
    async fn node_status(&self) -> Result<NodeStatus, ApiError> {
        self.0.clone().ok_or_else(|| ApiError::Internal("storage error".into()))
    }
    async fn transaction_status(&self, _: String) -> Result<TransactionStatus, ApiError> {
        unreachable!()
    }
}

async fn request<B: ApiBackend>(
    backend: B,
    method: &str,
    uri: &str,
) -> (StatusCode, serde_json::Value) {
    let request = axum::http::Request::builder().uri(uri).method(method);
    let request = request.body(axum::body::Body::empty()).unwrap();
    let response = rest::router(backend).oneshot(request).await.unwrap();
    let code = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 16).await.unwrap();
    (code, serde_json::from_slice(&bytes).unwrap_or_default())
}

/// Alive is not ready: liveness asks the backend nothing, so a node whose
/// storage fails is alive, not ready, and says no more than that.
#[tokio::test]
async fn liveness_and_readiness_are_different_questions() {
    let ok = (StatusCode::OK, json!({"status": "ok"}));
    let no = StatusCode::SERVICE_UNAVAILABLE;
    assert_eq!(request(MockBackend, "GET", "/health").await, ok);
    assert_eq!(request(Unwell(None), "GET", "/health").await, ok);

    let ready = (StatusCode::OK, json!({"ready": true, "not_ready": []}));
    assert_eq!(request(MockBackend, "GET", "/ready").await, ready);
    let waiting = json!({"ready": false, "not_ready": ["no_peers"]});
    let answer = request(Unwell(Some(status(false))), "GET", "/ready").await;
    assert_eq!(answer, (no, waiting));
    let broken = json!({"ready": false, "not_ready": ["storage"]});
    assert_eq!(request(Unwell(None), "GET", "/ready").await, (no, broken));

    let error = (
        StatusCode::INTERNAL_SERVER_ERROR,
        json!({"error": "storage error"}),
    );
    assert_eq!(request(Unwell(None), "GET", "/status").await, error);
    // A node that is not ready still says so with 200 on /status.
    let (code, body) = request(Unwell(Some(status(false))), "GET", "/status").await;
    assert_eq!((code, &body["height"]), (StatusCode::OK, &json!(7)));
}

#[tokio::test]
async fn an_unknown_transaction_is_an_answer_and_a_bad_hash_an_error() {
    let (code, body) = request(MockBackend, "GET", "/transactions/0x1/status").await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(body, json!({"hash": "0x1", "status": "unknown"}));
    let (code, body) = request(MockBackend, "GET", "/transactions/bad/status").await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert_eq!(body, json!({"error": "not a hash"}));
}

#[tokio::test]
async fn the_new_endpoints_only_read_and_are_documented() {
    let new = ["/health", "/ready", "/status", "/transactions/0x1/status"];
    for uri in new {
        for method in ["POST", "PUT", "DELETE", "PATCH"] {
            let (code, _) = request(MockBackend, method, uri).await;
            assert_eq!(code, StatusCode::METHOD_NOT_ALLOWED, "{method} {uri}");
        }
    }
    let (_, openapi) = request(MockBackend, "GET", "/openapi.json").await;
    let paths = openapi["paths"].as_object().unwrap();
    assert_eq!(paths.len(), 9, "five before, and four more");
    assert!(paths.contains_key("/transactions/{hash}/status"));
}
