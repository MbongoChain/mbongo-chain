//! The forwarder and the listener together, over real TLS on loopback, with a
//! real producer behind them (T2 to T8, T12 to T14).
//!
//! Every refusal is measured on the producer: how many transactions reached
//! admission, and what it holds.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use ed25519_dalek::{Signer, SigningKey};
use mbongo_core::{
    Account, Address, ChainId, Genesis, Hash, Transaction, TransactionPayload, TransactionType,
};
use mbongo_network::rpc::{BackendError, ChainInfo, SubmitFailure, FORWARDED_HEADER};
use mbongo_network::{RpcBackend, MAX_FORWARD_REQUEST_BYTES};
use mbongo_storage::{InMemoryStorage, Storage};
use rustls::crypto::ring::default_provider;
use rustls::{ClientConfig, RootCertStore, ServerConfig, SupportedProtocolVersion};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpSocket, TcpStream};

use super::{run, Limits};
use crate::backend::forwarder::Forwarder;
use crate::backend::{compute_tx_hash, NodeBackend};
use crate::forward_config::{Fingerprint, ListenerConfig, ProducerEndpoint};
use crate::forward_fixtures::Files;

const TLS13: &[&SupportedProtocolVersion] = &[&rustls::version::TLS13];

// ── the producer ─────────────────────────────────────────────────────

/// A real producer, which counts what reaches its admission, and can keep its
/// answer back after it has admitted.
#[derive(Clone)]
struct Producer {
    node: NodeBackend<InMemoryStorage>,
    submissions: Arc<AtomicUsize>,
    /// Submissions that did not come as forwarded ones. Always 0 here.
    direct: Arc<AtomicUsize>,
    silent: Arc<AtomicBool>,
}

impl RpcBackend for Producer {
    async fn get_block_height(&self) -> Result<u64, BackendError> {
        self.node.get_block_height().await
    }
    async fn submit_transaction(&self, tx: Transaction) -> Result<String, BackendError> {
        self.direct.fetch_add(1, Ordering::SeqCst);
        self.node.submit_transaction(tx).await
    }
    async fn submit_forwarded_transaction(&self, tx: Transaction) -> Result<String, BackendError> {
        self.submissions.fetch_add(1, Ordering::SeqCst);
        let answer = self.node.submit_forwarded_transaction(tx).await;
        if self.silent.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        answer
    }
    async fn produce_block(&self) -> Result<String, BackendError> {
        self.node.produce_block().await
    }
    async fn get_latest_block_hash(&self) -> Result<String, BackendError> {
        self.node.get_latest_block_hash().await
    }
    async fn get_block_by_height(&self, height: u64) -> Result<Value, BackendError> {
        self.node.get_block_by_height(height).await
    }
    async fn get_chain_info(&self) -> Result<ChainInfo, BackendError> {
        self.node.get_chain_info().await
    }
}

fn account_key() -> SigningKey {
    SigningKey::from_bytes(&[0x71; 32])
}

fn producer() -> Producer {
    let mut node = NodeBackend::new(InMemoryStorage::new(), true);
    node.set_producer_key(&mbongo_core::genesis::dev_authority_seed());
    node.ensure_genesis(&Genesis::dev()).unwrap();
    let mut account = Account::new(Address(account_key().verifying_key().to_bytes()));
    account.balance = 1_000;
    node.storage.put_account(&account.address, &account).unwrap();
    Producer {
        node,
        submissions: Arc::default(),
        direct: Arc::default(),
        silent: Arc::default(),
    }
}

impl Producer {
    fn submissions(&self) -> usize {
        assert_eq!(self.direct.load(Ordering::SeqCst), 0);
        self.submissions.load(Ordering::SeqCst)
    }

    /// Produces a block, and gives the transactions it holds.
    async fn next_block(&self) -> Vec<Hash> {
        self.node.produce_block().await.unwrap();
        let height = self.node.get_block_height().await.unwrap();
        let block = self.node.storage.get_block_by_height(height).unwrap().unwrap();
        block.body.transactions.iter().map(compute_tx_hash).collect()
    }
}

