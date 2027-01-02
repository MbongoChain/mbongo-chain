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
use mbongo_network::rpc::{
    BackendError, ChainInfo, LocationError, SubmitFailure, TransactionLocation, FORWARDED_HEADER,
};
use mbongo_network::{RpcBackend, MAX_FORWARD_REQUEST_BYTES};
use mbongo_storage::{InMemoryStorage, Storage};
use rustls::crypto::ring::default_provider;
use rustls::pki_types::UnixTime;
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
    async fn get_transaction_location(
        &self,
        hash: Hash,
    ) -> Result<TransactionLocation, LocationError> {
        self.node.get_transaction_location(hash).await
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
    /// Makes the list accept `followers`, as an operator would, and waits
    /// until the listener has read it.
    async fn relist(&self, followers: &[&str]) {
        let text = self.files.listener(followers).to_string();
        self.files.write("listener.json", &text);
        self.list_read().await;
    }

    /// Waits until the listener has read the list file again.
    async fn list_read(&self) {
        let poll = Limits::default().list_poll;
        tokio::time::sleep(poll * 2 + Duration::from_millis(100)).await;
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

/// The listener refuses a node before it reads the method. So the network
/// check, `get_chain_info`, gets both answers of the access control, and a
/// follower sends no transaction after either (rpc_v0.4 §4.3).
#[tokio::test]
async fn a_network_check_gets_the_refusals_of_the_access_control() {
    let limits = Limits {
        per_follower: 1,
        ..Limits::default()
    };
    let s = setup(&["follower-a"], limits).await;
    let ask = |name: &str| {
        let check = request("get_chain_info", &Value::Null);
        let post = s.http(name).post(s.url()).json(&check);
        async move { post.send().await.unwrap().json::<Value>().await.unwrap() }
    };

    // Trusted, and not on the list.
    let answer = ask("follower-b").await;
    assert_eq!(answer["error"]["code"], json!(-32603), "{answer}");
    assert_eq!(answer["error"]["data"], json!({"kind": "not_authorized"}));
    let (kind, message) = failure(&s.follower("follower-b"), &transfer(1, 0)).await;
    assert_eq!(kind, SubmitFailure::NotAuthorized, "{message}");
    assert_eq!(s.producer.submissions(), 0);

    // On the list, and another connection holds its one place.
    let mut held = s.open(raw_tls(&s.files, Some("follower-a"), "producer", TLS13)).await;
    let answer = send_on(&mut held, &transfer(1, 0)).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    let answer = ask("follower-a").await;
    assert_eq!(answer["error"]["code"], json!(-32603), "{answer}");
    assert_eq!(answer["error"]["data"], json!({"kind": "producer_error"}));
    let (kind, message) = failure(&s.follower("follower-a"), &transfer(1, 1)).await;
    assert_eq!(kind, SubmitFailure::NotDelivered, "{message}");
    assert!(message.contains("too many connections"), "{message}");
    assert_eq!(s.producer.submissions(), 1);

    // The place is free again: the same check is answered.
    drop(held);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let answer = ask("follower-a").await;
    let chain = format!("0x{}", Genesis::dev().chain_id);
    assert_eq!(answer["result"]["chain_id"], json!(chain), "{answer}");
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

    s.relist(&["follower-b"]).await;
    let (kind, message) = failure(&route, &transfer(1, 1)).await;
    assert_eq!(kind, SubmitFailure::NotAuthorized, "{message}");
    admitted(&s.follower("follower-b"), &transfer(1, 1)).await;

    s.relist(&["follower-a"]).await;
    admitted(&route, &transfer(1, 2)).await;
    assert_eq!(s.producer.submissions(), 3);

    // Unreadable in three ways: no one is accepted, the listed included.
    s.files.write("listener.json", "{");
    s.list_read().await;
    let (kind, _) = failure(&route, &transfer(1, 3)).await;
    assert_eq!(kind, SubmitFailure::NotAuthorized);
    s.relist(&[]).await;
    let (kind, _) = failure(&route, &transfer(1, 3)).await;
    assert_eq!(kind, SubmitFailure::NotAuthorized);
    std::fs::remove_file(s.files.path("listener.json")).unwrap();
    s.list_read().await;
    let (kind, _) = failure(&route, &transfer(1, 3)).await;
    assert_eq!(kind, SubmitFailure::NotAuthorized);
    assert_eq!(s.producer.submissions(), 3);

    s.relist(&["follower-a"]).await;
    admitted(&route, &transfer(1, 3)).await;
}

// ── withdrawal, resumption and expiry (SEC-02) ───────────────────────

type Open = tokio_rustls::client::TlsStream<TcpStream>;

impl Setup {
    /// A TLS connection as `identity`, with nothing sent on it yet.
    async fn open(&self, tls: ClientConfig) -> Open {
        let connector = tokio_rustls::TlsConnector::from(Arc::new(tls));
        let stream = TcpStream::connect(self.address).await.unwrap();
        let name = "localhost".try_into().unwrap();
        connector.connect(name, stream).await.unwrap()
    }
}

/// Sends one submission on an open connection, and gives its answer. The
/// connection may stay open after it.
async fn send_on(stream: &mut Open, tx: &(Transaction, Hash)) -> String {
    let body = request("submit_transaction", &json!(tx.0)).to_string();
    let head = format!(
        "POST /rpc HTTP/1.1\r\nhost: localhost\r\ncontent-length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all((head + &body).as_bytes()).await.unwrap();
    read_answer(stream).await
}

/// One HTTP answer from `stream`, or what came before the connection ended.
async fn read_answer(stream: &mut Open) -> String {
    let mut answer = Vec::new();
    let mut buffer = [0u8; 4096];
    let complete = |bytes: &[u8]| {
        let text = String::from_utf8_lossy(bytes);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            return false;
        };
        let length = head
            .lines()
            .find_map(|l| {
                l.to_ascii_lowercase().strip_prefix("content-length: ").map(str::to_owned)
            })
            .and_then(|n| n.trim().parse::<usize>().ok());
        length.is_some_and(|n| body.len() >= n)
    };
    let read = async {
        while !complete(&answer) {
            match stream.read(&mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(n) => answer.extend_from_slice(&buffer[..n]),
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(20), read).await;
    String::from_utf8_lossy(&answer).into_owned()
}

/// A connection that was accepted before the node was withdrawn carries
/// nothing afterwards, whether the list lost the node or became unreadable.
#[tokio::test]
async fn an_open_connection_does_not_outlive_the_withdrawal() {
    let s = setup(&["follower-a", "follower-b"], Limits::default()).await;
    let tls = || raw_tls(&s.files, Some("follower-a"), "producer", TLS13);
    for (nonce, what) in ["removed", "unreadable", "missing"].iter().enumerate() {
        let tx = transfer(1, nonce as u64);
        s.relist(&["follower-a", "follower-b"]).await;
        let (mut kept, mut control) = (s.open(tls()).await, s.open(tls()).await);
        // Both are past the first check: the producer waits for a request.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let answer = send_on(&mut control, &tx).await;
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        let before = s.producer.submissions();
        match *what {
            "removed" => s.relist(&["follower-b"]).await,
            "unreadable" => {
                s.files.write("listener.json", "{\"schema\": ");
                s.list_read().await;
            }
            _ => {
                std::fs::remove_file(s.files.path("listener.json")).unwrap();
                s.list_read().await;
            }
        }
        // The connection is closed, or refuses: it carries nothing either way.
        let answer = send_on(&mut kept, &tx).await;
        let refused = answer.starts_with("HTTP/1.1 403") && answer.contains("not_authorized");
        assert!(refused || answer.is_empty(), "{what}: {answer}");
        assert_eq!(s.producer.submissions(), before, "{what}");
    }
}

/// The list changes while a follower sends as fast as it can: once the change
/// is made, nothing more of it reaches admission.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_is_admitted_after_a_withdrawal_under_load() {
    let s = setup(&["follower-a", "follower-b"], Limits::default()).await;
    let route = Arc::new(s.follower("follower-a"));
    let tx = Arc::new(transfer(1, 0));
    let stop = Arc::new(AtomicBool::new(false));
    let senders: Vec<_> = (0..6)
        .map(|_| {
            let (route, tx, stop) = (Arc::clone(&route), Arc::clone(&tx), Arc::clone(&stop));
            tokio::spawn(async move {
                let (mut admitted, mut refused) = (0, 0);
                while !stop.load(Ordering::SeqCst) {
                    match route.submit(&tx.0, &tx.1).await {
                        Ok(_) => admitted += 1,
                        Err(e) => {
                            let kind = e.submit_failure();
                            // A request that crosses the closing of its
                            // connection is in doubt, which is allowed.
                            let known = [
                                SubmitFailure::NotAuthorized,
                                SubmitFailure::NotDelivered,
                                SubmitFailure::OutcomeUnknown,
                            ];
                            assert!(known.contains(&kind), "{kind:?}: {e}");
                            refused += usize::from(kind == SubmitFailure::NotAuthorized);
                        }
                    }
                }
                (admitted, refused)
            })
        })
        .collect();
    while s.producer.submissions() < 20 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // In one step, as the guide says: no moment with an unreadable list.
    let text = s.files.listener(&["follower-b"]).to_string();
    let new = s.files.write("listener.json.new", &text);
    std::fs::rename(new, s.files.path("listener.json")).unwrap();
    // Read by the listener within its poll. What had already passed its last
    // check may still be on its way.
    s.list_read().await;
    let after = s.producer.submissions();
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert_eq!(
        s.producer.submissions(),
        after,
        "admitted after the withdrawal"
    );
    stop.store(true, Ordering::SeqCst);
    let (mut admitted, mut refused) = (0, 0);
    for sender in senders {
        let (a, b) = sender.await.unwrap();
        admitted += a;
        refused += b;
    }
    assert!(admitted >= 20 && refused >= 10, "{admitted}, {refused}");
}

/// Every connection proves its certificate. A client that would resume a
/// session is given nothing to resume, and does a full handshake.
#[tokio::test]
async fn a_session_is_never_resumed() {
    let s = setup(&["follower-a"], Limits::default()).await;
    let mut tls = raw_tls(&s.files, Some("follower-a"), "producer", TLS13);
    tls.resumption = rustls::client::Resumption::in_memory_sessions(8);
    tls.enable_early_data = true;
    for nonce in 0..3 {
        let mut stream = s.open(tls.clone()).await;
        assert!(stream.get_mut().1.early_data().is_none(), "early data");
        let answer = send_on(&mut stream, &transfer(1, nonce)).await;
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        let session = stream.get_ref().1;
        assert_eq!(session.handshake_kind(), Some(rustls::HandshakeKind::Full));
        assert_eq!(session.tls13_tickets_received(), 0);
    }
}

/// The producer's clock, set by the test.
#[derive(Debug)]
struct Clock(std::sync::atomic::AtomicU64);

impl rustls::time_provider::TimeProvider for Clock {
    fn current_time(&self) -> Option<UnixTime> {
        let seconds = self.0.load(Ordering::SeqCst);
        Some(UnixTime::since_unix_epoch(Duration::from_secs(seconds)))
    }
}

/// A certificate's dates are checked at each request, by the handshake's clock:
/// one that expires while its connection is open is refused at its next
/// request there, and at the next handshake.
#[tokio::test]
async fn a_certificate_that_expires_on_an_open_connection_is_refused_at_the_next() {
    let end = 4_922_899_199; // 2125-12-31T23:59:59Z, when the certificates end
    let clock = Arc::new(Clock((end - 60).into()));
    let files = Files::new();
    let path = files.write(
        "listener.json",
        &files.listener(&["follower-a"]).to_string(),
    );
    let mut config = ListenerConfig::load(&path, &[]).unwrap();
    let mut tls = ServerConfig::clone(&config.tls);
    tls.time_provider = clock.clone();
    config.tls = Arc::new(tls);
    let s = start(files, config, Limits::default()).await;
    let mut kept = s.open(raw_tls(&s.files, Some("follower-a"), "producer", TLS13)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let answer = send_on(&mut kept, &transfer(1, 0)).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    clock.0.store(end + 60, Ordering::SeqCst);
    let answer = send_on(&mut kept, &transfer(1, 1)).await;
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    assert!(answer.contains("not_authorized"), "{answer}");
    let (kind, message) = failure(&s.follower("follower-a"), &transfer(1, 1)).await;
    assert_eq!(kind, SubmitFailure::NotDelivered, "{message}");
    assert_eq!(s.producer.submissions(), 1);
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
            request: Duration::from_millis(exchange_ms),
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
    s.relist(&["follower-b"]).await;
    let (kind, message) = failure(&route, &transfer(1, 1)).await;
    assert_eq!(kind, SubmitFailure::NotAuthorized, "{message}");
    assert_eq!(s.producer.submissions(), 1);
}

/// A link that passes a limited number of bytes each way, and then breaks.
struct Link {
    address: SocketAddr,
    up: Arc<AtomicUsize>,
    down: Arc<AtomicUsize>,
    /// Connections opened through it.
    opened: Arc<AtomicUsize>,
    /// Ends every connection open now, with no word to either side.
    cut: Arc<tokio::sync::Notify>,
}

async fn link(to: SocketAddr) -> Link {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let up = Arc::new(AtomicUsize::new(usize::MAX));
    let down = Arc::new(AtomicUsize::new(usize::MAX));
    let limits = (Arc::clone(&up), Arc::clone(&down));
    let (opened, cut) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(tokio::sync::Notify::new()),
    );
    let (count, cutter) = (Arc::clone(&opened), Arc::clone(&cut));
    tokio::spawn(async move {
        loop {
            let (client, _) = listener.accept().await.unwrap();
            count.fetch_add(1, Ordering::SeqCst);
            let limits = [&limits.0, &limits.1].map(|l| l.load(Ordering::SeqCst));
            let cutter = Arc::clone(&cutter);
            tokio::spawn(async move {
                let server = TcpStream::connect(to).await.unwrap();
                let (client_read, client_write) = client.into_split();
                let (server_read, server_write) = server.into_split();
                // Both ends are dropped as soon as either direction stops.
                tokio::select! {
                    () = pass(client_read, server_write, limits[0]) => {}
                    () = pass(server_read, client_write, limits[1]) => {}
                    () = cutter.notified() => {}
                }
            });
        }
    });
    Link {
        address,
        up,
        down,
        opened,
        cut,
    }
}

async fn pass(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    mut left: usize,
) {
    let mut buffer = [0u8; 2048];
    while left > 0 {
        let want = left.min(buffer.len());
        let Ok(n @ 1..) = from.read(&mut buffer[..want]).await else {
            break;
        };
        if to.write_all(&buffer[..n]).await.is_err() {
            break;
        }
        left -= n;
    }
    // Let the last bytes arrive before the connection goes.
    tokio::time::sleep(Duration::from_millis(5)).await;
}

/// SEC-03. The connection breaks at every point of a submission, going up and
/// coming down. Whenever the producer's admission saw the transaction, the
/// follower never says that it was not delivered, refused or not authorized.
#[tokio::test]
async fn wherever_the_connection_breaks_no_admission_is_denied() {
    let s = setup(
        &["follower-a"],
        Limits {
            rate: mbongo_network::rate_limit::InboundRateConfig {
                global_burst: 10_000,
                source_burst: 10_000,
                ..Limits::default().rate
            },
            ..Limits::default()
        },
    )
    .await;
    let link = link(s.address).await;
    let mut file = s.files.endpoint("follower-a", link.address.port());
    // By address: Windows tries "localhost" on IPv6 first, and waits.
    file["url"] = json!(format!("https://{}", link.address));
    let path = s.files.write("endpoint.json", &file.to_string());
    // Connections are reused, so each step has a route of its own, and so a
    // new connection that carries the network check and then the
    // transaction.
    let route = || Setup::route(ProducerEndpoint::load(&path, &[]).unwrap(), 5_000);
    let tx = transfer(1, 0);
    let (mut unknown, mut unknown_but_admitted, mut not_delivered, mut accepted) = (0, 0, 0, 0);
    // Going up, past the whole request. Coming down, past the whole answer.
    let points = (0..34).map(|n| (true, n * 100)).chain((0..60).map(|n| (false, 400 + n * 40)));
    for (step, (going_up, bytes)) in points.enumerate() {
        link.up.store(usize::MAX, Ordering::SeqCst);
        link.down.store(usize::MAX, Ordering::SeqCst);
        let route = route();
        let broken = if going_up { &link.up } else { &link.down };
        broken.store(bytes, Ordering::SeqCst);

        let before = s.producer.submissions();
        let result = route.submit(&tx.0, &tx.1).await;
        tokio::time::sleep(Duration::from_millis(15)).await;
        let reached = s.producer.submissions() > before;
        match result.map_err(|e| (e.submit_failure(), e.to_string())) {
            Ok(_) => {
                assert!(reached, "step {step}: accepted by no one");
                accepted += 1;
            }
            Err((SubmitFailure::OutcomeUnknown, _)) => {
                unknown += 1;
                unknown_but_admitted += usize::from(reached);
            }
            Err((SubmitFailure::NotDelivered, why)) => {
                assert!(!reached, "step {step}: admitted, and reported as {why}");
                not_delivered += 1;
            }
            Err((other, why)) => panic!("step {step}: {other:?}: {why}"),
        }
    }
    println!(
        "{not_delivered} not delivered, {unknown} unknown ({unknown_but_admitted} of them \
         admitted), {accepted} accepted"
    );
    // Each outcome was really reached.
    assert!(not_delivered > 10 && unknown > 10 && accepted > 3);
    assert!(
        unknown_but_admitted > 3,
        "no answer was lost after admission"
    );
}

/// SEC-03. The producer dies after admission and before its answer. It loses
/// its mempool, so nobody can say what happened: the follower says just that.
/// Sent again to the restarted producer, the transaction is in one block.
#[tokio::test]
async fn a_producer_that_dies_after_admission_leaves_an_unknown_outcome() {
    let files = Files::new();
    let path = files.write(
        "listener.json",
        &files.listener(&["follower-a"]).to_string(),
    );
    let load = || ListenerConfig::load(&path, &[]).unwrap();
    let (first, second) = (producer(), producer());
    let machine = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (config, node) = (load(), first.clone());
    let bound = machine.spawn(async move {
        let listener = TcpListener::bind(config.listen).await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(run(listener, config, Limits::default(), node));
        address
    });
    let address = bound.await.unwrap();
    let s = Setup {
        files,
        producer: first.clone(),
        address,
    };
    let route = Arc::new(s.follower("follower-a"));
    first.silent.store(true, Ordering::SeqCst);
    let tx = transfer(1, 0);
    let waiting = {
        let (route, tx) = (Arc::clone(&route), tx.clone());
        tokio::spawn(async move { failure(&route, &tx).await })
    };
    while first.submissions() == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(first.node.is_pending(&tx.1).await);
    machine.shutdown_background();
    let (kind, message) = waiting.await.unwrap();
    assert_eq!(kind, SubmitFailure::OutcomeUnknown, "{message}");

    let (kind, message) = failure(&route, &tx).await;
    assert_eq!(kind, SubmitFailure::NotDelivered, "{message}");
    let listener = rebind(address).await;
    tokio::spawn(run(listener, load(), Limits::default(), second.clone()));
    admitted(&route, &tx).await;
    assert_eq!(second.next_block().await, [tx.1]);
    assert!(second.next_block().await.is_empty());
}

/// SEC-03. One transaction sent at once by two followers, several times each:
/// all are told the same, and it is in one block.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_transaction_sent_many_times_at_once_is_included_once() {
    // Both followers come from 127.0.0.1, and may open eight connections at
    // the same moment: more than the pending places of one source, which is
    // not what this test is about.
    let limits = Limits {
        pending_per_source: 8,
        ..Limits::default()
    };
    let s = setup(&["follower-a", "follower-b"], limits).await;
    let tx = transfer(1, 0);
    let routes = ["follower-a", "follower-b"].map(|name| Arc::new(s.follower(name)));
    let sends: Vec<_> = (0..20)
        .map(|n| {
            let (route, tx) = (Arc::clone(&routes[n % 2]), tx.clone());
            tokio::spawn(async move { route.submit(&tx.0, &tx.1).await.unwrap() })
        })
        .collect();
    for send in sends {
        assert_eq!(send.await.unwrap(), tx.1.to_string());
    }
    assert_eq!(s.producer.submissions(), 20);
    assert_eq!(s.producer.next_block().await, [tx.1]);
    assert!(s.producer.next_block().await.is_empty());
}

/// Listens again where a producer stopped, once the address is free.
async fn rebind(address: SocketAddr) -> TcpListener {
    for _ in 0..100 {
        if let Ok(listener) = TcpListener::bind(address).await {
            return listener;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{address} never became free");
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
    // Its connections end soon, as a stopped producer's would.
    let brief = Limits {
        idle: Duration::from_millis(200),
        ..Limits::default()
    };
    let first = tokio::spawn(run(listener, trusting, brief, producer.clone()));
    let s = Setup {
        files: one,
        producer: producer.clone(),
        address,
    };
    let route = s.follower("follower-a");
    admitted(&route, &transfer(1, 0)).await;

    first.abort();
    let _ = first.await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let listener = rebind(address).await;
    tokio::spawn(run(listener, not, Limits::default(), producer));
    let (kind, message) = failure(&route, &transfer(1, 1)).await;
    assert_eq!(kind, SubmitFailure::OutcomeUnknown, "{message}");
    let (kind, message) = failure(&route, &transfer(1, 1)).await;
    assert_eq!(kind, SubmitFailure::NotDelivered, "{message}");
    assert_eq!(s.producer.submissions(), 1);
}

/// Requests sent one after another on one connection are each answered, in
/// order, and each is admitted once.
#[tokio::test]
async fn requests_on_one_connection_are_answered_in_order() {
    let s = setup(&["follower-a"], Limits::default()).await;
    let mut stream = s.open(raw_tls(&s.files, Some("follower-a"), "producer", TLS13)).await;
    for nonce in 0..5 {
        let tx = transfer(1, nonce);
        let answer = send_on(&mut stream, &tx).await;
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        assert!(answer.contains(&tx.1.to_string()), "{answer}");
    }
    assert_eq!(s.producer.submissions(), 5);
}

/// A request whose body is still arriving when the follower is withdrawn is
/// refused by its own check, made once the body is complete. The connection's
/// closing would end it first; a long grace leaves this check alone to judge.
#[tokio::test]
async fn a_request_that_ends_after_a_withdrawal_is_refused() {
    let limits = Limits {
        close_grace: Duration::from_secs(20),
        ..Limits::default()
    };
    let s = setup(&["follower-a"], limits).await;
    let mut stream = s.open(raw_tls(&s.files, Some("follower-a"), "producer", TLS13)).await;
    let body = request("submit_transaction", &json!(transfer(1, 0).0)).to_string();
    let (start, end) = body.split_at(body.len() / 2);
    let head = format!(
        "POST /rpc HTTP/1.1\r\nhost: localhost\r\ncontent-length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all((head + start).as_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    s.relist(&["follower-b"]).await;
    stream.write_all(end.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    let answer = read_answer(&mut stream).await;
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    assert!(answer.contains("not_authorized"), "{answer}");
    assert_eq!(s.producer.submissions(), 0);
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
/// gets its four places, and does not stop a follower from another address.
#[cfg(not(target_os = "macos"))] // 127.0.0.2 is not configured there
#[tokio::test]
async fn an_idle_source_does_not_stop_a_follower() {
    let limits = Limits::default();
    let s = setup(&["follower-a"], limits).await;
    let held = idle("127.0.0.2", s.address, limits.connections()).await;
    assert!(held.len() > limits.pending_per_source);
    let route = s.follower("follower-a");
    for nonce in 0..20 {
        admitted(&route, &transfer(1, nonce)).await;
    }
    assert_eq!(s.producer.submissions(), 20);
}

/// SEC-01. Hostile sources that fill the pending budget, twelve of them, do not
/// touch a follower that is connected. A follower that has to connect then is
/// refused before its handshake, so it knows that nothing was sent: that is the
/// limit that is left. Forwarding comes back when the connections go.
#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn a_full_pending_budget_spares_connected_followers() {
    let limits = Limits {
        hello: Duration::from_secs(30),
        handshake: Duration::from_secs(30),
        ..Limits::default()
    };
    let s = setup(&["follower-a", "follower-b"], limits).await;
    let connected = s.follower("follower-a");
    admitted(&connected, &transfer(1, 0)).await;
    let sources = limits.pending / limits.pending_per_source;
    assert_eq!(sources, 12);
    let mut held = Vec::new();
    for n in 0..sources {
        held.extend(idle(&format!("127.0.0.{}", 10 + n), s.address, 8).await);
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    for nonce in 1..21 {
        admitted(&connected, &transfer(1, nonce)).await;
    }
    let (kind, message) = failure(&s.follower("follower-b"), &transfer(1, 21)).await;
    assert_eq!(kind, SubmitFailure::NotDelivered, "{message}");
    assert_eq!(s.producer.submissions(), 21);
    drop(held);
    tokio::time::sleep(Duration::from_millis(500)).await;
    admitted(&s.follower("follower-b"), &transfer(1, 21)).await;
}

/// SEC-01. The common rate of new connections can be spent by enough
/// sources. A connected follower does not need a new connection, so it goes
/// on; one that has to connect is refused, and knows that nothing was sent.
#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn a_spent_rate_spares_connected_followers() {
    let mut limits = Limits::default();
    (limits.rate.global_burst, limits.rate.global_per_second) = (24, 0);
    (limits.rate.source_burst, limits.rate.source_per_second) = (10, 0);
    let s = setup(&["follower-a"], limits).await;
    let connected = s.follower("follower-a");
    admitted(&connected, &transfer(1, 0)).await;
    for from in ["127.0.0.2", "127.0.0.3", "127.0.0.4"] {
        drop(idle(from, s.address, 40).await);
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    admitted(&connected, &transfer(1, 1)).await;
    let (kind, message) = failure(&s.follower("follower-a"), &transfer(1, 2)).await;
    assert_eq!(kind, SubmitFailure::NotDelivered, "{message}");
    assert_eq!(s.producer.submissions(), 2);
}

/// The same, from the follower's own address: a new connection is refused
/// while its source's places are held, the follower knows that nothing was
/// sent, and it gets through once the silent connections are let go, after
/// [`Limits::hello`].
#[tokio::test]
async fn a_full_source_is_refused_before_anything_is_sent_and_then_recovers() {
    let limits = Limits {
        pending_per_source: 3,
        hello: Duration::from_millis(800),
        ..Limits::default()
    };
    let s = setup(&["follower-a"], limits).await;
    let held = idle("127.0.0.1", s.address, 3).await;
    let route = s.follower("follower-a");
    let (kind, message) = failure(&route, &transfer(1, 0)).await;
    assert_eq!(kind, SubmitFailure::NotDelivered, "{message}");
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    // The client still holds its ends: the listener let go of them.
    admitted(&route, &transfer(1, 0)).await;
    drop(held);
}

/// New connections are limited by rate. A follower needs one, and then sends
/// on it.
#[tokio::test]
async fn new_connections_are_limited_by_rate() {
    let mut limits = Limits::default();
    limits.rate.source_burst = 2;
    limits.rate.source_per_second = 0;
    let s = setup(&["follower-a"], limits).await;
    for (nonce, route) in (0..2).map(|n| (n * 10, s.follower("follower-a"))) {
        for n in nonce..nonce + 10 {
            admitted(&route, &transfer(1, n)).await;
        }
    }
    let (kind, message) = failure(&s.follower("follower-a"), &transfer(1, 20)).await;
    assert_eq!(kind, SubmitFailure::NotDelivered, "{message}");
    assert_eq!(s.producer.submissions(), 20);
}

/// Limits that refuse every connection after `admitted` of them, and pause for
/// `pause` after 5 refusals.
#[cfg(not(target_os = "macos"))]
fn paced(admitted: u32, pause: Duration) -> Limits {
    let mut limits = Limits {
        refusals: 5,
        refusal_pause: pause,
        ..Limits::default()
    };
    (limits.rate.global_burst, limits.rate.global_per_second) = (admitted, 0);
    limits
}

/// How long the listener takes to close each of these connections, in order.
#[cfg(not(target_os = "macos"))]
async fn closed_after(held: Vec<TcpStream>, since: tokio::time::Instant) -> Vec<Duration> {
    let mut times = Vec::new();
    for mut stream in held {
        let mut byte = [0u8; 1];
        let end = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut byte)).await;
        assert!(
            matches!(end, Ok(Ok(0) | Err(_))),
            "it was not closed: {end:?}"
        );
        times.push(since.elapsed());
    }
    times
}

/// #359. The rate refuses, and refusing is paced: after 5 refusals the
/// listener accepts nothing until the pause has passed.
#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn refusals_by_the_rate_are_paced() {
    let pause = Duration::from_millis(400);
    let s = setup(&["follower-a"], paced(0, pause)).await;
    let since = tokio::time::Instant::now();
    let times = closed_after(idle("127.0.0.2", s.address, 11).await, since).await;
    assert_eq!(times.len(), 11);
    assert!(
        times[4] < pause,
        "the first five are refused at once: {times:?}"
    );
    assert!(
        times[5] >= pause,
        "the sixth waits for one pause: {times:?}"
    );
    assert!(times[10] >= pause * 2, "the eleventh, for two: {times:?}");
}

/// #359. The same when it is a source's pending places that are full.
#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn refusals_for_want_of_a_place_are_paced() {
    let pause = Duration::from_millis(400);
    let mut limits = paced(1_000, pause);
    (limits.hello, limits.handshake) = (Duration::from_secs(30), Duration::from_secs(30));
    let s = setup(&["follower-a"], limits).await;
    let since = tokio::time::Instant::now();
    let mut held = idle("127.0.0.2", s.address, limits.pending_per_source + 6).await;
    let refused = held.split_off(limits.pending_per_source);
    let times = closed_after(refused, since).await;
    assert_eq!(times.len(), 6);
    assert!(
        times[4] < pause,
        "the first five are refused at once: {times:?}"
    );
    assert!(
        times[5] >= pause,
        "the sixth waits for one pause: {times:?}"
    );
}

/// #359. During a pause a connected follower forwards as before, and one that
/// connects waits for its end and is then let in: it is not refused.
#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn a_pause_delays_a_new_follower_and_spares_a_connected_one() {
    let pause = Duration::from_millis(900);
    let s = setup(&["follower-a", "follower-b"], paced(1_000, pause)).await;
    let connected = s.follower("follower-a");
    admitted(&connected, &transfer(1, 0)).await;
    // Four places, then the five refusals that start a pause.
    let mut held = idle("127.0.0.2", s.address, 9).await;
    let since = tokio::time::Instant::now();
    let times = closed_after(held.split_off(4), since).await;
    assert_eq!(times.len(), 5);
    admitted(&connected, &transfer(1, 1)).await;
    assert!(since.elapsed() < pause / 2, "{:?}", since.elapsed());
    admitted(&s.follower("follower-b"), &transfer(1, 2)).await;
    let waited = since.elapsed();
    assert!(waited >= pause / 2, "it did not wait: {waited:?}");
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
        request: Duration::from_millis(1_000),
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

// ── SEC-01: budgets and persistent connections ───────────────────────

impl Setup {
    /// A route that goes through `link`, to count and cut its connections.
    fn route_through(&self, link: &Link, timeout_ms: u64) -> Forwarder {
        let mut file = self.files.endpoint("follower-a", link.address.port());
        // By address: Windows tries "localhost" on IPv6 first, and waits.
        file["url"] = json!(format!("https://{}", link.address));
        let path = self.files.write("endpoint-link.json", &file.to_string());
        Self::route(ProducerEndpoint::load(&path, &[]).unwrap(), timeout_ms)
    }
}

/// A connected follower forwards on the connections it has: 60 transactions,
/// one after another and then 20 at once, take at most four connections, and
/// so at most four handshakes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_follower_reuses_a_few_connections() {
    let s = setup(&["follower-a"], Limits::default()).await;
    let link = link(s.address).await;
    let route = Arc::new(s.route_through(&link, 5_000));
    for nonce in 0..40 {
        admitted(&route, &transfer(1, nonce)).await;
    }
    // Reused. The client opens another when the last one is not back in its
    // pool yet, so the count varies; without reuse it would be 40.
    let before = link.opened.load(Ordering::SeqCst);
    assert!(before <= 8, "{before} connections for 40 requests in a row");
    let sends: Vec<_> = (40..60)
        .map(|nonce| {
            let route = Arc::clone(&route);
            tokio::spawn(
                async move { route.submit(&transfer(1, nonce).0, &transfer(1, nonce).1).await },
            )
        })
        .collect();
    let mut answers = Vec::new();
    for send in sends {
        answers.push(send.await.unwrap());
    }
    // Admission takes nonces in order, so some may be refused as too early:
    // what matters here is the connections.
    assert!(answers.iter().any(Result::is_ok));
    // Without a bound on requests at once it would be 20. The listener's own
    // bound per follower is tested apart.
    let opened = link.opened.load(Ordering::SeqCst) - before;
    assert!(
        opened <= 8,
        "{opened} new connections for 20 requests at once"
    );
}

/// The pending budget: four places for one source, and no more.
#[tokio::test]
async fn one_source_has_four_pending_places() {
    let limits = Limits {
        hello: Duration::from_secs(30),
        ..Limits::default()
    };
    let s = setup(&["follower-a"], limits).await;
    let mut held = idle("127.0.0.1", s.address, limits.pending_per_source).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    // The fifth is closed at once, unread.
    let mut fifth = TcpStream::connect(s.address).await.unwrap();
    let mut byte = [0u8; 1];
    let read = tokio::time::timeout(Duration::from_secs(5), fifth.read(&mut byte)).await;
    assert!(
        matches!(read, Ok(Ok(0) | Err(_))),
        "the fifth was kept: {read:?}"
    );
    // One of the four goes, and a new one takes its place.
    held.pop();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut again = TcpStream::connect(s.address).await.unwrap();
    let read = tokio::time::timeout(Duration::from_millis(500), again.read(&mut byte)).await;
    assert!(read.is_err(), "a free place was refused: {read:?}");
}

/// A client that says nothing is let go after `hello`; one that begins and
/// does not finish its handshake, after `handshake`.
#[tokio::test]
async fn a_silent_or_slow_handshake_is_let_go() {
    let limits = Limits {
        hello: Duration::from_millis(300),
        handshake: Duration::from_millis(900),
        ..Limits::default()
    };
    let s = setup(&["follower-a"], limits).await;
    let started = std::time::Instant::now();
    let mut silent = TcpStream::connect(s.address).await.unwrap();
    let mut rest = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(10), silent.read_to_end(&mut rest)).await;
    let silent_for = started.elapsed();
    assert!(silent_for < Duration::from_millis(900), "{silent_for:?}");

    let started = std::time::Instant::now();
    let mut slow = TcpStream::connect(s.address).await.unwrap();
    // The first bytes of a TLS record, and nothing more.
    slow.write_all(&[0x16, 0x03, 0x01]).await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(10), slow.read_to_end(&mut rest)).await;
    let slow_for = started.elapsed();
    assert!(
        slow_for >= Duration::from_millis(800) && slow_for < Duration::from_millis(2_000),
        "{slow_for:?}"
    );
}

