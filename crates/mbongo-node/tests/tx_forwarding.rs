//! Transactions submitted to a follower, with real `mbongo-node` processes
//! (S3 PR 3; AC4 as revised on 2026-12-11; design §8: F1, F2, F3, F6, F9, F14),
//! over each of the two routes: plain HTTP on loopback, and TLS with a
//! certificate on each side (proposal §9: T2, T3, T4, T7, T9, T10, T13). One
//! machine, so nothing here is evidence about several hosts.
//!
//! A producer, a follower that forwards to it, and a third node whose route is
//! missing, then wrong. The transfers are signed with the public dev identity.
//!
//! - A transfer submitted to the follower is in one block, the same on every
//!   node, and so are the balances.
//! - Two transfers in sequence are both admitted, though the follower has seen
//!   neither in a block.
//! - A refusal, a missing route, a wrong route and a stopped producer each give
//!   their own error, and none of those transactions is ever in a block.
//! - After a restart of the producer, and then of the follower, forwarding
//!   works again with no other action.
//! - Over TLS, a node taken off the producer's list is refused at once, and
//!   accepted again when it is put back, with no restart. No log of any node
//!   holds a private key, and forwarding writes no transaction to one.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use ed25519_dalek::{Signer, SigningKey};
use mbongo_core::{
    Address, Block, ChainId, Genesis, Hash, Transaction, TransactionPayload, TransactionType,
};
use parity_scale_codec::Encode;
use reqwest::Client;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::CertificateDer;
use serde_json::{json, Value};
use tokio::process::{Child, Command};
use tokio::time::{sleep, Instant};

// Fixed, below the ephemeral range; `scripts/check-harness-ports.mjs` covers them.
const PRODUCER_RPC: u16 = 20944;
const PRODUCER_REST: u16 = 20080;
const PRODUCER_P2P: u16 = 20333;
const FOLLOWER_RPC: u16 = 20945;
const FOLLOWER_REST: u16 = 20081;
const FOLLOWER_P2P: u16 = 20334;
const THIRD_RPC: u16 = 20946;
const THIRD_REST: u16 = 20082;
const THIRD_P2P: u16 = 20335;
const FORWARD_RPC: u16 = 20947;

/// The two tests use the same ports.
static PORTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const WAIT: Duration = Duration::from_secs(90);
const RECEIVER: Address = Address([0x5E; 32]);

struct Node {
    rpc: u16,
    rest: u16,
    p2p: u16,
    data: PathBuf,
}

impl Node {
    /// Everything this node writes, over all its runs.
    fn log_path(&self) -> PathBuf {
        self.data.with_extension("log")
    }

    fn log(&self) -> Stdio {
        let path = self.log_path();
        std::fs::File::options().create(true).append(true).open(path).unwrap().into()
    }

    /// Starts this node, and waits until its RPC answers.
    async fn start(&self, client: &Client, extra: &[&str]) -> Child {
        let mut child = Command::new(env!("CARGO_BIN_EXE_mbongo-node"))
            .arg("--dev")
            .args(["--rpc-port", &self.rpc.to_string()])
            .args(["--rest-port", &self.rest.to_string()])
            .args(["--p2p-port", &self.p2p.to_string()])
            .args(["--p2p-host", "127.0.0.1", "--no-mdns", "--data-dir"])
            .arg(&self.data)
            .args(extra)
            .env("RUST_LOG", "debug")
            .stdout(self.log())
            .stderr(self.log())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn mbongo-node");
        let deadline = Instant::now() + WAIT;
        while call(client, self.rpc, "ping", None).await.is_err() {
            if let Some(status) = child.try_wait().unwrap() {
                panic!("the node on {} exited: {status}", self.rpc);
            }
            assert!(Instant::now() < deadline, "RPC {} never came up", self.rpc);
            sleep(Duration::from_millis(100)).await;
        }
        child
    }
}

async fn stop(mut child: Child) {
    child.kill().await.unwrap();
}