fn transfer(amount: u128, nonce: u64) -> (Transaction, Hash) {
    let key = account_key();
    let mut tx = Transaction {
        tx_type: TransactionType::Transfer,
        sender: Address(key.verifying_key().to_bytes()),
        receiver: Address([9; 32]),
        amount,
        nonce,
        payload: TransactionPayload::None,
        signature: [0; 64],
    };
    let chain: ChainId = Genesis::dev().chain_id;
    tx.signature = key.sign(&tx.signing_payload(&chain)).to_bytes();
    let hash = compute_tx_hash(&tx);
    (tx, hash)
}

// ── the two sides ────────────────────────────────────────────────────

struct Setup {
    files: Files,
    producer: Producer,
    address: SocketAddr,
}

/// A producer whose listener accepts `followers`.
async fn setup(followers: &[&str], limits: Limits) -> Setup {
    let files = Files::new();
    let path = files.write("listener.json", &files.listener(followers).to_string());
    let config = ListenerConfig::load(&path, &[]).unwrap();
    start(files, config, limits).await
}

async fn start(files: Files, config: ListenerConfig, limits: Limits) -> Setup {
    let producer = producer();
    let listener = TcpListener::bind(config.listen).await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(run(listener, config, limits, producer.clone()));
    Setup {
        files,
        producer,
        address,
    }
}

fn anchors(files: &Files, names: &[&str]) -> RootCertStore {
    let mut roots = RootCertStore::empty();
    for name in names {
        roots.add(files.certificate(name)).unwrap();
    }
    roots
}

