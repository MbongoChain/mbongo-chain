//! What a node writes to its log when a peer answers a sync request: the
//! line of `p2p.rs` that reports every answer, read from the captured log of
//! two real nodes. A test binary of its own, because it installs the logger.

use std::net::Ipv4Addr;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use mbongo_core::{Address, Block, BlockBody, BlockHeader, ChainId, Hash, Transaction};
use mbongo_core::{TransactionPayload, TransactionType};
use mbongo_network::{P2PNode, SyncCommand, SyncEvent, SyncRequest, SyncResponse};
use tokio::time::timeout;

// Fixed, below the ephemeral range; `scripts/check-harness-ports.mjs` covers it.
const ANSWERING_P2P: u16 = 27141;
const WAIT: Duration = Duration::from_secs(30);
const CHAIN: ChainId = ChainId([0x5b; 32]);

/// Every record of this process, at every level.
fn captured() -> &'static Mutex<Vec<String>> {
    struct Capture;
    static LINES: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    impl log::Log for Capture {
        fn enabled(&self, _: &log::Metadata<'_>) -> bool {
            true
        }
        fn log(&self, record: &log::Record<'_>) {
            let line = format!("{} {}", record.level(), record.args());
            captured().lock().unwrap().push(line);
        }
        fn flush(&self) {}
    }
    LINES.get_or_init(|| {
        log::set_boxed_logger(Box::new(Capture)).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
        Mutex::default()
    })
}

/// A transaction whose signature is easy to find in a log.
fn marked(nonce: u64) -> Transaction {
    Transaction {
        tx_type: TransactionType::Transfer,
        sender: Address([0x11; 32]),
        receiver: Address([0x22; 32]),
        amount: 1,
        nonce,
        payload: TransactionPayload::None,
        signature: [0xEE; 64],
    }
}

fn blocks() -> Vec<(Hash, Block)> {
    (1..=4)
        .map(|height| {
            let block = Block {
                header: BlockHeader {
                    parent_hash: Hash([0; 32]),
                    state_root: Hash([0; 32]),
                    transactions_root: Hash([0; 32]),
                    timestamp: 0,
                    height,
                    producer: Address([0x33; 32]),
                },
                body: BlockBody {
                    transactions: (0..50).map(marked).collect(),
                },
                producer_signature: [0x44; 64],
            };
            (Hash([0; 32]), block)
        })
        .collect()
}

/// The text a peer sends instead of blocks: a forged line, escape sequences,
/// and far more than a log line should hold.
fn forged() -> String {
    format!(
        "no\n[2026-12-11T00:00:00Z WARN  mbongo_node] Applied block at height 9\r\u{1b}[2K\u{202E}{}",
        "x".repeat(100_000)
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_a_peer_answers_is_logged_as_a_bounded_summary() {
    captured();
    // The peer that answers: blocks for a range, a forged error for a height.
    let mut answering = P2PNode::with_mdns(&CHAIN, false).unwrap();
    answering.listen_on_host(Ipv4Addr::LOCALHOST, ANSWERING_P2P).unwrap();
    let peer = answering.peer_id;
    let answers = answering.sync_commander();
    let mut requests = answering.take_sync_rx().unwrap();
    tokio::spawn(answering.run());
    tokio::spawn(async move {
        while let Some(inbound) = requests.recv().await {
            let response = match inbound.request {
                SyncRequest::GetBlocks { .. } => SyncResponse::Blocks(blocks()),
                SyncRequest::GetHeight => SyncResponse::Error(forged()),
            };
            let _ = answers.send(inbound.respond(response));
        }
    });

    // The node under test asks it.
    let mut node = P2PNode::with_mdns(&CHAIN, false).unwrap();
    let mut events = node.take_sync_event_rx().unwrap();
    let commands = node.sync_commander();
    node.dial(&format!("/ip4/127.0.0.1/tcp/{ANSWERING_P2P}/p2p/{peer}")).unwrap();
    tokio::spawn(node.run());
    timeout(WAIT, async {
        while !matches!(events.recv().await, Some(SyncEvent::PeerConnected { peer_id }) if peer_id == peer) {}
    })
    .await
    .expect("the nodes never connected");
    let asks = [
        SyncCommand::GetBlocks {
            peer_id: peer,
            start_height: 1,
            end_height: 5,
        },
        SyncCommand::GetHeight { peer_id: peer },
    ];
    for command in asks {
        commands.send(command).unwrap();
        timeout(WAIT, async {
            while !matches!(
                events.recv().await,
                Some(SyncEvent::ResponseReceived { .. })
            ) {}
        })
        .await
        .expect("no answer");
    }

    let lines: Vec<String> = captured()
        .lock()
        .unwrap()
        .iter()
        .filter(|l| l.starts_with("DEBUG Sync response from "))
        .cloned()
        .collect();
    assert_eq!(lines.len(), 2, "{lines:#?}");
    assert!(
        lines[0].ends_with(": Blocks(4 from 1 to 4)"),
        "{}",
        lines[0]
    );
    let error = &lines[1];
    assert!(
        error.contains(": Error(\"no\\n[2026-12-11T00:00:00Z WARN"),
        "{error}"
    );
    assert!(error.ends_with(" (cut, 100077 bytes in all))"), "{error}");
    for line in &lines {
        assert!(line.len() < 1_000, "{} bytes", line.len());
        assert!(!line.contains(['\n', '\r', '\u{1b}', '\u{202E}']), "{line}");
        // No transaction: its signature would show as 238, 238, …
        assert!(!line.contains("238, 238"), "{line}");
    }
}
