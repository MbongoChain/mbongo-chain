//! The status endpoints of real `mbongo-node` processes (S3 PR 4; design §8:
//! T1, T2, T3, T4): a producer, and a follower that forwards to it.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use ed25519_dalek::{Signer, SigningKey};
use mbongo_core::{Address, Genesis, Hash, Transaction, TransactionPayload, TransactionType};
use parity_scale_codec::Encode;
use reqwest::Client;
use serde_json::{json, Value};
use tokio::process::{Child, Command};
use tokio::time::{sleep, Instant};

// Fixed, below the ephemeral range; `scripts/check-harness-ports.mjs` covers them.
const PRODUCER_RPC: u16 = 20954;
const PRODUCER_REST: u16 = 20090;
const PRODUCER_P2P: u16 = 20343;
const FOLLOWER_RPC: u16 = 20955;
const FOLLOWER_REST: u16 = 20091;
const FOLLOWER_P2P: u16 = 20344;

const WAIT: Duration = Duration::from_secs(90);

fn start(data: &Path, ports: [u16; 3], extra: &[&str]) -> Child {
    let [rpc, rest, p2p] = ports.map(|port| port.to_string());
    Command::new(env!("CARGO_BIN_EXE_mbongo-node"))
        .arg("--dev")
        .args(["--rpc-port", &rpc, "--rest-port", &rest])
        .args(["--p2p-port", &p2p])
        .args(["--p2p-host", "127.0.0.1", "--no-mdns", "--data-dir"])
        .arg(data)
        .args(extra)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn mbongo-node")
}

/// The HTTP status and body, or nothing if the node does not answer.
async fn get(client: &Client, port: u16, path: &str) -> Option<(u16, Value)> {
    let url = format!("http://127.0.0.1:{port}{path}");
    let answer = client.get(url).timeout(Duration::from_secs(10)).send().await.ok()?;
    let code = answer.status().as_u16();
    Some((code, answer.json().await.ok()?))
}

/// Waits until `path` answers as `wanted` says, and gives the body.
async fn until(
    client: &Client,
    port: u16,
    path: &str,
    wanted: impl Fn(u16, &Value) -> bool,
) -> Value {
    let deadline = Instant::now() + WAIT;
    let mut last = None;
    while Instant::now() < deadline {
        last = get(client, port, path).await;
        if let Some((code, body)) = &last {
            if wanted(*code, body) {
                return body.clone();
            }
        }
        sleep(Duration::from_millis(100)).await;
    }
    panic!("{path} on {port} never answered as expected: {last:?}");
}