/// A client TLS configuration that no endpoint file would give.
fn raw_tls(
    files: &Files,
    identity: Option<&str>,
    trust: &str,
    versions: &[&'static SupportedProtocolVersion],
) -> ClientConfig {
    let builder = ClientConfig::builder_with_provider(Arc::new(default_provider()))
        .with_protocol_versions(versions)
        .unwrap()
        .with_root_certificates(anchors(files, &[trust]));
    match identity {
        Some(name) => builder
            .with_client_auth_cert(vec![files.certificate(name)], files.key(name))
            .unwrap(),
        None => builder.with_no_client_auth(),
    }
}

impl Setup {
    /// The route of a follower, from its endpoint file.
    fn follower(&self, name: &str) -> Forwarder {
        let file = self.files.endpoint(name, self.address.port());
        let path = self.files.write(&format!("{name}.json"), &file.to_string());
        let endpoint = ProducerEndpoint::load(&path, &[]).unwrap();
        Self::route(endpoint, 5_000)
    }

    fn route(endpoint: ProducerEndpoint, timeout_ms: u64) -> Forwarder {
        let timeout = Duration::from_millis(timeout_ms);
        Forwarder::secure(endpoint.url, endpoint.tls, timeout, Genesis::dev().chain_id).unwrap()
    }

    /// The route of a client with this TLS configuration.
    fn raw_route(&self, tls: ClientConfig) -> Forwarder {
        let endpoint = ProducerEndpoint {
            url: self.url().parse().unwrap(),
            tls,
            fingerprint: Fingerprint::of(&self.files.certificate("follower-a")),
            notice: None,
        };
        Self::route(endpoint, 5_000)
    }

    fn url(&self) -> String {
        format!("https://localhost:{}/rpc", self.address.port())
    }

    /// An authorized HTTP client, to send what a follower never would.
    fn http(&self, identity: &str) -> reqwest::Client {
        reqwest::Client::builder()
            .use_preconfigured_tls(raw_tls(&self.files, Some(identity), "producer", TLS13))
            .https_only(true)
            .no_proxy()
            .pool_max_idle_per_host(0)
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap()
    }

    /// Makes the list accept `followers`, as an operator would.
    fn relist(&self, followers: &[&str]) {
        let text = self.files.listener(followers).to_string();
        self.files.write("listener.json", &text);
    }
}

async fn failure(route: &Forwarder, tx: &(Transaction, Hash)) -> (SubmitFailure, String) {
    let limit = Duration::from_secs(30);
    let answer = tokio::time::timeout(limit, route.submit(&tx.0, &tx.1)).await;
    let err = answer.expect("it took too long").unwrap_err();
    (err.submit_failure(), err.to_string())
}

async fn admitted(route: &Forwarder, tx: &(Transaction, Hash)) {
    let hash = route.submit(&tx.0, &tx.1).await.unwrap();
    assert_eq!(hash, tx.1.to_string());
}

// ── authorized ───────────────────────────────────────────────────────

/// T2. Three kinds of certificate: pinned with ECDSA, pinned with Ed25519, and
/// issued by a private authority. Nothing here depends on which.
#[tokio::test]
async fn a_listed_follower_forwards_whatever_its_certificate_is() {
    let names = ["follower-a", "follower-b", "follower-issued"];
    let s = setup(&names, Limits::default()).await;
    let mut sent = Vec::new();
    for (nonce, name) in names.iter().enumerate() {
        let tx = transfer(5, nonce as u64);
        admitted(&s.follower(name), &tx).await;
        assert!(s.producer.node.is_pending(&tx.1).await);
        sent.push(tx.1);
    }
    assert_eq!(s.producer.submissions(), 3);
    assert_eq!(s.producer.next_block().await, sent);
}

/// The producer's own refusals cross the connection with their class.
#[tokio::test]
async fn admission_is_unchanged_and_its_answers_keep_their_class() {
    let s = setup(&["follower-a"], Limits::default()).await;
    let route = s.follower("follower-a");
    let (kind, message) = failure(&route, &transfer(5, 7)).await;
    assert_eq!(kind, SubmitFailure::Rejected, "{message}");
    assert_eq!(message, "internal backend error: invalid nonce: expected 0");
    let tx = transfer(5, 0);
    admitted(&route, &tx).await;
    // Again, while pending: the same transaction, and one inclusion.
    admitted(&route, &tx).await;
    assert_eq!(s.producer.next_block().await, [tx.1]);
    assert!(s.producer.next_block().await.is_empty());
}

// ── refused ──────────────────────────────────────────────────────────

/// T3. The certificate verifies, and the node is not on the list. One of them
/// was made with a listed follower's key, which the producer trusts.
#[tokio::test]
async fn a_trusted_certificate_that_is_not_listed_is_not_authorized() {
    let s = setup(&["follower-a"], Limits::default()).await;
    for name in ["follower-b", "follower-issued", "minted-by-follower-a"] {
        let route = s.follower(name);
        for _ in 0..3 {
            let (kind, message) = failure(&route, &transfer(5, 0)).await;
            assert_eq!(kind, SubmitFailure::NotAuthorized, "{name}: {message}");
        }
    }
    assert_eq!(s.producer.submissions(), 0);
}

/// T4, the follower's side. Each certificate is even on the list, so the
/// handshake alone refuses it. Nothing was sent, and the class says so.
#[tokio::test]
async fn a_certificate_that_does_not_verify_is_refused_in_the_handshake() {
    let listed = [
        "follower-a",
        "stranger",
        "follower-expired",
        "follower-early",
        "follower-wrong-use",
    ];
    let s = setup(&listed, Limits::default()).await;
    let cases = [
        ("no certificate", None, TLS13),
        ("not trusted, with a listed name", Some("stranger"), TLS13),
        ("expired", Some("follower-expired"), TLS13),
        ("not valid yet", Some("follower-early"), TLS13),
        ("a server's certificate", Some("follower-wrong-use"), TLS13),
        (
            "TLS 1.2",
            Some("follower-a"),
            &[&rustls::version::TLS12][..],
        ),
    ];
    assert_eq!(cases.len(), 6, "cases stated before they run");
    for (what, identity, versions) in cases {
        let route = s.raw_route(raw_tls(&s.files, identity, "producer", versions));
        for _ in 0..5 {
            let (kind, message) = failure(&route, &transfer(5, 0)).await;
            assert_eq!(kind, SubmitFailure::NotDelivered, "{what}: {message}");
        }
    }
    assert_eq!(s.producer.submissions(), 0);
    // The same construction, with nothing wrong, is accepted.
    let route = s.raw_route(raw_tls(&s.files, Some("follower-a"), "producer", TLS13));
    admitted(&route, &transfer(5, 0)).await;
}

/// T4, the producer's side: a follower gives nothing to anyone but the
/// producer its file names.
#[tokio::test]
async fn a_producer_that_does_not_prove_itself_gets_nothing() {
    for (what, name) in [
        ("another key, the same name", "impostor"),
        ("another host name", "producer-elsewhere"),
        ("expired", "producer-expired"),
    ] {
        let files = Files::new();
        let path = files.write(
            "listener.json",
            &files.listener(&["follower-a"]).to_string(),
        );
        let mut config = ListenerConfig::load(&path, &[]).unwrap();
        // A listener file would refuse the expired one.
        let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
            Arc::new(anchors(&files, &["follower-a"])),
            Arc::new(default_provider()),
        )
        .build()
        .unwrap();
        let tls = ServerConfig::builder_with_provider(Arc::new(default_provider()))
            .with_protocol_versions(TLS13)
            .unwrap()
            .with_client_cert_verifier(verifier)
            .with_single_cert(vec![files.certificate(name)], files.key(name))
            .unwrap();
        config.tls = Arc::new(tls);
        let s = start(files, config, Limits::default()).await;

        // The follower trusts the real producer, except where the certificate
        // itself is what is wrong.
        let trust = if name == "impostor" { "producer" } else { name };
        let route = s.raw_route(raw_tls(&s.files, Some("follower-a"), trust, TLS13));
        let (kind, message) = failure(&route, &transfer(5, 0)).await;
        assert_eq!(kind, SubmitFailure::NotDelivered, "{what}: {message}");
        assert_eq!(s.producer.submissions(), 0, "{what}");
    }
}