/// The result, or the whole JSON-RPC error object. `Null` if nothing answered.
async fn call(
    client: &Client,
    port: u16,
    method: &str,
    params: Option<Value>,
) -> Result<Value, Value> {
    let mut body = json!({ "jsonrpc": "2.0", "method": method, "id": 1 });
    if let Some(params) = params {
        body["params"] = params;
    }
    let sent = client
        .post(format!("http://127.0.0.1:{port}/rpc"))
        .json(&body)
        .timeout(Duration::from_secs(20))
        .send();
    let Ok(response) = sent.await else {
        return Err(Value::Null);
    };
    let mut answer: Value = response.json().await.map_err(|_| Value::Null)?;
    match answer.get_mut("error") {
        Some(error) => Err(error.take()),
        None => Ok(answer["result"].take()),
    }
}

async fn submit(client: &Client, port: u16, tx: &Transaction) -> Result<Value, Value> {
    call(client, port, "submit_transaction", Some(json!(tx))).await
}

/// The `kind` and message of a submission that must fail.
async fn refused(client: &Client, port: u16, tx: &Transaction) -> (String, String) {
    let error = submit(client, port, tx).await.expect_err("it was accepted");
    assert_eq!(error["code"], json!(-32603), "{error}");
    let text = |v: &Value| v.as_str().unwrap().to_string();
    (text(&error["data"]["kind"]), text(&error["message"]))
}

fn transfer(amount: u128, nonce: u64, chain: &ChainId) -> Transaction {
    let key = SigningKey::from_bytes(&[0xAA; 32]);
    let mut tx = Transaction {
        tx_type: TransactionType::Transfer,
        sender: Address(key.verifying_key().to_bytes()),
        receiver: RECEIVER,
        amount,
        nonce,
        payload: TransactionPayload::None,
        signature: [0; 64],
    };
    tx.signature = key.sign(&tx.signing_payload(chain)).to_bytes();
    tx
}

/// `BLAKE3(SCALE(transaction))`, derived here and not by the node.
fn hash_of(tx: &Transaction) -> Hash {
    Hash(*blake3::hash(&tx.encode()).as_bytes())
}

async fn height(client: &Client, port: u16) -> u64 {
    call(client, port, "get_block_height", None).await.unwrap().as_u64().unwrap()
}

/// Every transaction in the blocks `0..=tip` of a node, with its height.
async fn chain(client: &Client, port: u16, tip: u64) -> Vec<(u64, Hash)> {
    let mut found = Vec::new();
    for h in 0..=tip {
        let params = Some(json!({ "height": h }));
        let block = call(client, port, "get_block_by_height", params).await.unwrap();
        let block: Block = serde_json::from_value(block).unwrap();
        assert_eq!(block.header.height, h);
        found.extend(block.body.transactions.iter().map(|tx| (h, hash_of(tx))));
    }
    found
}

/// Balance and nonce, from the node's REST API. `None` without an account.
async fn account(client: &Client, rest: u16, address: &Address) -> Option<(u128, u64)> {
    let url = format!("http://127.0.0.1:{rest}/accounts/{address}");
    let response = client.get(url).send().await.unwrap();
    if response.status().as_u16() == 404 {
        return None;
    }
    let account: Value = response.json().await.unwrap();
    let balance = account["balance"].as_str().unwrap().parse().unwrap();
    Some((balance, account["nonce"].as_u64().unwrap()))
}

/// Waits until every node holds the same tip above `floor`, with exactly the
/// `expected` transactions before it, each once and in this order. Returns the
/// common height.
async fn agreed(client: &Client, nodes: &[&Node], floor: u64, expected: &[&Transaction]) -> u64 {
    let expected: Vec<Hash> = expected.iter().map(|tx| hash_of(tx)).collect();
    let deadline = Instant::now() + WAIT;
    loop {
        let mut heights = Vec::new();
        for node in nodes {
            heights.push(height(client, node.rpc).await);
        }
        let common = *heights.iter().min().unwrap();
        if common > floor {
            let reference = chain(client, nodes[0].rpc, common).await;
            let included: Vec<Hash> = reference.iter().map(|(_, hash)| *hash).collect();
            if included == expected {
                // One chain: the block at the common height commits to all the
                // earlier ones, and to the state.
                let params = || Some(json!({ "height": common }));
                let tip = call(client, nodes[0].rpc, "get_block_by_height", params()).await;
                for node in &nodes[1..] {
                    assert_eq!(
                        call(client, node.rpc, "get_block_by_height", params()).await,
                        tip,
                        "node {} is on another chain",
                        node.rpc
                    );
                    assert_eq!(chain(client, node.rpc, common).await, reference);
                }
                return common;
            }
            assert!(
                included.len() < expected.len(),
                "unexpected transactions: {included:?}"
            );
        }
        assert!(
            Instant::now() < deadline,
            "no agreement above {floor} on {} transactions: {heights:?}",
            expected.len()
        );
        sleep(Duration::from_millis(200)).await;
    }
}