/// The established budget: one certificate holds at most `per_follower`
/// connections, and all followers together at most `established`. Past that a
/// node is told that nothing was admitted, and others keep their places.
#[tokio::test]
async fn established_places_are_bounded_per_follower_and_in_all() {
    let limits = Limits {
        established: 3,
        per_follower: 2,
        ..Limits::default()
    };
    let s = setup(&["follower-a", "follower-b"], limits).await;
    let tls = |name| raw_tls(&s.files, Some(name), "producer", TLS13);
    let mut held = Vec::new();
    for (name, nonce) in [("follower-a", 0), ("follower-a", 1)] {
        let mut stream = s.open(tls(name)).await;
        let answer = send_on(&mut stream, &transfer(1, nonce)).await;
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        held.push(stream);
    }
    let mut third = s.open(tls("follower-a")).await;
    let answer = send_on(&mut third, &transfer(1, 2)).await;
    assert!(answer.starts_with("HTTP/1.1 503"), "{answer}");
    assert!(answer.contains("producer_error"), "{answer}");
    let mut other = s.open(tls("follower-b")).await;
    let answer = send_on(&mut other, &transfer(1, 2)).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    let mut fourth = s.open(tls("follower-b")).await;
    let answer = send_on(&mut fourth, &transfer(1, 3)).await;
    assert!(
        answer.starts_with("HTTP/1.1 503"),
        "all three places are held: {answer}"
    );
    // A place given back is taken again.
    drop(held.pop());
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut next = s.open(tls("follower-a")).await;
    let answer = send_on(&mut next, &transfer(1, 3)).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert_eq!(s.producer.submissions(), 4);
}