/// T4: revocation without a restart, and a list that fails closed.
#[tokio::test]
async fn the_list_is_read_for_each_connection() {
    let s = setup(&["follower-a", "follower-b"], Limits::default()).await;
    let route = s.follower("follower-a");
    admitted(&route, &transfer(1, 0)).await;

    s.relist(&["follower-b"]);
    let (kind, message) = failure(&route, &transfer(1, 1)).await;
    assert_eq!(kind, SubmitFailure::NotAuthorized, "{message}");
    admitted(&s.follower("follower-b"), &transfer(1, 1)).await;

    s.relist(&["follower-a"]);
    admitted(&route, &transfer(1, 2)).await;
    assert_eq!(s.producer.submissions(), 3);

    // Unreadable in three ways: no one is accepted, the listed included.
    s.files.write("listener.json", "{");
    let (kind, _) = failure(&route, &transfer(1, 3)).await;
    assert_eq!(kind, SubmitFailure::NotAuthorized);
    s.relist(&[]);
    let (kind, _) = failure(&route, &transfer(1, 3)).await;
    assert_eq!(kind, SubmitFailure::NotAuthorized);
    std::fs::remove_file(s.files.path("listener.json")).unwrap();
    let (kind, _) = failure(&route, &transfer(1, 3)).await;
    assert_eq!(kind, SubmitFailure::NotAuthorized);
    assert_eq!(s.producer.submissions(), 3);

    s.relist(&["follower-a"]);
    admitted(&route, &transfer(1, 3)).await;
}

// ── what an authorized node may send ─────────────────────────────────

fn request(method: &str, params: &Value) -> Value {
    json!({"jsonrpc": "2.0", "method": method, "params": params, "id": 7})
}