fn node(dir: &Path, name: &str, rpc: u16, rest: u16, p2p: u16) -> Node {
    Node {
        rpc,
        rest,
        p2p,
        data: dir.join(name),
    }
}

// ── certificates ─────────────────────────────────────────────────────

/// TEST ONLY keys, public, from `tests/forward-tls`.
fn tls_file(name: &str) -> Vec<u8> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/forward-tls");
    std::fs::read(Path::new(dir).join(name)).unwrap()
}

/// What the operators of the three nodes would prepare.
struct Certificates(PathBuf);

impl Certificates {
    fn new(dir: &Path) -> Self {
        let dir = dir.join("tls");
        std::fs::create_dir_all(&dir).unwrap();
        let files = ["producer", "follower-a", "follower-b"]
            .iter()
            .flat_map(|n| [format!("{n}.pem"), format!("{n}.key")])
            .chain(["followers.pem".to_string()]);
        for name in files {
            let path = dir.join(&name);
            std::fs::write(&path, tls_file(&name)).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
            }
        }
        Self(dir)
    }

    fn write(&self, name: &str, file: &Value) -> String {
        let path = self.0.join(name);
        std::fs::write(&path, file.to_string()).unwrap();
        path.to_str().unwrap().to_string()
    }

    /// The listener file, accepting one follower.
    fn list(&self, follower: &str) -> String {
        let pem = tls_file(&format!("{follower}.pem"));
        let certificate = CertificateDer::from_pem_slice(&pem).unwrap();
        let suite = rustls::crypto::ring::cipher_suite::TLS13_AES_128_GCM_SHA256;
        let sha256 = suite.tls13().unwrap().common.hash_provider.hash(&certificate);
        self.write(
            "listener.json",
            &json!({
                "schema": "mbongo-forward-listener-v1",
                "listen": format!("127.0.0.1:{FORWARD_RPC}"),
                "certificate": "producer.pem",
                "key": "producer.key",
                "client_anchors": "followers.pem",
                "followers": [{"name": follower, "certificate_sha256": hex::encode(sha256)}],
            }),
        )
    }

    fn endpoint(&self, follower: &str) -> String {
        self.write(
            &format!("{follower}.json"),
            &json!({
                "schema": "mbongo-producer-endpoint-v1",
                "url": format!("https://127.0.0.1:{FORWARD_RPC}"),
                "trust_anchors": "producer.pem",
                "certificate": format!("{follower}.pem"),
                "key": format!("{follower}.key"),
            }),
        )
    }
}

/// How a log could show a transaction: its signature as hex, and as `Debug`
/// prints the bytes.
fn shapes(tx: &Transaction) -> [String; 2] {
    let bytes = format!("{:?}", &tx.signature[..16]);
    [
        hex::encode(tx.signature),
        bytes.trim_matches(['[', ']']).to_string(),
    ]
}

/// The line `debug!("Sync response from {peer}: {response:?}")` of
/// `mbongo-network/src/p2p.rs`, as `env_logger` writes it, and no other.
fn is_synced_block(line: &str) -> bool {
    let Some((head, message)) = line.split_once("] ") else {
        return false;
    };
    let mut words = head.split_whitespace().skip(1);
    words.next() == Some("DEBUG")
        && words.next() == Some("mbongo_network::p2p")
        && words.next().is_none()
        && message.starts_with("Sync response from ")
}