/// A connection that carries nothing for `idle` ends; the follower opens a new
/// one by itself, and nothing is lost or sent twice.
#[tokio::test]
async fn an_idle_connection_ends_and_the_follower_reconnects() {
    let limits = Limits {
        idle: Duration::from_millis(400),
        ..Limits::default()
    };
    let s = setup(&["follower-a"], limits).await;
    let link = link(s.address).await;
    let route = s.route_through(&link, 5_000);
    admitted(&route, &transfer(1, 0)).await;
    tokio::time::sleep(Duration::from_millis(1_000)).await;
    admitted(&route, &transfer(1, 1)).await;
    assert_eq!(link.opened.load(Ordering::SeqCst), 2);
    assert_eq!(s.producer.submissions(), 2);
}

/// A connection reaches `max_age` while a follower sends all the time: its next
/// answer says that it ends, and the next request uses a new connection. No
/// request crosses the closing, so none is reported in doubt.
// Many handshakes, client and listener in one process: on one thread, the
// list's reader can fall behind and the listener then refuses everyone, as it
// should. The node runs on several threads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connection_that_reaches_its_age_ends_between_requests() {
    let limits = Limits {
        max_age: Duration::from_millis(500),
        ..Limits::default()
    };
    let s = setup(&["follower-a"], limits).await;
    let link = link(s.address).await;
    let route = s.route_through(&link, 5_000);
    let started = std::time::Instant::now();
    let mut nonce = 0;
    while started.elapsed() < Duration::from_millis(2_200) {
        admitted(&route, &transfer(1, nonce)).await;
        nonce += 1;
        if nonce % 32 == 0 {
            s.producer.next_block().await;
        }
    }
    let opened = link.opened.load(Ordering::SeqCst);
    // Renewed, at least once, and not for every request.
    assert!(
        (2..=8).contains(&opened),
        "{opened} connections for {nonce} requests"
    );
    assert_eq!(s.producer.submissions(), nonce as usize);
}