/// Two methods, in one shape. Anything else is refused, and changes nothing.
#[tokio::test]
async fn an_authorized_node_reaches_two_methods_only() {
    let s = setup(&["follower-a"], Limits::default()).await;
    let http = s.http("follower-a");
    let ok = request("get_chain_info", &Value::Null);
    let answer = http.post(s.url()).json(&ok).send().await.unwrap();
    assert_eq!(answer.status().as_u16(), 200);
    let answer: Value = answer.json().await.unwrap();
    let chain = format!("0x{}", Genesis::dev().chain_id);
    assert_eq!(answer["result"]["chain_id"], json!(chain));
    assert_eq!(answer["id"], json!(7));

    let (tx, _) = transfer(5, 0);
    let refused = [
        (request("produce_block", &Value::Null), 404),
        (request("ping", &Value::Null), 404),
        (request("get_block_height", &Value::Null), 404),
        (request("get_block_by_height", &json!({"height": 0})), 404),
        (request("SUBMIT_TRANSACTION", &json!(tx)), 404),
        (json!({"jsonrpc": "2.0", "id": 7}), 404),
        // A batch, and a request by position, which serde would accept.
        (json!([request("submit_transaction", &json!(tx))]), 400),
        (json!(["2.0", "produce_block", null, 7]), 400),
        (json!("submit_transaction"), 400),
        (json!({"jsonrpc": "1.0", "method": "get_chain_info"}), 400),
        (request("submit_transaction", &json!({"amount": 1})), 400),
    ];
    assert_eq!(refused.len(), 11, "cases stated before they run");
    for (body, status) in refused {
        let answer = http.post(s.url()).json(&body).send().await.unwrap();
        assert_eq!(answer.status().as_u16(), status, "{body}");
        let answer: Value = answer.json().await.unwrap();
        assert!(answer["error"]["code"].is_i64(), "{body}: {answer}");
    }
    // Not the path, and not the verb. No CORS answer either.
    let other = s.url().replace("/rpc", "/");
    let get = http.get(s.url()).send().await.unwrap();
    assert_eq!(get.status().as_u16(), 405);
    let path = http.post(other).json(&ok).send().await.unwrap();
    assert_eq!(path.status().as_u16(), 404);
    let cors = http.request(reqwest::Method::OPTIONS, s.url());
    let cors = cors.header("origin", "https://example.org").send().await.unwrap();
    assert!(cors.headers().get("access-control-allow-origin").is_none());

    assert_eq!(s.producer.submissions(), 0);
    assert_eq!(s.producer.node.get_block_height().await.unwrap(), 0);
}

/// T5. The header that marks a forwarded transaction elsewhere means nothing
/// here: present, absent or forged, the submission is a forwarded one.
#[tokio::test]
async fn the_forwarding_header_changes_nothing() {
    let s = setup(&["follower-a"], Limits::default()).await;
    let http = s.http("follower-a");
    for (nonce, header) in [None, Some("1"), Some("0"), Some("follower-b")].iter().enumerate() {
        let (tx, hash) = transfer(1, nonce as u64);
        let mut post = http.post(s.url()).json(&request("submit_transaction", &json!(tx)));
        if let Some(value) = header {
            post = post.header(FORWARDED_HEADER, *value);
        }
        let answer: Value = post.send().await.unwrap().json().await.unwrap();
        assert_eq!(answer["result"], json!(hash.to_string()), "{header:?}");
    }
    assert_eq!(s.producer.submissions(), 4);
}

#[tokio::test]
async fn a_request_is_bounded_and_the_largest_transaction_fits() {
    let s = setup(&["follower-a"], Limits::default()).await;
    let http = s.http("follower-a");
    let filler = "x".repeat(MAX_FORWARD_REQUEST_BYTES);
    let body = request("get_chain_info", &json!(filler)).to_string();
    // The answer can be lost with the rest of the body. Admission is not
    // reached either way.
    if let Ok(answer) = http.post(s.url()).body(body).send().await {
        assert_eq!(answer.status().as_u16(), 400);
    }
    assert_eq!(s.producer.submissions(), 0);

    // The largest payload is a receipt with 4096 bytes of metadata, written as
    // numbers of up to three digits.
    let receipt = mbongo_core::Receipt {
        version: 1,
        task_id: [255; 32],
        input_commitment: [255; 32],
        output_commitment: [255; 32],
        executor: Address([255; 32]),
        metadata: vec![255; 4096],
        signature: [255; 64],
    };
    let (mut tx, _) = transfer(u128::from(u64::MAX), u64::MAX);
    tx.tx_type = TransactionType::AnchorReceipt;
    tx.payload = TransactionPayload::AnchorReceipt(Box::new(receipt));
    let largest = request("submit_transaction", &json!(tx)).to_string().len();
    assert!(
        largest * 2 < MAX_FORWARD_REQUEST_BYTES,
        "{largest} bytes of {MAX_FORWARD_REQUEST_BYTES}"
    );
}