#[test]
fn only_the_synced_block_line_is_left_out() {
    let p2p = "[2026-12-11T00:00:00Z DEBUG mbongo_network::p2p] ";
    assert!(is_synced_block(&format!(
        "{p2p}Sync response from 12D3: Blocks"
    )));
    let others = [
        format!("{p2p}Sync request from 12D3: GetHeight"),
        format!("{p2p}x Sync response from 12D3"),
        p2p.replace("DEBUG", "INFO ") + "Sync response from 12D3",
        p2p.replace("network::p2p", "node::backend") + "Sync response from 12D3",
        "Sync response from 12D3".to_string(),
        String::new(),
    ];
    for line in others {
        assert!(!is_synced_block(&line), "{line}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_follower_takes_transactions_to_the_producer() {
    scenario(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_follower_takes_transactions_to_the_producer_over_tls() {
    scenario(true).await;
}

#[allow(clippy::too_many_lines)]
async fn scenario(tls: bool) {
    let _ports = PORTS.lock().await;
    let dir = std::env::temp_dir().join(format!("mbongo-s3-forward-{tls}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let certificates = Certificates::new(&dir);
    let producer = node(&dir, "producer", PRODUCER_RPC, PRODUCER_REST, PRODUCER_P2P);
    let follower = node(&dir, "follower", FOLLOWER_RPC, FOLLOWER_REST, FOLLOWER_P2P);
    let third = node(&dir, "third", THIRD_RPC, THIRD_REST, THIRD_P2P);
    let client = Client::new();

    let boot = format!("/ip4/127.0.0.1/tcp/{PRODUCER_P2P}");
    let listener = certificates.list("follower-a");
    let mut producer_args = vec!["--producer", "--block-time", "1"];
    // The follower's route, and a wrong one for the third node: a node that is
    // not the producer, or a certificate that is not on the producer's list.
    let (flag, right, wrong) = if tls {
        producer_args.extend(["--forward-listener", &listener]);
        let (a, b) = (
            certificates.endpoint("follower-a"),
            certificates.endpoint("follower-b"),
        );
        ("--producer-endpoint", a, b)
    } else {
        let at = |port| format!("http://127.0.0.1:{port}/rpc");
        ("--producer-rpc-url", at(PRODUCER_RPC), at(FOLLOWER_RPC))
    };
    let follower_args = ["--bootnodes", &boot, flag, &right];

    let producer_run = producer.start(&client, &producer_args).await;
    let follower_run = follower.start(&client, &follower_args).await;
    let third_run = third.start(&client, &["--bootnodes", &boot]).await;
    let all = [&producer, &follower, &third];

    let dev = Genesis::dev().chain_id;
    let sender = transfer(0, 0, &dev).sender;
    let funded = account(&client, PRODUCER_REST, &sender).await.unwrap().0;
    assert_eq!(account(&client, PRODUCER_REST, &RECEIVER).await, None);

    // ── No route: refused, and kept nowhere (F2) ────────────────────────
    let first = transfer(100, 0, &dev);
    let (kind, message) = refused(&client, THIRD_RPC, &first).await;
    assert_eq!(kind, "no_route", "{message}");

    // ── Through the follower, in sequence (F1, F6) ──────────────────────
    let second = transfer(20, 1, &dev);
    for tx in [&first, &second] {
        let hash = submit(&client, FOLLOWER_RPC, tx).await.unwrap();
        assert_eq!(hash, json!(hash_of(tx).to_string()));
    }
    let tip = agreed(&client, &all, 1, &[&first, &second]).await;
    println!("two forwarded transfers agreed on three nodes at height {tip}");
    for n in all {
        assert_eq!(
            account(&client, n.rest, &RECEIVER).await,
            Some((120, 0)),
            "{}",
            n.rest
        );
        assert_eq!(
            account(&client, n.rest, &sender).await,
            Some((funded - 120, 2)),
            "{}",
            n.rest
        );
    }

    // ── What the follower answers itself, and what the producer refuses ─
    // An included transaction gives its hash, and is not included twice: the
    // last agreement counts every transaction.
    let again = submit(&client, FOLLOWER_RPC, &first).await.unwrap();
    assert_eq!(again, json!(hash_of(&first).to_string()));
    let mut forged = transfer(1, 2, &dev);
    forged.amount = 1_000;
    let foreign = transfer(1, 2, &ChainId([0x11; 32]));
    for tx in [&forged, &foreign] {
        let (kind, message) = refused(&client, FOLLOWER_RPC, tx).await;
        assert_eq!(kind, "invalid", "{message}");
    }
    let gap = transfer(1, 9, &dev);
    let (kind, message) = refused(&client, FOLLOWER_RPC, &gap).await;
    assert_eq!(kind, "rejected", "{message}");
    assert_eq!(message, "internal backend error: invalid nonce: expected 2");

    // ── A route that leads nowhere: one hop (F9), or not listed (T3) ────
    stop(third_run).await;
    let third_args = ["--bootnodes", &boot, flag, &wrong];
    let third_run = third.start(&client, &third_args).await;
    let third_tx = transfer(3, 2, &dev);
    let (kind, message) = refused(&client, THIRD_RPC, &third_tx).await;
    let expected = if tls { "not_authorized" } else { "misrouted" };
    assert_eq!(kind, expected, "{message}");

    // ── Taken off the list, and put back, with no restart (T4) ──────────
    if tls {
        certificates.list("follower-b");
        // The listener reads its list every 250 ms.
        sleep(Duration::from_secs(1)).await;
        let (kind, message) = refused(&client, FOLLOWER_RPC, &third_tx).await;
        assert_eq!(kind, "not_authorized", "{message}");
        certificates.list("follower-a");
        sleep(Duration::from_secs(1)).await;
    }

    // ── The producer is down: not delivered, and not queued (F3) ────────
    stop(producer_run).await;
    let lost = transfer(7, 2, &dev);
    let (kind, message) = refused(&client, FOLLOWER_RPC, &lost).await;
    assert_eq!(kind, "not_delivered", "{message}");

    // ── It restarts: the same follower forwards again ───────────────────
    let before = height(&client, FOLLOWER_RPC).await;
    let producer_run = producer.start(&client, &producer_args).await;
    let hash = submit(&client, FOLLOWER_RPC, &third_tx).await.unwrap();
    assert_eq!(hash, json!(hash_of(&third_tx).to_string()));
    let tip = agreed(&client, &all, before + 1, &[&first, &second, &third_tx]).await;
    println!("the producer restarted: agreed at height {tip}");

    // ── The follower restarts: so does its route ────────────────────────
    stop(follower_run).await;
    let follower_run = follower.start(&client, &follower_args).await;
    let last = transfer(4, 3, &dev);
    submit(&client, FOLLOWER_RPC, &last).await.unwrap();
    // Past two more blocks, so that a transaction kept by mistake would show.
    let floor = height(&client, PRODUCER_RPC).await + 2;
    let expected = [&first, &second, &third_tx, &last];
    let tip = agreed(&client, &all, floor, &expected).await;
    println!("the follower restarted: agreed at height {tip}, 4 transactions");
    for n in all {
        assert_eq!(
            account(&client, n.rest, &RECEIVER).await,
            Some((127, 0)),
            "{}",
            n.rest
        );
        assert_eq!(
            account(&client, n.rest, &sender).await,
            Some((funded - 127, 4)),
            "{}",
            n.rest
        );
    }

    stop(third_run).await;
    stop(follower_run).await;
    stop(producer_run).await;

    // ── Nothing secret in what the nodes wrote (T13) ────────────────────
    let keys = ["producer.key", "follower-a.key", "follower-b.key"].map(|name| {
        let text = String::from_utf8(tls_file(name)).unwrap();
        text.lines().nth(1).unwrap().to_string()
    });
    let included = expected.map(shapes);
    let uncommitted = [&forged, &foreign, &gap, &lost].map(shapes);
    for n in all {
        let log = std::fs::read_to_string(n.log_path()).unwrap();
        assert!(log.contains("DEBUG"), "the log was not written");
        for key in &keys {
            assert!(!log.contains(key.as_str()), "{} shows a key", n.rpc);
        }
        // No transaction that no block holds, on any line at all.
        for text in uncommitted.iter().flatten() {
            assert!(!log.contains(text.as_str()), "{} shows {text}", n.rpc);
        }
        // One line of the P2P layer, at the debug level, writes the blocks that
        // a peer serves, which are public. It is left out for transactions in
        // blocks, by its level, its module and its first words.
        for line in log.lines().filter(|line| !is_synced_block(line)) {
            for text in included.iter().flatten() {
                assert!(!line.contains(text.as_str()), "{}: {line}", n.rpc);
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