/// A5. A follower taken off the list loses its open connections within a
/// second, idle ones included, and the next request, if any, is refused.
#[tokio::test]
async fn a_withdrawal_closes_open_connections() {
    let s = setup(&["follower-a", "follower-b"], Limits::default()).await;
    let tls = |name| raw_tls(&s.files, Some(name), "producer", TLS13);
    let mut withdrawn = s.open(tls("follower-a")).await;
    let mut kept = s.open(tls("follower-b")).await;
    for (stream, nonce) in [(&mut withdrawn, 0), (&mut kept, 1)] {
        let answer = send_on(stream, &transfer(1, nonce)).await;
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    }
    let changed = std::time::Instant::now();
    s.relist(&["follower-b"]).await;
    let mut rest = Vec::new();
    let closed =
        tokio::time::timeout(Duration::from_secs(5), withdrawn.read_to_end(&mut rest)).await;
    assert!(closed.is_ok(), "the connection was kept");
    let after = changed.elapsed();
    assert!(after < Duration::from_secs(1), "closed after {after:?}");
    // The other follower's connection is untouched.
    let answer = send_on(&mut kept, &transfer(1, 2)).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert_eq!(s.producer.submissions(), 3);
}

/// A request that hangs in admission has no answer past `request`: the
/// connection ends, and the follower reports an unknown outcome, never a
/// refusal. A request that is merely slow is still answered.
#[tokio::test]
async fn a_request_that_hangs_is_cut_and_its_outcome_is_unknown() {
    let limits = Limits {
        request: Duration::from_millis(500),
        ..Limits::default()
    };
    let s = setup(&["follower-a"], limits).await;
    let route = s.follower("follower-a");
    admitted(&route, &transfer(1, 0)).await;
    s.producer.silent.store(true, Ordering::SeqCst);
    let (kind, message) = failure(&route, &transfer(1, 1)).await;
    assert_eq!(kind, SubmitFailure::OutcomeUnknown, "{message}");
    assert_eq!(s.producer.submissions(), 2, "it reached admission");
    s.producer.silent.store(false, Ordering::SeqCst);
    // Sent again: the same answer as for a pending transaction.
    admitted(&route, &transfer(1, 1)).await;
    assert_eq!(s.producer.next_block().await.len(), 2);
}