// ── outcomes that stay in doubt ──────────────────────────────────────

/// T8. The producer admits, and its answer never comes: the follower cannot
/// know, says so, and does not try again. The client does, and the
/// transaction is in one block.
#[tokio::test]
async fn an_answer_lost_after_admission_is_unknown_and_a_retry_is_harmless() {
    // Cut by the producer after its own limit, or given up by the follower.
    for (exchange_ms, timeout_ms) in [(400, 10_000), (10_000, 1_500)] {
        let limits = Limits {
            exchange: Duration::from_millis(exchange_ms),
            ..Limits::default()
        };
        let s = setup(&["follower-a"], limits).await;
        let path = s.files.write(
            "endpoint.json",
            &s.files.endpoint("follower-a", s.address.port()).to_string(),
        );
        let endpoint = ProducerEndpoint::load(&path, &[]).unwrap();
        let route = Setup::route(endpoint, timeout_ms);

        let tx = transfer(5, 0);
        s.producer.silent.store(true, Ordering::SeqCst);
        let (kind, message) = failure(&route, &tx).await;
        assert_eq!(kind, SubmitFailure::OutcomeUnknown, "{message}");
        assert_eq!(s.producer.submissions(), 1, "it was sent once");
        assert!(s.producer.node.is_pending(&tx.1).await, "and admitted");

        s.producer.silent.store(false, Ordering::SeqCst);
        admitted(&route, &tx).await;
        assert_eq!(s.producer.next_block().await, [tx.1]);
        assert!(s.producer.next_block().await.is_empty());
    }
}

/// A certificate that stops being accepted between the network check and the
/// transaction: the producer admits nothing, and the follower never says more
/// than it knows.
#[tokio::test]
async fn a_node_removed_after_the_check_is_told_so_and_nothing_is_admitted() {
    let s = setup(&["follower-a"], Limits::default()).await;
    let route = s.follower("follower-a");
    admitted(&route, &transfer(1, 0)).await;
    // The network was checked, so the next request is the transaction itself.
    s.relist(&["follower-b"]);
    let (kind, message) = failure(&route, &transfer(1, 1)).await;
    assert_eq!(kind, SubmitFailure::NotAuthorized, "{message}");
    assert_eq!(s.producer.submissions(), 1);
}

/// The producer stops trusting the certificate itself after the follower has
/// checked the network. TLS 1.3 tells the follower so only after it has sent
/// the transaction, so it cannot know, and says that. The next one it can.
#[tokio::test]
async fn a_certificate_refused_after_the_check_is_unknown_once_and_then_not_delivered() {
    let (one, two) = (Files::new(), Files::new());
    let config = |files: &Files, anchors: &str| {
        let mut file = files.listener(&["follower-a"]);
        file["client_anchors"] = json!(anchors);
        let path = files.write("listener.json", &file.to_string());
        ListenerConfig::load(&path, &[]).unwrap()
    };
    let (trusting, not) = (
        config(&one, "followers.pem"),
        config(&two, "follower-b.pem"),
    );
    let producer = producer();
    let listener = TcpListener::bind(trusting.listen).await.unwrap();
    let address = listener.local_addr().unwrap();
    let first = tokio::spawn(run(listener, trusting, Limits::default(), producer.clone()));
    let s = Setup {
        files: one,
        producer: producer.clone(),
        address,
    };
    let route = s.follower("follower-a");
    admitted(&route, &transfer(1, 0)).await;

    first.abort();
    let _ = first.await;
    let mut tries = 0;
    let listener = loop {
        match TcpListener::bind(address).await {
            Ok(listener) => break listener,
            Err(e) if tries > 100 => panic!("{e}"),
            Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
        }
        tries += 1;
    };
    tokio::spawn(run(listener, not, Limits::default(), producer));
    let (kind, message) = failure(&route, &transfer(1, 1)).await;
    assert_eq!(kind, SubmitFailure::OutcomeUnknown, "{message}");
    let (kind, message) = failure(&route, &transfer(1, 1)).await;
    assert_eq!(kind, SubmitFailure::NotDelivered, "{message}");
    assert_eq!(s.producer.submissions(), 1);
}

