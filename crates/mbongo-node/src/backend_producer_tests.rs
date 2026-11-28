//! Producer obligations (RFC 0006 §3, plan S1-10 and D-6).
//!
//! What these tests hold the node to:
//! - production from the timer and from RPC, blocks from peers and
//!   transaction admission share one writer: one block per height, every
//!   broadcast after its commit and in height order, and a mempool with no
//!   committed transaction left in it;
//! - an authority commits blocks from peers synced, and a failed commit
//!   leaves its tip where it was and its production stopped;
//! - an authority waits to catch up after a start, stops on a signed block
//!   above its tip until it is applied, and never on a reported height or a
//!   block failing (t) or (u);
//! - under `--dev` none of the wait or the stop applies.
//!
//! The race is driven with a store that holds the first block commit inside
//! its write until the test releases it: whatever runs meanwhile cannot have
//! seen that block's commit.

use super::durability_tests::{Announcer, Heights, Log, Pause, Recording};
use super::producer_gate::ProducerGate;
use super::tests::{build_valid_block, build_valid_block_by, dev_producer, signed_transfer};
use super::*;
use ed25519_dalek::SigningKey;
use mbongo_storage::InMemoryStorage;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A dev producer on a recording store, announcing into `log`. Returns the
/// backend, the switch that fails synced writes, what it committed and what
/// it broadcast.
fn authority(
    log: &Log,
    gate: Option<ProducerGate>,
) -> (NodeBackend<Recording>, Arc<AtomicBool>, Heights, Heights) {
    let (store, fail) = Recording::new(log);
    let commits = Arc::clone(&store.commits);
    let announcer = Announcer::new(log);
    let sent = Arc::clone(&announcer.sent);
    let mut backend = dev_producer(store);
    backend.set_broadcaster(Arc::new(announcer));
    if let Some(gate) = gate {
        backend.set_producer_gate(gate);
    }
    backend.ensure_genesis(&Genesis::dev()).unwrap();
    (backend, fail, commits, sent)
}

/// Another node holding the same authority key, `n` blocks ahead: the
/// source of valid signed blocks from a peer.
async fn twin(n: u64) -> NodeBackend<InMemoryStorage> {
    let twin = dev_producer(InMemoryStorage::new());
    twin.ensure_genesis(&Genesis::dev()).unwrap();
    for _ in 0..n {
        twin.produce_block().await.unwrap();
    }
    twin
}

fn block_at<S: Storage>(backend: &NodeBackend<S>, height: u64) -> Block {
    backend.storage.get_block_by_height(height).unwrap().unwrap()
}

fn entries(log: &Log) -> Vec<String> {
    log.lock().unwrap().clone()
}

fn dev_sender() -> SigningKey {
    SigningKey::from_bytes(&[0xAAu8; 32])
}

/// One hash per height, each height once, heights 1..=n in order.
fn assert_one_block_per_height(commits: &Heights, n: u64) {
    let commits = commits.lock().unwrap().clone();
    let heights: Vec<u64> = commits.iter().map(|(h, _)| *h).filter(|h| *h > 0).collect();
    assert_eq!(heights, (1..=n).collect::<Vec<_>>(), "commits: {commits:?}");
}

/// Every broadcast carries the hash committed at its height, each height is
/// broadcast at most once, in height order, and after its write.
fn assert_broadcasts_follow_commits(log: &Log, commits: &Heights, sent: &Heights) {
    let commits = commits.lock().unwrap().clone();
    let sent = sent.lock().unwrap().clone();
    let mut last = 0;
    for (height, hash) in &sent {
        assert!(
            *height > last,
            "broadcasts out of order or repeated: {sent:?}"
        );
        last = *height;
        assert!(
            commits.contains(&(*height, *hash)),
            "broadcast {height} is not the block committed there: {sent:?} vs {commits:?}"
        );
    }
    let log = entries(log);
    for (height, _) in &sent {
        let write = log
            .iter()
            .position(|e| e.starts_with("write") && e.ends_with(&format!("[{height}]")));
        let broadcast = log.iter().position(|e| *e == format!("broadcast {height}"));
        assert!(write < broadcast && write.is_some(), "{log:?}");
    }
}