/// The producer restarts: the follower's kept connection is gone. The next
/// submission never says that something was admitted when it was not, and once
/// the producer is back, forwarding works with no action.
#[tokio::test]
async fn a_kept_connection_survives_nothing_but_a_restart_is_recovered() {
    let files = Files::new();
    let path = files.write(
        "listener.json",
        &files.listener(&["follower-a"]).to_string(),
    );
    let load = || ListenerConfig::load(&path, &[]).unwrap();
    let producer = producer();
    let machine = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (config, node) = (load(), producer.clone());
    let address = machine
        .spawn(async move {
            let listener = TcpListener::bind(config.listen).await.unwrap();
            let address = listener.local_addr().unwrap();
            tokio::spawn(run(listener, config, Limits::default(), node));
            address
        })
        .await
        .unwrap();
    let s = Setup {
        files,
        producer: producer.clone(),
        address,
    };
    let route = s.follower("follower-a");
    admitted(&route, &transfer(1, 0)).await;
    machine.shutdown_background();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let (kind, message) = failure(&route, &transfer(1, 1)).await;
    assert!(
        [SubmitFailure::NotDelivered, SubmitFailure::OutcomeUnknown].contains(&kind),
        "{kind:?}: {message}"
    );
    assert_eq!(producer.submissions(), 1);
    let listener = rebind(address).await;
    tokio::spawn(run(listener, load(), Limits::default(), producer.clone()));
    admitted(&route, &transfer(1, 1)).await;
    assert_eq!(producer.next_block().await.len(), 2);
}