/// One request per connection: a second one sent with it is not read.
#[tokio::test]
async fn a_second_request_on_a_connection_is_not_served() {
    let s = setup(&["follower-a"], Limits::default()).await;
    let tls = raw_tls(&s.files, Some("follower-a"), "producer", TLS13);
    let connector = tokio_rustls::TlsConnector::from(Arc::new(tls));
    let stream = TcpStream::connect(s.address).await.unwrap();
    let name = "localhost".try_into().unwrap();
    let mut stream = connector.connect(name, stream).await.unwrap();
    let two: String = (0..2)
        .map(|nonce| {
            let body = request("submit_transaction", &json!(transfer(1, nonce).0)).to_string();
            format!(
                "POST /rpc HTTP/1.1\r\nhost: localhost\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            )
        })
        .collect();
    stream.write_all(two.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(20), stream.read_to_end(&mut answer)).await;
    let answer = String::from_utf8_lossy(&answer);
    assert_eq!(answer.matches("HTTP/1.1 200").count(), 1, "{answer}");
    assert_eq!(s.producer.submissions(), 1);
}

// ── no other way ─────────────────────────────────────────────────────

/// T14. The route is TLS or nothing: a plain server in the producer's place
/// sees the start of a handshake, and no JSON.
#[tokio::test]
async fn a_secure_route_never_speaks_plain_http() {
    let s = setup(&["follower-a"], Limits::default()).await;
    let plain = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = plain.local_addr().unwrap().port();
    let seen = tokio::spawn(async move {
        let (mut stream, _) = plain.accept().await.unwrap();
        let mut bytes = vec![0; 4096];
        let n = stream.read(&mut bytes).await.unwrap();
        bytes.truncate(n);
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n").await;
        bytes
    });
    let path = s.files.write(
        "endpoint.json",
        &s.files.endpoint("follower-a", port).to_string(),
    );
    let route = Setup::route(ProducerEndpoint::load(&path, &[]).unwrap(), 5_000);
    let (kind, message) = failure(&route, &transfer(5, 0)).await;
    assert_eq!(kind, SubmitFailure::NotDelivered, "{message}");
    let bytes = seen.await.unwrap();
    assert_eq!(bytes.first(), Some(&0x16), "a TLS handshake record");
    assert!(!String::from_utf8_lossy(&bytes).contains("jsonrpc"));
}

/// The listener answers nothing to plain HTTP either.
#[tokio::test]
async fn plain_http_to_the_listener_reaches_nothing() {
    let s = setup(&["follower-a"], Limits::default()).await;
    let (tx, _) = transfer(5, 0);
    let answer = reqwest::Client::new()
        .post(format!("http://{}/rpc", s.address))
        .json(&request("submit_transaction", &json!(tx)))
        .send()
        .await;
    assert!(answer.is_err());
    assert_eq!(s.producer.submissions(), 0);
}

// ── limits ───────────────────────────────────────────────────────────

/// Connections from another loopback address, which say nothing.
async fn idle(from: &str, to: SocketAddr, count: usize) -> Vec<TcpStream> {
    let mut held = Vec::new();
    for _ in 0..count {
        let socket = TcpSocket::new_v4().unwrap();
        socket.bind(format!("{from}:0").parse().unwrap()).unwrap();
        held.push(socket.connect(to).await.unwrap());
    }
    held
}

/// T12. One source that opens all the connections it can, and says nothing,
/// does not stop a follower that comes from another address.
#[cfg(not(target_os = "macos"))] // 127.0.0.2 is not configured there
#[tokio::test]
async fn an_idle_source_does_not_stop_a_follower() {
    let s = setup(&["follower-a"], Limits::default()).await;
    let limits = Limits::default();
    let held = idle("127.0.0.2", s.address, limits.connections).await;
    assert!(held.len() > limits.per_source);
    let route = s.follower("follower-a");
    for nonce in 0..20 {
        admitted(&route, &transfer(1, nonce)).await;
    }
    assert_eq!(s.producer.submissions(), 20);
}

/// The same, from the follower's own address: it is refused while the
/// connections are held, knows that nothing was sent, and recovers when the
/// handshakes run out of time.
#[tokio::test]
async fn a_full_source_is_refused_before_anything_is_sent_and_then_recovers() {
    let limits = Limits {
        per_source: 3,
        handshake: Duration::from_millis(1_500),
        ..Limits::default()
    };
    let s = setup(&["follower-a"], limits).await;
    let held = idle("127.0.0.1", s.address, 3).await;
    let route = s.follower("follower-a");
    let (kind, message) = failure(&route, &transfer(1, 0)).await;
    assert_eq!(kind, SubmitFailure::NotDelivered, "{message}");
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    // The client still holds its ends: the listener let go of them.
    admitted(&route, &transfer(1, 0)).await;
    drop(held);
}

#[tokio::test]
async fn new_connections_are_limited_by_rate() {
    let mut limits = Limits::default();
    limits.rate.source_burst = 4;
    limits.rate.source_per_second = 0;
    let s = setup(&["follower-a"], limits).await;
    let route = s.follower("follower-a");
    // The network check, and three transactions.
    for nonce in 0..3 {
        admitted(&route, &transfer(1, nonce)).await;
    }
    let (kind, message) = failure(&route, &transfer(1, 3)).await;
    assert_eq!(kind, SubmitFailure::NotDelivered, "{message}");
    assert_eq!(s.producer.submissions(), 3);
}

/// One certificate used from many places shares one limit, and is told that
/// nothing was admitted.
#[tokio::test]
async fn one_follower_is_limited_after_its_handshake() {
    let limits = Limits {
        per_follower: 1,
        ..Limits::default()
    };
    let s = setup(&["follower-a", "follower-b"], limits).await;
    s.producer.silent.store(true, Ordering::SeqCst);
    let first = s.follower("follower-a");
    let held = tokio::spawn(async move { failure(&first, &transfer(1, 0)).await });
    while s.producer.submissions() == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    s.producer.silent.store(false, Ordering::SeqCst);
    let (kind, message) = failure(&s.follower("follower-a"), &transfer(1, 1)).await;
    assert_eq!(kind, SubmitFailure::NotDelivered, "{message}");
    assert!(message.contains("too many connections"), "{message}");
    assert_eq!(s.producer.submissions(), 1);
    // Another follower is not affected.
    admitted(&s.follower("follower-b"), &transfer(1, 1)).await;
    held.abort();
}

/// An authorized node that sends half a request does not keep its connection.
#[tokio::test]
async fn an_unfinished_request_is_dropped() {
    let limits = Limits {
        per_follower: 1,
        exchange: Duration::from_millis(1_000),
        ..Limits::default()
    };
    let s = setup(&["follower-a"], limits).await;
    let tls = raw_tls(&s.files, Some("follower-a"), "producer", TLS13);
    let connector = tokio_rustls::TlsConnector::from(Arc::new(tls));
    let stream = TcpStream::connect(s.address).await.unwrap();
    let name = "localhost".try_into().unwrap();
    let mut stream = connector.connect(name, stream).await.unwrap();
    stream
        .write_all(b"POST /rpc HTTP/1.1\r\nhost: localhost\r\ncontent-length: 900\r\n\r\n{")
        .await
        .unwrap();
    stream.flush().await.unwrap();
    let mut rest = Vec::new();
    let closed = stream.read_to_end(&mut rest);
    let closed = tokio::time::timeout(Duration::from_secs(10), closed).await;
    assert!(closed.is_ok(), "the connection was kept");
    admitted(&s.follower("follower-a"), &transfer(1, 0)).await;
}
