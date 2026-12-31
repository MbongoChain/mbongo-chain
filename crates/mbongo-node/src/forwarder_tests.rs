//! The forwarder against a scripted target (design §8: F3, F4, F5, F10, F11,
//! F13). The target is a raw TCP server, so it can also give answers that no
//! node would.

use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use mbongo_core::{Address, Genesis, Hash, Transaction, TransactionPayload, TransactionType};
use mbongo_network::rpc::SubmitFailure;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::{Forwarder, MAX_IN_FLIGHT, MAX_RESPONSE_BYTES};

/// What the target does with one request.
#[derive(Clone)]
enum Reply {
    /// An HTTP answer, as these bytes.
    Raw(Vec<u8>),
    /// Reads the request, and closes the connection without an answer.
    Close,
    /// Reads the request, and answers nothing for as long as the test runs.
    Hang,
}

fn http(status: &str, headers: &str, body: &str) -> Reply {
    Reply::Raw(
        format!(
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n{headers}content-length: \
             {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes(),
    )
}

fn result(value: &Value) -> Reply {
    http(
        "200 OK",
        "",
        &json!({"jsonrpc": "2.0", "result": value, "id": 1}).to_string(),
    )
}

fn error(message: &str, data: Option<Value>) -> Reply {
    let mut error = json!({"code": -32603, "message": message});
    if let Some(data) = data {
        error["data"] = data;
    }
    http(
        "500 Internal Server Error",
        "",
        &json!({"jsonrpc": "2.0", "error": error, "id": 1}).to_string(),
    )
}

fn dev_chain() -> Reply {
    let id = format!("0x{}", Genesis::dev().chain_id);
    result(&json!({"chain_id": id, "genesis_hash": "0x00", "authorities": []}))
}

/// A target that answers each method with a fixed reply, and counts them.
struct Target {
    url: String,
    chain_checks: Arc<AtomicUsize>,
    submissions: Arc<AtomicUsize>,
}

/// Reads one HTTP request, and returns its head and JSON body.
async fn read_request(stream: &mut TcpStream) -> (String, Value) {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let n = stream.read(&mut buffer).await.unwrap();
        assert!(n > 0, "the request was cut off");
        bytes.extend_from_slice(&buffer[..n]);
        let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8(bytes[..end].to_vec()).unwrap().to_lowercase();
        let length: usize = head
            .lines()
            .find_map(|l| l.strip_prefix("content-length: "))
            .unwrap()
            .parse()
            .unwrap();
        if bytes.len() >= end + 4 + length {
            return (head, serde_json::from_slice(&bytes[end + 4..]).unwrap());
        }
    }
}

async fn target(chain: Reply, submit: Reply) -> Target {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/rpc", listener.local_addr().unwrap());
    let chain_checks = Arc::new(AtomicUsize::new(0));
    let submissions = Arc::new(AtomicUsize::new(0));
    let (checks, submitted) = (Arc::clone(&chain_checks), Arc::clone(&submissions));
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let (chain, submit) = (chain.clone(), submit.clone());
            let (checks, submitted) = (Arc::clone(&checks), Arc::clone(&submitted));
            tokio::spawn(async move {
                let (head, body) = read_request(&mut stream).await;
                assert!(head.starts_with("post /rpc http/1.1"), "{head}");
                assert!(head.contains("\r\nx-mbongo-forwarded: 1"), "{head}");
                let reply = match body["method"].as_str().unwrap() {
                    "get_chain_info" => {
                        checks.fetch_add(1, Ordering::SeqCst);
                        chain
                    }
                    "submit_transaction" => {
                        submitted.fetch_add(1, Ordering::SeqCst);
                        submit
                    }
                    other => panic!("the forwarder called {other}"),
                };
                match reply {
                    Reply::Raw(bytes) => {
                        // The client may stop reading an answer that is too large.
                        let _ = stream.write_all(&bytes).await;
                        let _ = stream.shutdown().await;
                    }
                    Reply::Close => {}
                    Reply::Hang => std::future::pending().await,
                }
            });
        }
    });
    Target {
        url,
        chain_checks,
        submissions,
    }
}

impl Target {
    fn counts(&self) -> (usize, usize) {
        (
            self.chain_checks.load(Ordering::SeqCst),
            self.submissions.load(Ordering::SeqCst),
        )
    }
}

/// The forwarder sends what it is given: the caller checked it.
fn transaction() -> (Transaction, Hash) {
    let tx = Transaction {
        tx_type: TransactionType::Transfer,
        sender: Address([1; 32]),
        receiver: Address([2; 32]),
        amount: 3,
        nonce: 4,
        payload: TransactionPayload::None,
        signature: [5; 64],
    };
    let hash = crate::backend::compute_tx_hash(&tx);
    (tx, hash)
}

fn forwarder(url: &str, timeout_ms: u64) -> Forwarder {
    Forwarder::loopback(
        url,
        Duration::from_millis(timeout_ms),
        Genesis::dev().chain_id,
    )
    .unwrap()
}