/// How many committed blocks hold `hash`.
fn times_committed<S: Storage>(backend: &NodeBackend<S>, hash: &Hash) -> usize {
    let tip = backend.storage.get_latest_height().unwrap();
    (1..=tip)
        .map(|h| {
            block_at(backend, h)
                .body
                .transactions
                .iter()
                .filter(|tx| compute_tx_hash(tx) == *hash)
                .count()
        })
        .sum()
}

// ── One writer ──────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn timer_rpc_a_peer_and_a_submission_racing_at_one_height_commit_one_block() {
    let log: Log = Arc::default();
    let (backend, _, commits, sent) = authority(&log, None);
    let sender = dev_sender();
    let first = signed_transfer(&sender, Address([7u8; 32]), 5, 0);
    let second = signed_transfer(&sender, Address([7u8; 32]), 5, 1);
    backend.submit_transaction(first.clone()).await.unwrap();
    // A valid block for height 1 from a peer holding the same key: it holds
    // no transaction, so it differs from the one this node builds.
    let peer_block = block_at(&twin(1).await, 1);

    // The timer's production stops inside its commit, holding the writer.
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let store_pause = Arc::clone(&backend.storage.pause);
    *store_pause.lock().unwrap() = Some(Pause {
        entered: entered_tx,
        release: release_rx,
    });
    let timer = tokio::spawn({
        let b = backend.clone();
        async move { b.produce_block().await }
    });
    tokio::task::spawn_blocking(move || entered_rx.recv()).await.unwrap().unwrap();

    // RPC production, the peer's block and a submission, all at once.
    let rpc = tokio::spawn({
        let b = backend.clone();
        async move { b.produce_block().await }
    });
    let peer = tokio::spawn({
        let b = backend.clone();
        async move { b.receive_block(&peer_block).await }
    });
    let submit = tokio::spawn({
        let b = backend.clone();
        let tx = second.clone();
        async move { b.submit_transaction(tx).await }
    });

    // Without one writer each of them would commit now, at height 1, from
    // the tip the timer's block has not yet moved. Give them every chance.
    for _ in 0..50 {
        if !commits.lock().unwrap().iter().all(|(h, _)| *h == 0) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        commits.lock().unwrap().iter().filter(|(h, _)| *h > 0).count(),
        0,
        "a block was committed while another commit held the writer: {:?}",
        entries(&log)
    );
    release_tx.send(()).unwrap();

    let timer_hash = timer.await.unwrap().unwrap();
    let rpc_hash = rpc.await.unwrap().unwrap();
    let received = peer.await.unwrap();
    submit.await.unwrap().unwrap();

    // Height 1 is the timer's block; the peer's, arriving after it, is held
    // as a block at or below the tip; RPC production built height 2.
    assert!(matches!(received, Received::Held), "{received:?}");
    assert_one_block_per_height(&commits, 2);
    let committed = commits.lock().unwrap().clone();
    assert_eq!(committed[1].1.to_string(), timer_hash);
    assert_eq!(committed[2].1.to_string(), rpc_hash);
    assert_eq!(sent.lock().unwrap().len(), 2);
    assert_broadcasts_follow_commits(&log, &commits, &sent);

    // The pool: the first transaction committed once and gone; the second
    // committed once or still pending, never both.
    let first_hash = compute_tx_hash(&first);
    assert_eq!(times_committed(&backend, &first_hash), 1);
    assert!(!backend.is_pending(&first_hash).await);
    let second_hash = compute_tx_hash(&second);
    let second_committed = times_committed(&backend, &second_hash);
    assert!(second_committed <= 1);
    assert_ne!(
        second_committed == 1,
        backend.is_pending(&second_hash).await,
        "the second transaction is committed and pending, or lost"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_concurrent_productions_give_one_block_per_height() {
    let log: Log = Arc::default();
    let (backend, _, commits, sent) = authority(&log, None);
    let barrier = Arc::new(tokio::sync::Barrier::new(8));
    let tasks: Vec<_> = (0..8)
        .map(|_| {
            let b = backend.clone();
            let barrier = Arc::clone(&barrier);
            tokio::spawn(async move {
                barrier.wait().await;
                for _ in 0..4 {
                    b.produce_block().await.unwrap();
                }
            })
        })
        .collect();
    for task in tasks {
        task.await.unwrap();
    }
    assert_one_block_per_height(&commits, 32);
    assert_eq!(sent.lock().unwrap().len(), 32);
    assert_broadcasts_follow_commits(&log, &commits, &sent);
}

// ── Durability ──────────────────────────────────────────────────────────

#[tokio::test]
async fn an_authority_commits_a_block_from_a_peer_synced() {
    let log: Log = Arc::default();
    let (backend, _, _, sent) = authority(&log, None);
    let block = block_at(&twin(1).await, 1);
    assert!(matches!(
        backend.receive_block(&block).await,
        Received::Applied(_)
    ));
    assert_eq!(entries(&log), ["write Synced [0]", "write Synced [1]"]);
    // A block received is not announced again by this node.
    assert!(sent.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_failed_synced_commit_of_a_peer_block_leaves_the_tip_and_stops_the_authority() {
    let log: Log = Arc::default();
    let start = tokio::time::Instant::now();
    let (backend, fail, _, sent) = authority(&log, Some(ProducerGate::waiting(Some(start))));
    let block = block_at(&twin(1).await, 1);
    fail.store(true, Ordering::SeqCst);
    assert!(matches!(
        backend.receive_block(&block).await,
        Received::Refused(_)
    ));
    assert_eq!(backend.storage.get_latest_height().unwrap(), 0);
    assert_eq!(entries(&log), ["write Synced [0]", "failed Synced [1]"]);

    // Past the catch-up period, and with writes working again, it still
    // produces nothing: it stays stopped until an operator restarts it.
    tokio::time::advance(Duration::from_secs(60)).await;
    fail.store(false, Ordering::SeqCst);
    let err = backend.produce_block().await.unwrap_err().to_string();
    assert!(err.contains("ALERT") && err.contains("height 1"), "{err}");
    assert_eq!(entries(&log), ["write Synced [0]", "failed Synced [1]"]);
    assert!(sent.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_crash_before_the_commit_leaves_no_second_block_at_its_height() {
    let log: Log = Arc::default();
    let (store, fail) = Recording::new(&log);
    let restarted = store.sharing();
    let first = {
        let mut b = dev_producer(store);
        b.set_broadcaster(Arc::new(Announcer::new(&log)));
        b
    };
    first.ensure_genesis(&Genesis::dev()).unwrap();
    // The commit fails: what a crash at that point leaves. Nothing was
    // announced, so nobody saw the block.
    fail.store(true, Ordering::SeqCst);
    assert!(first.produce_block().await.is_err());
    drop(first);
    fail.store(false, Ordering::SeqCst);

    // Restarted on the same data, as an authority: it waits to catch up,
    // then produces height 1 once.
    let commits = Arc::clone(&restarted.commits);
    let announcer = Announcer::new(&log);
    let sent = Arc::clone(&announcer.sent);
    let mut second = dev_producer(restarted);
    second.set_broadcaster(Arc::new(announcer));
    second.set_producer_gate(ProducerGate::waiting(None));
    second.ensure_genesis(&Genesis::dev()).unwrap();
    assert!(second.produce_block().await.is_err());
    second.peer_answered(0);
    tokio::time::advance(Duration::from_secs(30)).await;
    second.produce_block().await.unwrap();
    assert_eq!(
        entries(&log),
        [
            "write Synced [0]",
            "failed Synced [1]",
            "write Synced [1]",
            "broadcast 1"
        ]
    );
    assert_one_block_per_height(&commits, 1);
    assert_broadcasts_follow_commits(&log, &commits, &sent);
}

// ── Catch-up after a start ──────────────────────────────────────────────

#[tokio::test(start_paused = true)]
async fn with_no_peer_answering_an_authority_never_produces() {
    let log: Log = Arc::default();
    let (backend, _, _, _) = authority(&log, Some(ProducerGate::waiting(None)));
    for _ in 0..24 {
        let err = backend.produce_block().await.unwrap_err().to_string();
        assert!(err.contains("no peer has answered"), "{err}");
        tokio::time::advance(Duration::from_secs(3_600)).await;
    }
    assert_eq!(entries(&log), ["write Synced [0]"]);
}

#[tokio::test(start_paused = true)]
async fn an_authority_produces_once_30_seconds_pass_without_progress() {
    let log: Log = Arc::default();
    let (backend, _, _, _) = authority(&log, Some(ProducerGate::waiting(None)));
    // A first answer arriving late still starts the period.
    tokio::time::advance(Duration::from_secs(600)).await;
    backend.peer_answered(0);
    tokio::time::advance(Duration::from_secs(29)).await;
    let err = backend.produce_block().await.unwrap_err().to_string();
    assert!(err.contains("waiting to catch up"), "{err}");
    tokio::time::advance(Duration::from_secs(1)).await;
    backend.produce_block().await.unwrap();
    assert_eq!(
        entries(&log),
        ["write Synced [0]", "write Synced [1]", "broadcast 1"]
    );
}

#[tokio::test(start_paused = true)]
async fn an_authority_behind_a_peer_catches_up_before_producing_above_it() {
    let log: Log = Arc::default();
    let (backend, _, commits, sent) = authority(&log, Some(ProducerGate::waiting(None)));
    let ahead = twin(3).await;
    backend.peer_answered(3);
    for height in 1..=3 {
        tokio::time::advance(Duration::from_secs(20)).await;
        assert!(
            backend.produce_block().await.is_err(),
            "produced while catching up"
        );
        // A false low height from another peer ends nothing.
        backend.peer_answered(0);
        let block = block_at(&ahead, height);
        assert!(matches!(
            backend.receive_block(&block).await,
            Received::Applied(_)
        ));
    }
    // Each applied block restarted the period.
    tokio::time::advance(Duration::from_secs(29)).await;
    assert!(backend.produce_block().await.is_err());
    tokio::time::advance(Duration::from_secs(1)).await;
    backend.produce_block().await.unwrap();

    // Heights 1 to 3 are the peer's blocks, 4 is this node's, and only 4 was
    // announced.
    assert_one_block_per_height(&commits, 4);
    let committed = commits.lock().unwrap().clone();
    for height in 1..=3u64 {
        let index = usize::try_from(height).unwrap();
        assert_eq!(
            committed[index].1,
            compute_block_hash(&block_at(&ahead, height))
        );
    }
    let sent = sent.lock().unwrap().clone();
    assert_eq!(sent.iter().map(|(h, _)| *h).collect::<Vec<_>>(), [4]);
}

#[tokio::test(start_paused = true)]
async fn starting_alone_counts_the_period_from_the_start() {
    let log: Log = Arc::default();
    let start = tokio::time::Instant::now();
    let (backend, _, _, _) = authority(&log, Some(ProducerGate::waiting(Some(start))));
    tokio::time::advance(Duration::from_secs(29)).await;
    assert!(backend.produce_block().await.is_err());
    tokio::time::advance(Duration::from_secs(1)).await;
    backend.produce_block().await.unwrap();
}

// ── Stopping ────────────────────────────────────────────────────────────

/// An authority outside `--dev`, past its catch-up, at height 0.
async fn caught_up(log: &Log) -> (NodeBackend<Recording>, Heights, Heights) {
    let start = tokio::time::Instant::now();
    let (backend, _, commits, sent) = authority(log, Some(ProducerGate::waiting(Some(start))));
    tokio::time::advance(Duration::from_secs(30)).await;
    (backend, commits, sent)
}

#[tokio::test(start_paused = true)]
async fn reported_heights_and_blocks_failing_t_or_u_never_stop_production() {
    let log: Log = Arc::default();
    let (backend, commits, _) = caught_up(&log).await;
    backend.produce_block().await.unwrap();
    // A reported height, however high.
    backend.peer_answered(1_000_000);
    backend.produce_block().await.unwrap();
    // A block above the tip whose signature no longer covers its header (u).
    let mut forged = build_valid_block(&backend, vec![]);
    forged.header.height += 5;
    assert!(matches!(
        backend.receive_block(&forged).await,
        Received::Ahead
    ));
    // The next block, signed by a key that is not the authority (t).
    let stranger = build_valid_block_by(&backend, vec![], &[9u8; 32]);
    assert!(matches!(
        backend.receive_block(&stranger).await,
        Received::Refused(_)
    ));
    backend.produce_block().await.unwrap();
    assert_one_block_per_height(&commits, 3);
}

#[tokio::test(start_paused = true)]
async fn a_signed_block_above_the_tip_stops_production_until_it_is_applied() {
    let log: Log = Arc::default();
    let (backend, commits, _) = caught_up(&log).await;
    let ahead = twin(3).await;
    assert!(matches!(
        backend.receive_block(&block_at(&ahead, 3)).await,
        Received::Ahead
    ));
    for height in 1..=2 {
        let err = backend.produce_block().await.unwrap_err().to_string();
        assert!(err.contains("stopped") && err.contains("height 3"), "{err}");
        let block = block_at(&ahead, height);
        assert!(matches!(
            backend.receive_block(&block).await,
            Received::Applied(_)
        ));
    }
    assert!(
        backend.produce_block().await.is_err(),
        "the tip is still below 3"
    );
    assert!(matches!(
        backend.receive_block(&block_at(&ahead, 3)).await,
        Received::Applied(_)
    ));
    backend.produce_block().await.unwrap();
    assert_one_block_per_height(&commits, 4);
}

#[tokio::test(start_paused = true)]
async fn a_signed_block_that_cannot_be_applied_leaves_the_authority_stopped_with_an_alert() {
    let log: Log = Arc::default();
    let (backend, commits, _) = caught_up(&log).await;
    // This node's height 1 holds a transfer; the peer's another branch.
    let tx = signed_transfer(&dev_sender(), Address([7u8; 32]), 5, 0);
    backend.submit_transaction(tx).await.unwrap();
    backend.produce_block().await.unwrap();
    let other_branch = twin(2).await;
    let block = block_at(&other_branch, 2);
    assert!(matches!(
        backend.receive_block(&block).await,
        Received::Refused(_)
    ));
    let err = backend.produce_block().await.unwrap_err().to_string();
    assert!(err.contains("ALERT") && err.contains("height 2"), "{err}");
    tokio::time::advance(Duration::from_secs(3_600)).await;
    assert!(
        backend.produce_block().await.is_err(),
        "stopping is until a restart"
    );
    assert_one_block_per_height(&commits, 1);
}

// ── --dev ───────────────────────────────────────────────────────────────

#[tokio::test]
async fn under_dev_neither_the_wait_nor_the_stop_applies() {
    let log: Log = Arc::default();
    // The open gate, as --dev sets it: no peer, no wait.
    let (backend, _, commits, _) = authority(&log, None);
    backend.produce_block().await.unwrap();
    // A signed block above the tip from another dev node stops nothing:
    // dev networks share the key.
    let other = twin(3).await;
    assert!(matches!(
        backend.receive_block(&block_at(&other, 3)).await,
        Received::Ahead
    ));
    backend.produce_block().await.unwrap();
    assert_one_block_per_height(&commits, 2);
}