/// A connection is cut while it is idle, with no word to the follower: the next
/// submission either goes through on a new connection, or is reported as not
/// delivered or unknown. Nothing is admitted twice.
#[tokio::test]
async fn an_idle_connection_cut_by_the_network_is_replaced() {
    let s = setup(&["follower-a"], Limits::default()).await;
    let link = link(s.address).await;
    let route = s.route_through(&link, 5_000);
    admitted(&route, &transfer(1, 0)).await;
    link.cut.notify_waiters();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let tx = transfer(1, 1);
    match route.submit(&tx.0, &tx.1).await {
        Ok(_) => {}
        Err(e) => {
            let kind = e.submit_failure();
            assert!(
                [SubmitFailure::NotDelivered, SubmitFailure::OutcomeUnknown].contains(&kind),
                "{kind:?}: {e}"
            );
            admitted(&route, &tx).await;
        }
    }
    assert_eq!(s.producer.next_block().await.len(), 2);
}

/// The list is read by one task. A list that cannot be read accepts no one
/// within `list_poll`; once it can be read again, the follower is back, with no
/// restart.
#[tokio::test]
async fn the_list_is_followed_as_the_file_changes() {
    let limits = Limits {
        list_poll: Duration::from_millis(100),
        ..Limits::default()
    };
    let s = setup(&["follower-a"], limits).await;
    let route = s.follower("follower-a");
    admitted(&route, &transfer(1, 0)).await;
    s.files.write("listener.json", "{");
    tokio::time::sleep(Duration::from_millis(400)).await;
    let (kind, message) = failure(&route, &transfer(1, 1)).await;
    assert_eq!(kind, SubmitFailure::NotAuthorized, "{message}");
    s.relist(&["follower-a"]).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    admitted(&route, &transfer(1, 1)).await;
    assert_eq!(s.producer.submissions(), 2);
}