/// The class and message of one failed forward.
async fn failure(forwarder: &Forwarder) -> (SubmitFailure, String) {
    let (tx, hash) = transaction();
    let err = forwarder.submit(&tx, &hash).await.unwrap_err();
    (err.submit_failure(), err.to_string())
}

/// Fails a test that would otherwise hang.
async fn within<T>(limit: Duration, what: impl Future<Output = T>) -> T {
    tokio::time::timeout(limit, what).await.expect("took longer than its limit")
}

const LIMIT: Duration = Duration::from_secs(30);

#[tokio::test]
async fn an_admitted_transaction_gives_its_hash_and_the_chain_is_checked_once() {
    let (tx, hash) = transaction();
    let target = target(dev_chain(), result(&json!(hash.to_string()))).await;
    let forwarder = forwarder(&target.url, 5000);
    for _ in 0..3 {
        let got = within(LIMIT, forwarder.submit(&tx, &hash)).await.unwrap();
        assert_eq!(got, hash.to_string());
    }
    assert_eq!(target.counts(), (1, 3));
}

#[tokio::test]
async fn no_listener_is_not_delivered() {
    // F3. The port was bound and released, so nothing listens on it.
    let free = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
    let forwarder = forwarder(&format!("http://{free}/rpc"), 5000);
    let (kind, message) = within(LIMIT, failure(&forwarder)).await;
    assert_eq!(kind, SubmitFailure::NotDelivered, "{message}");
}

#[tokio::test]
async fn a_lost_answer_is_an_unknown_outcome_and_is_never_retried() {
    // F4: the request arrived, and the answer did not, whether the connection
    // closed or the deadline passed. One submission each, never two.
    let cut = http("200 OK", "", "{\"jsonrpc\": \"2.0\", \"result\": \"0x");
    let Reply::Raw(mut cut) = cut else {
        unreachable!()
    };
    cut.truncate(cut.len() - 4);
    for (reply, timeout_ms) in [
        (Reply::Close, 5000),
        (Reply::Hang, 500),
        (Reply::Raw(cut), 5000),
    ] {
        let target = target(dev_chain(), reply).await;
        let forwarder = forwarder(&target.url, timeout_ms);
        let (kind, message) = within(LIMIT, failure(&forwarder)).await;
        assert_eq!(kind, SubmitFailure::OutcomeUnknown, "{message}");
        assert_eq!(target.counts(), (1, 1));
    }
}

#[tokio::test]
async fn the_producers_class_and_message_are_passed_on() {
    // F5, F9, F17.
    let cases = [
        (None, SubmitFailure::Rejected),
        (Some("rejected"), SubmitFailure::Rejected),
        (Some("already_included"), SubmitFailure::AlreadyIncluded),
        (Some("producer_error"), SubmitFailure::ProducerError),
        (Some("misrouted"), SubmitFailure::Misrouted),
        // Not a producer's to say.
        (Some("no_route"), SubmitFailure::BadResponse),
        (Some("something new"), SubmitFailure::BadResponse),
    ];
    assert_eq!(cases.len(), 7, "cases stated before they run");
    for (kind, expected) in cases {
        let data = kind.map(|k| json!({ "kind": k }));
        let reply = error("internal backend error: invalid nonce: expected 7", data);
        let target = target(dev_chain(), reply).await;
        let (got, message) = within(LIMIT, failure(&forwarder(&target.url, 5000))).await;
        assert_eq!(got, expected, "{kind:?}");
        // The prefix once, as from the producer itself.
        assert_eq!(message, "internal backend error: invalid nonce: expected 7");
    }
}

#[tokio::test]
async fn a_long_message_is_cut() {
    let reply = error(&"é".repeat(5000), None);
    let target = target(dev_chain(), reply).await;
    let (_, message) = within(LIMIT, failure(&forwarder(&target.url, 5000))).await;
    assert_eq!(message.matches('é').count(), super::MAX_MESSAGE_CHARS);
}

#[tokio::test]
async fn an_answer_that_proves_nothing_is_a_bad_response() {
    // F11. A redirect is not followed: its target would count a request.
    let elsewhere = target(dev_chain(), result(&json!("0x00"))).await;
    let (_, hash) = transaction();
    let good = hash.to_string();
    let envelope = |v: Value| http("200 OK", "", &v.to_string());
    let cases = [
        (
            "another hash",
            result(&json!(format!("0x{}", "ab".repeat(32)))),
        ),
        ("not a string", result(&json!({"hash": good}))),
        ("not JSON", http("200 OK", "", "<html>")),
        ("empty", http("200 OK", "", "")),
        (
            "another id",
            envelope(json!({"jsonrpc": "2.0", "result": good, "id": 2})),
        ),
        ("no version", envelope(json!({"result": good, "id": 1}))),
        (
            "result and error",
            envelope(
                json!({"jsonrpc": "2.0", "result": good, "error": {"code": 1, "message": ""}, "id": 1}),
            ),
        ),
        ("neither", envelope(json!({"jsonrpc": "2.0", "id": 1}))),
        (
            "a batch",
            envelope(json!([{"jsonrpc": "2.0", "result": good, "id": 1}])),
        ),
        (
            "too large",
            http("200 OK", "", &" ".repeat(MAX_RESPONSE_BYTES + 1)),
        ),
        (
            "a redirect",
            http(
                "307 Temporary Redirect",
                &format!("location: {}\r\n", elsewhere.url),
                "",
            ),
        ),
    ];
    assert_eq!(cases.len(), 11, "cases stated before they run");
    for (name, reply) in cases {
        let target = target(dev_chain(), reply).await;
        let (kind, message) = within(LIMIT, failure(&forwarder(&target.url, 5000))).await;
        assert_eq!(kind, SubmitFailure::BadResponse, "{name}: {message}");
        assert_eq!(target.counts(), (1, 1), "{name}");
    }
    assert_eq!(elsewhere.counts(), (0, 0), "a redirect was followed");
}