fn transfer() -> (Transaction, Hash) {
    let key = SigningKey::from_bytes(&[0xAA; 32]);
    let mut tx = Transaction {
        tx_type: TransactionType::Transfer,
        sender: Address(key.verifying_key().to_bytes()),
        receiver: Address([0x5F; 32]),
        amount: 11,
        nonce: 0,
        payload: TransactionPayload::None,
        signature: [0; 64],
    };
    tx.signature = key.sign(&tx.signing_payload(&Genesis::dev().chain_id)).to_bytes();
    let hash = Hash(*blake3::hash(&tx.encode()).as_bytes());
    (tx, hash)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_status_of_nodes_and_of_a_transaction() {
    let dir = std::env::temp_dir().join(format!("mbongo-s3-status-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let client = Client::new();
    let boot = format!("/ip4/127.0.0.1/tcp/{PRODUCER_P2P}");
    let to_producer = format!("http://127.0.0.1:{PRODUCER_RPC}/rpc");
    let follower_args = ["--bootnodes", &boot, "--producer-rpc-url", &to_producer];
    let follower_ports = [FOLLOWER_RPC, FOLLOWER_REST, FOLLOWER_P2P];

    // ── A follower alone is alive, and not ready ────────────────────────
    let data = dir.join("follower");
    let mut follower = start(&data, follower_ports, &follower_args);
    let alive = until(&client, FOLLOWER_REST, "/health", |code, _| code == 200).await;
    assert_eq!(alive, json!({"status": "ok"}));
    let (code, body) = get(&client, FOLLOWER_REST, "/ready").await.unwrap();
    assert_eq!(code, 503);
    assert_eq!(body, json!({"ready": false, "not_ready": ["no_peers"]}));

    // ── With its producer, it is ready ──────────────────────────────────
    let producer_args = ["--producer", "--block-time", "1"];
    let _producer = start(
        &dir.join("producer"),
        [PRODUCER_RPC, PRODUCER_REST, PRODUCER_P2P],
        &producer_args,
    );
    until(&client, FOLLOWER_REST, "/ready", |code, _| code == 200).await;
    let status = until(&client, FOLLOWER_REST, "/status", |_, body| {
        body["height"].as_u64() >= Some(1) && body["unverified_peer_height"].is_u64()
    })
    .await;
    assert_eq!(status["role"], json!("follower"));
    assert_eq!(status["peers"], json!(1));
    // The whole answer, named: nothing about addresses, files or keys.
    let fields: BTreeSet<&str> = status.as_object().unwrap().keys().map(String::as_str).collect();
    let expected = [
        "accepts_transactions",
        "evictions",
        "forwards",
        "head_hash",
        "height",
        "last_forwarded_at",
        "mempool",
        "not_ready",
        "peers",
        "ready",
        "role",
        "unverified_peer_height",
    ];
    assert_eq!(fields, BTreeSet::from(expected));
    let (_, status) = get(&client, PRODUCER_REST, "/status").await.unwrap();
    assert_eq!(
        (&status["role"], &status["ready"]),
        (&json!("producer"), &json!(true))
    );

    // ── One transfer, seen from both sides ──────────────────────────────
    let (tx, hash) = transfer();
    let path = format!("/transactions/{hash}/status");
    for port in [PRODUCER_REST, FOLLOWER_REST] {
        let (code, body) = get(&client, port, &path).await.unwrap();
        assert_eq!(code, 200);
        assert_eq!(body, json!({"hash": hash.to_string(), "status": "unknown"}));
    }
    let request = json!({"jsonrpc": "2.0", "method": "submit_transaction", "params": tx, "id": 1});
    let url = format!("http://127.0.0.1:{FOLLOWER_RPC}/rpc");
    let answer = client.post(url).json(&request).send().await.unwrap();
    let answer: Value = answer.json().await.unwrap();
    assert_eq!(answer["result"], json!(hash.to_string()), "{answer}");

    // The follower has it as forwarded until it commits the block itself.
    let (_, now) = get(&client, FOLLOWER_REST, &path).await.unwrap();
    let state = now["status"].as_str().unwrap();
    assert!(["forwarded", "included"].contains(&state), "{now}");
    if state == "forwarded" {
        assert!(now["forwarded_at"].is_u64(), "{now}");
    }
    for port in [PRODUCER_REST, FOLLOWER_REST] {
        until(&client, port, &path, |_, body| {
            body["status"] == json!("included")
        })
        .await;
    }
    let (_, status) = get(&client, FOLLOWER_REST, "/status").await.unwrap();
    assert_eq!(status["forwards"], json!({"accepted": 1}));
    assert!(status["last_forwarded_at"].is_u64());
    assert_eq!(status["mempool"]["pending"], json!(0));

    // ── A restart forgets the events, and not the chain ─────────────────
    follower.kill().await.unwrap();
    let _follower = start(&data, follower_ports, &follower_args);
    let body = until(&client, FOLLOWER_REST, &path, |code, _| code == 200).await;
    assert_eq!(body["status"], json!("included"));
    let (_, status) = get(&client, FOLLOWER_REST, "/status").await.unwrap();
    assert_eq!(status["forwards"], json!({}));

    // ── What was there before is unchanged ──────────────────────────────
    let missing = format!("/transactions/0x{}", "11".repeat(32));
    let (code, body) = get(&client, PRODUCER_REST, &missing).await.unwrap();
    assert_eq!((code, body), (404, json!({"error": "not found"})));
    let (code, _) = get(&client, PRODUCER_REST, "/transactions/zz/status").await.unwrap();
    assert_eq!(code, 400);

    drop((_producer, _follower));
    sleep(Duration::from_millis(500)).await;
    let _ = std::fs::remove_dir_all(&dir);
}