/// A connection that is refused after its handshake keeps its pending place
/// until it ends: otherwise refused connections would hold no place at all,
/// and their number no limit.
#[tokio::test]
async fn a_refused_connection_keeps_its_pending_place() {
    let limits = Limits {
        hello: Duration::from_secs(30),
        ..Limits::default()
    };
    // follower-b is trusted by the anchors, and not on the list.
    let s = setup(&["follower-a"], limits).await;
    let mut refused = Vec::new();
    for _ in 0..limits.pending_per_source {
        refused.push(s.open(raw_tls(&s.files, Some("follower-b"), "producer", TLS13)).await);
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    // The source's four places are held: the next connection is closed unread.
    let mut next = TcpStream::connect(s.address).await.unwrap();
    let mut byte = [0u8; 1];
    let read = tokio::time::timeout(Duration::from_secs(2), next.read(&mut byte)).await;
    assert!(
        matches!(read, Ok(Ok(0) | Err(_))),
        "a fifth place was given: {read:?}"
    );
    drop(refused);
}

/// A refused connection ends after its one answer, and does not wait for the
/// handshake time to run out.
#[tokio::test]
async fn a_refused_connection_ends_after_its_answer() {
    let s = setup(&["follower-a"], Limits::default()).await;
    let mut stream = s.open(raw_tls(&s.files, Some("follower-b"), "producer", TLS13)).await;
    let answer = send_on(&mut stream, &transfer(1, 0)).await;
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    let mut byte = [0u8; 1];
    let read = tokio::time::timeout(Duration::from_millis(500), stream.read(&mut byte)).await;
    assert!(matches!(read, Ok(Ok(0) | Err(_))), "still open: {read:?}");
    assert_eq!(s.producer.submissions(), 0);
}

/// A list that has not been read for `list_stale` is not trusted: a stalled
/// disk stops forwarding, rather than keep a withdrawn node in. A read that
/// completes brings it back.
#[tokio::test]
async fn a_list_not_read_in_time_accepts_no_one() {
    let limits = Limits {
        list_poll: Duration::from_millis(1_500),
        list_stale: Duration::from_millis(600),
        ..Limits::default()
    };
    let s = setup(&["follower-a"], limits).await;
    let mut stream = s.open(raw_tls(&s.files, Some("follower-a"), "producer", TLS13)).await;
    let answer = send_on(&mut stream, &transfer(1, 0)).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    // No read since the start: past 600 ms, nothing is trusted.
    tokio::time::sleep(Duration::from_millis(800)).await;
    let answer = send_on(&mut stream, &transfer(1, 1)).await;
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    assert!(answer.contains("not_authorized"), "{answer}");
    // The read at 1.5 s trusts the list again.
    let route = s.follower("follower-a");
    let again = std::time::Instant::now();
    while route.submit(&transfer(1, 1).0, &transfer(1, 1).1).await.is_err() {
        assert!(
            again.elapsed() < Duration::from_secs(5),
            "never trusted again"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        s.producer.next_block().await,
        vec![transfer(1, 0).1, transfer(1, 1).1]
    );
}

/// MB-309-02. A request already checked, waiting for the producer's admission,
/// is stopped when its node is withdrawn: it is refused, and nothing is
/// admitted. One that the producer has finished is answered as it went.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_request_waiting_for_admission_is_stopped_by_a_withdrawal() {
    let s = setup(&["follower-a", "follower-b"], Limits::default()).await;
    let route = s.follower("follower-a");
    admitted(&route, &transfer(1, 0)).await;
    // The producer's writer is held: admission waits for it.
    let writer = s.producer.node.hold_writer().await;
    let waiting = {
        let route = Arc::new(route);
        tokio::spawn(async move { route.submit(&transfer(1, 1).0, &transfer(1, 1).1).await })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(s.producer.submissions(), 2, "it reached the producer");
    let changed = std::time::Instant::now();
    s.relist(&["follower-b"]).await;
    let refused = tokio::time::timeout(Duration::from_secs(5), waiting).await.unwrap().unwrap();
    let waited = changed.elapsed();
    drop(writer);
    let err = refused.unwrap_err();
    assert_eq!(err.submit_failure(), SubmitFailure::NotAuthorized, "{err}");
    assert!(waited < Duration::from_secs(1), "stopped after {waited:?}");
    // Only the first was admitted.
    assert_eq!(s.producer.next_block().await, vec![transfer(1, 0).1]);
}

/// Past its age, a connection is not closed under the follower: its next
/// answer says it ends, so no request crosses the closing.
#[tokio::test]
async fn a_connection_past_its_age_says_so_in_its_next_answer() {
    let limits = Limits {
        max_age: Duration::from_millis(300),
        ..Limits::default()
    };
    let s = setup(&["follower-a"], limits).await;
    let mut stream = s.open(raw_tls(&s.files, Some("follower-a"), "producer", TLS13)).await;
    let answer = send_on(&mut stream, &transfer(1, 0)).await;
    assert!(
        !answer.to_ascii_lowercase().contains("connection: close"),
        "{answer}"
    );
    tokio::time::sleep(Duration::from_millis(600)).await;
    let answer = send_on(&mut stream, &transfer(1, 1)).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(
        answer.to_ascii_lowercase().contains("connection: close"),
        "{answer}"
    );
    assert_eq!(s.producer.submissions(), 2);
}

/// A5, MB-309-02. A withdrawn follower's connection is dropped within
/// `close_grace` of the listener reading the change, even with a request
/// that never completes on it. Nothing of that request is admitted.
#[tokio::test]
async fn a_withdrawal_drops_a_connection_whose_request_never_ends() {
    let s = setup(&["follower-a"], Limits::default()).await;
    let mut stream = s.open(raw_tls(&s.files, Some("follower-a"), "producer", TLS13)).await;
    let body = request("submit_transaction", &json!(transfer(1, 0).0)).to_string();
    let head = format!(
        "POST /rpc HTTP/1.1\r\nhost: localhost\r\ncontent-length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all((head + &body[..body.len() / 2]).as_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    s.relist(&["follower-b"]).await;
    // Read by now; the grace is 250 ms.
    let mut byte = [0u8; 1];
    let read = tokio::time::timeout(Duration::from_millis(600), stream.read(&mut byte)).await;
    assert!(matches!(read, Ok(Ok(0) | Err(_))), "still open: {read:?}");
    assert_eq!(s.producer.submissions(), 0);
}

/// MB-316-01. A follower that sends requests and never reads the answers
/// cannot hold its place: once a write makes no progress for `write_stall`,
/// the connection ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_follower_that_does_not_read_its_answers_loses_its_connection() {
    let limits = Limits {
        write_stall: Duration::from_millis(500),
        per_follower: 1,
        ..Limits::default()
    };
    let s = setup(&["follower-a"], limits).await;
    let mut stream = s.open(raw_tls(&s.files, Some("follower-a"), "producer", TLS13)).await;
    // Requests, one after another, and no answer read: the answers fill the
    // socket buffers, and the producer's writes stop.
    let body = request("get_chain_info", &json!([])).to_string();
    let one = format!(
        "POST /rpc HTTP/1.1\r\nhost: localhost\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    let started = std::time::Instant::now();
    let mut sent = 0usize;
    while started.elapsed() < Duration::from_secs(20) {
        match tokio::time::timeout(Duration::from_secs(2), stream.write_all(one.as_bytes())).await {
            Ok(Ok(())) => sent += 1,
            Ok(Err(_)) => break,
            // Our own writes stopped too: the producer no longer reads.
            Err(_) => break,
        }
    }
    // Its one place comes back: the same follower connects again.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let mut again = s.open(raw_tls(&s.files, Some("follower-a"), "producer", TLS13)).await;
        let answer = send_on(&mut again, &transfer(1, 0)).await;
        if answer.starts_with("HTTP/1.1 200") {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the place never came back: {answer}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(sent > 0);
    drop(stream);
}

/// MB-309-03. One read is published as one snapshot: its list and its time
/// together. A read that finds the same list refreshes the time and wakes no
/// one; a changed or unreadable list wakes the watchers, and a good read after
/// a bad one brings the list back.
#[test]
fn a_read_is_published_as_one_snapshot() {
    use super::{publish, ListSnapshot};
    use crate::forward_config::Followers;
    let files = Files::new();
    let read = |names: &[&str]| {
        let path = files.write("listener.json", &files.listener(names).to_string());
        Followers::read(&path)
    };
    let t0 = std::time::Instant::now();
    let (changes, mut seen) = tokio::sync::watch::channel(Arc::new(ListSnapshot {
        list: read(&["follower-a"]),
        read_at: t0,
    }));
    seen.borrow_and_update();
    let pair = |seen: &tokio::sync::watch::Receiver<Arc<ListSnapshot>>| {
        let snapshot = Arc::clone(&seen.borrow());
        (snapshot.list.clone(), snapshot.read_at)
    };
    // The same list: a fresh time, and no one woken.
    let t1 = t0 + Duration::from_millis(250);
    assert!(!publish(&changes, read(&["follower-a"]), t1));
    assert!(!seen.has_changed().unwrap());
    assert_eq!(pair(&seen), (read(&["follower-a"]), t1));
    // Withdrawn: both change at once, and watchers are woken.
    let t2 = t1 + Duration::from_millis(250);
    assert!(publish(&changes, read(&["follower-b"]), t2));
    assert!(seen.has_changed().unwrap());
    assert_eq!(pair(&seen), (read(&["follower-b"]), t2));
    // Unreadable, then readable again.
    let t3 = t2 + Duration::from_millis(250);
    assert!(publish(&changes, Err("broken".to_string()), t3));
    assert_eq!(pair(&seen), (Err("broken".to_string()), t3));
    let t4 = t3 + Duration::from_millis(250);
    assert!(publish(&changes, read(&["follower-b"]), t4));
    assert_eq!(pair(&seen), (read(&["follower-b"]), t4));
}

/// MB-309-02. A certificate that expires while its connection is idle loses
/// that connection at the next check, with no request on it: the same check
/// that ends connections when the list goes stale.
#[tokio::test]
async fn an_idle_connection_ends_when_its_certificate_expires() {
    let end = 4_922_899_199; // 2125-12-31T23:59:59Z, when the certificates end
    let clock = Arc::new(Clock((end - 60).into()));
    let files = Files::new();
    let path = files.write(
        "listener.json",
        &files.listener(&["follower-a"]).to_string(),
    );
    let mut config = ListenerConfig::load(&path, &[]).unwrap();
    let mut tls = ServerConfig::clone(&config.tls);
    tls.time_provider = clock.clone();
    config.tls = Arc::new(tls);
    let s = start(files, config, Limits::default()).await;
    let mut kept = s.open(raw_tls(&s.files, Some("follower-a"), "producer", TLS13)).await;
    let answer = send_on(&mut kept, &transfer(1, 0)).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    clock.0.store(end + 60, Ordering::SeqCst);
    // A check every 250 ms, then a grace of 250 ms.
    let mut byte = [0u8; 1];
    let read = tokio::time::timeout(Duration::from_millis(900), kept.read(&mut byte)).await;
    assert!(matches!(read, Ok(Ok(0) | Err(_))), "still open: {read:?}");
}

/// A4. A refused connection gives its pending place back by \`handshake\`
/// after it was accepted, however long its handshake took: refused or not,
/// a pending place is held \`handshake\` at most.
#[tokio::test]
async fn a_refused_connection_ends_by_the_handshake_time_from_its_acceptance() {
    let limits = Limits {
        hello: Duration::from_secs(1),
        handshake: Duration::from_secs(1),
        ..Limits::default()
    };
    // follower-b is trusted by the anchors, and not on the list.
    let s = setup(&["follower-a"], limits).await;
    let started = std::time::Instant::now();
    let tcp = TcpStream::connect(s.address).await.unwrap();
    // Most of the time goes before the handshake; then it is quick.
    tokio::time::sleep(Duration::from_millis(700)).await;
    let tls = raw_tls(&s.files, Some("follower-b"), "producer", TLS13);
    let connector = tokio_rustls::TlsConnector::from(Arc::new(tls));
    let mut stream = connector.connect("localhost".try_into().unwrap(), tcp).await.unwrap();
    let mut byte = [0u8; 1];
    let read = tokio::time::timeout(Duration::from_secs(3), stream.read(&mut byte)).await;
    let ended = started.elapsed();
    assert!(matches!(read, Ok(Ok(0) | Err(_))), "{read:?}");
    assert!(
        ended < Duration::from_millis(1_150),
        "ended {ended:?} after it connected"
    );
}

/// MB-316-01. An established connection lives \`lifetime()\` at most, even idle
/// with a long idle limit.
#[tokio::test]
async fn a_connection_ends_at_its_longest_life() {
    let limits = Limits {
        max_age: Duration::from_millis(300),
        request: Duration::from_millis(300),
        write_stall: Duration::from_millis(300),
        ..Limits::default()
    };
    let s = setup(&["follower-a"], limits).await;
    let started = std::time::Instant::now();
    let mut kept = s.open(raw_tls(&s.files, Some("follower-a"), "producer", TLS13)).await;
    let answer = send_on(&mut kept, &transfer(1, 0)).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    let mut byte = [0u8; 1];
    let read = tokio::time::timeout(Duration::from_secs(5), kept.read(&mut byte)).await;
    assert!(matches!(read, Ok(Ok(0) | Err(_))), "{read:?}");
    let lived = started.elapsed();
    assert!(
        lived < Duration::from_millis(1_500),
        "lived {lived:?}, idle limit 60 s"
    );
}

// ── A4: one time budget for every pending stage, from acceptance ─────

/// A connected pair on loopback: the client's side, then the producer's.
async fn pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).await.unwrap();
    let (server, _) = listener.accept().await.unwrap();
    (client, server)
}

/// MB-318-01. Both deadlines are counted from acceptance; the first byte's is
/// never later than the handshake's.
#[test]
fn the_pending_deadlines_are_counted_from_acceptance() {
    let accepted = std::time::Instant::now();
    let (hello, end) = super::pending_deadlines(accepted, &Limits::default());
    assert_eq!(hello - accepted, Duration::from_secs(1));
    assert_eq!(end - accepted, Duration::from_millis(2_950));
    let long_hello = Limits {
        hello: Duration::from_secs(5),
        ..Limits::default()
    };
    let (hello, end) = super::pending_deadlines(accepted, &long_hello);
    assert_eq!(
        hello, end,
        "the first byte waits no longer than the handshake"
    );
    let none = Limits {
        handshake: Duration::from_millis(10),
        ..Limits::default()
    };
    let (hello, end) = super::pending_deadlines(accepted, &none);
    assert_eq!((hello, end), (accepted, accepted));
}

/// MB-318-01, on a paused clock: a handshake that has begun is seen at once.
#[tokio::test(start_paused = true)]
async fn a_handshake_that_has_begun_is_seen_at_once() {
    let (mut client, server) = pair().await;
    client.write_all(&[0x16]).await.unwrap();
    // Once the byte is known to be there, the clock cannot run ahead of it.
    let mut seen = [0u8; 1];
    assert_eq!(server.peek(&mut seen).await.unwrap(), 1);
    let started = tokio::time::Instant::now();
    let by = started + Duration::from_secs(1);
    assert!(super::begins_by(&server, by).await);
    assert_eq!(started.elapsed(), Duration::ZERO);
}

/// MB-318-01, on a paused clock: a task that starts late waits only for the
/// time its connection has left, here 300 ms of 1 s, not a fresh second.
#[tokio::test(start_paused = true)]
async fn a_late_task_waits_only_for_the_time_left() {
    let (_client, server) = pair().await;
    let started = tokio::time::Instant::now();
    let by = started + Duration::from_millis(300);
    assert!(!super::begins_by(&server, by).await);
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(300) && waited <= Duration::from_millis(301),
        "waited {waited:?}"
    );
}

/// MB-318-01, on a paused clock: a task that starts after its deadline gives
/// up at once, without waiting at all, even with the handshake's bytes there.
#[tokio::test(start_paused = true)]
async fn a_task_past_its_deadline_gives_up_without_waiting() {
    let (mut client, server) = pair().await;
    client.write_all(&[0x16]).await.unwrap();
    let mut seen = [0u8; 1];
    assert_eq!(
        server.peek(&mut seen).await.unwrap(),
        1,
        "the byte is there"
    );
    let started = tokio::time::Instant::now();
    assert!(!super::begins_by(&server, started).await);
    assert_eq!(started.elapsed(), Duration::ZERO);
}

/// MB-318-01, end to end. The task of a silent connection starts 700 ms
/// late. It ends by the handshake's deadline from acceptance, 950 ms; with a
/// fresh wait for the first byte it would end at 1.7 s.
#[tokio::test]
async fn a_late_task_gets_no_fresh_time_for_its_first_byte() {
    let limits = Limits {
        hello: Duration::from_secs(1),
        handshake: Duration::from_secs(1),
        start_delay: Duration::from_millis(700),
        ..Limits::default()
    };
    let s = setup(&["follower-a"], limits).await;
    let started = std::time::Instant::now();
    let mut silent = TcpStream::connect(s.address).await.unwrap();
    let mut byte = [0u8; 1];
    let read = tokio::time::timeout(Duration::from_secs(3), silent.read(&mut byte)).await;
    let ended = started.elapsed();
    assert!(matches!(read, Ok(Ok(0) | Err(_))), "{read:?}");
    assert!(
        ended < Duration::from_millis(1_300),
        "ended {ended:?} after it connected"
    );
}

/// MB-318-01, end to end. A connection whose task starts after its whole
/// budget is closed when it starts, with no handshake, though its client has
/// sent one.
#[tokio::test]
async fn a_connection_whose_time_is_spent_before_its_task_starts_is_closed() {
    let limits = Limits {
        handshake: Duration::from_millis(400),
        start_delay: Duration::from_millis(800),
        ..Limits::default()
    };
    let s = setup(&["follower-a"], limits).await;
    let started = std::time::Instant::now();
    let tcp = TcpStream::connect(s.address).await.unwrap();
    let tls = raw_tls(&s.files, Some("follower-a"), "producer", TLS13);
    let connector = tokio_rustls::TlsConnector::from(Arc::new(tls));
    let name = "localhost".try_into().unwrap();
    let handshake =
        tokio::time::timeout(Duration::from_secs(3), connector.connect(name, tcp)).await;
    let ended = started.elapsed();
    assert!(matches!(handshake, Ok(Err(_))), "the handshake completed");
    assert!(
        ended >= Duration::from_millis(700) && ended < Duration::from_millis(1_400),
        "ended {ended:?} after it connected"
    );
}

/// MB-318-01, with one pending place in all. While a silent connection holds
/// it, another connection is refused. Once its time is spent the place is
/// back, and a listed follower, whose task also starts late, completes its
/// handshake within the time left, moves to its established place, and is
/// answered.
#[tokio::test]
async fn a_spent_pending_place_comes_back_and_a_late_follower_is_established() {
    let limits = Limits {
        pending: 1,
        pending_per_source: 1,
        hello: Duration::from_secs(1),
        handshake: Duration::from_secs(1),
        start_delay: Duration::from_millis(300),
        ..Limits::default()
    };
    let s = setup(&["follower-a"], limits).await;
    let mut silent = TcpStream::connect(s.address).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    // The only pending place is held: this one is dropped at once.
    let mut refused = TcpStream::connect(s.address).await.unwrap();
    let mut byte = [0u8; 1];
    let read = tokio::time::timeout(Duration::from_millis(500), refused.read(&mut byte)).await;
    assert!(matches!(read, Ok(Ok(0) | Err(_))), "{read:?}");
    // The silent one ends by its deadline, and its place comes back.
    let read = tokio::time::timeout(Duration::from_secs(3), silent.read(&mut byte)).await;
    assert!(matches!(read, Ok(Ok(0) | Err(_))), "{read:?}");
    let mut kept = s.open(raw_tls(&s.files, Some("follower-a"), "producer", TLS13)).await;
    let answer = send_on(&mut kept, &transfer(1, 0)).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    // Established, it no longer holds the pending place: a second
    // connection of the same follower gets it, and is answered too.
    let mut second = s.open(raw_tls(&s.files, Some("follower-a"), "producer", TLS13)).await;
    let answer = send_on(&mut second, &transfer(1, 1)).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
}