#[tokio::test]
async fn nothing_is_sent_to_a_target_of_another_network() {
    // F13. A target that cannot show that it runs this network gets no
    // transaction, and no such failure leaves the outcome in doubt.
    let other = json!({"chain_id": format!("0x{}", "11".repeat(32))});
    let cases = [
        ("another network", result(&other), SubmitFailure::Misrouted),
        ("no chain id", result(&json!({})), SubmitFailure::Misrouted),
        ("an error", error("no", None), SubmitFailure::Misrouted),
        (
            "an error of another class",
            error("no", Some(json!({"kind": "rejected"}))),
            SubmitFailure::Misrouted,
        ),
        // The two refusals of a forward listener's access control.
        (
            "a node that is not accepted",
            error("no", Some(json!({"kind": "not_authorized"}))),
            SubmitFailure::NotAuthorized,
        ),
        (
            "no place left for the connection",
            error("no", Some(json!({"kind": "producer_error"}))),
            SubmitFailure::NotDelivered,
        ),
        (
            "not a node",
            http("200 OK", "", "hello"),
            SubmitFailure::Misrouted,
        ),
        ("no answer", Reply::Close, SubmitFailure::NotDelivered),
        ("a late answer", Reply::Hang, SubmitFailure::NotDelivered),
    ];
    assert_eq!(cases.len(), 9, "cases stated before they run");
    for (name, chain, expected) in cases {
        let target = target(chain, result(&json!("unused"))).await;
        let (kind, message) = within(LIMIT, failure(&forwarder(&target.url, 500))).await;
        assert_eq!(kind, expected, "{name}: {message}");
        assert_eq!(target.counts(), (1, 0), "{name}");
    }
}

#[tokio::test]
async fn a_forward_that_gets_no_connection_in_time_is_not_delivered() {
    // Every connection of the route is in use until the deadline.
    let target = target(dev_chain(), result(&json!("unused"))).await;
    let mut forwarder = forwarder(&target.url, 300);
    forwarder.connections = Some(tokio::sync::Semaphore::new(0));
    let (kind, message) = within(LIMIT, failure(&forwarder)).await;
    assert_eq!(kind, SubmitFailure::NotDelivered, "{message}");
    assert!(message.contains("no connection free"), "{message}");
    assert_eq!(target.counts(), (0, 0));
}

#[tokio::test]
async fn the_network_is_checked_again_after_a_bad_answer_only() {
    // A refusal is a healthy answer. After a lost one, the target may have
    // been replaced.
    for (reply, checks) in [(error("no", None), 1), (Reply::Close, 2)] {
        let target = target(dev_chain(), reply).await;
        let forwarder = forwarder(&target.url, 5000);
        within(LIMIT, failure(&forwarder)).await;
        within(LIMIT, failure(&forwarder)).await;
        assert_eq!(target.counts(), (checks, 2));
    }
}

#[tokio::test]
async fn forwards_beyond_the_limit_are_refused_at_once() {
    // F10. The target never answers, so each accepted forward stays in flight
    // until its deadline, well after the last one is counted.
    let target = target(dev_chain(), Reply::Hang).await;
    let forwarder = Arc::new(forwarder(&target.url, 20_000));
    let mut held = Vec::new();
    for _ in 0..MAX_IN_FLIGHT {
        let forwarder = Arc::clone(&forwarder);
        held.push(tokio::spawn(async move { failure(&forwarder).await }));
    }
    within(LIMIT, async {
        while target.counts().1 < MAX_IN_FLIGHT {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    let started = std::time::Instant::now();
    let (kind, message) = within(LIMIT, failure(&forwarder)).await;
    assert_eq!(kind, SubmitFailure::NotDelivered, "{message}");
    assert!(message.contains("too many"), "{message}");
    assert!(started.elapsed() < Duration::from_secs(5), "it was queued");
    assert_eq!(target.counts().1, MAX_IN_FLIGHT, "the excess was sent");
    for task in held {
        task.abort();
        let _ = task.await;
    }
    // The slots are free again: the next one is sent.
    let next = Arc::clone(&forwarder);
    let task = tokio::spawn(async move { failure(&next).await });
    within(LIMIT, async {
        while target.counts().1 < MAX_IN_FLIGHT + 1 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    task.abort();
}
