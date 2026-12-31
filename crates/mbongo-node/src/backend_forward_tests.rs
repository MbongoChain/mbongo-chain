//! Submissions on a node that is not the producer (S3 PR 3; RFC 0006 §7).
//!
//! What these tests hold such a node to:
//! - it keeps nothing, whatever the outcome;
//! - it refuses what is wrong on its face, without a request;
//! - it leaves to the producer what depends on state, which it may not have;
//! - it answers for a transaction it already holds in a block, as a producer
//!   does, and without a request;
//! - it never forwards a forwarded transaction.

use std::time::Duration;

use super::forwarder::Forwarder;
use super::tests::{
    dev_producer, fund, signed_anchor_tx, signed_receipt_for, signed_task_tx, signed_transfer,
    task_for,
};
use super::*;
use ed25519_dalek::{Signer, SigningKey};
use mbongo_storage::InMemoryStorage;
use tokio::net::TcpListener;

fn key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

fn address(key: &SigningKey) -> Address {
    Address(key.verifying_key().to_bytes())
}

fn follower<S: Storage>(storage: S) -> NodeBackend<S> {
    let node = NodeBackend::new(storage, false);
    node.ensure_genesis(&Genesis::dev()).unwrap();
    node
}

/// A route to a listener that answers nothing, to count who connects.
async fn watched_route() -> (Forwarder, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/rpc", listener.local_addr().unwrap());
    let route = Forwarder::loopback(&url, Duration::from_secs(5), Genesis::dev().chain_id).unwrap();
    (route, listener)
}

async fn no_request(listener: &TcpListener) {
    let connection = tokio::time::timeout(Duration::from_millis(100), listener.accept()).await;
    assert!(connection.is_err(), "a request was sent");
}

fn class(result: Result<String, BackendError>) -> (SubmitFailure, String) {
    let err = result.unwrap_err();
    (err.submit_failure(), err.to_string())
}

#[tokio::test]
async fn with_no_route_a_valid_transaction_is_refused_and_not_kept() {
    // F2, and RFC 0006 §7: no hash without admission, and nothing retained.
    // The account and the nonce are unknown here, which is not this node's to
    // judge: the refusal is for the missing route.
    let node = follower(InMemoryStorage::new());
    let tx = signed_transfer(&key(0x31), Address([9; 32]), 5, 99);
    let (kind, message) = class(node.submit_transaction(tx.clone()).await);
    assert_eq!(kind, SubmitFailure::NoRoute, "{message}");
    let hash = compute_tx_hash(&tx);
    assert!(!node.is_pending(&hash).await);
    assert!(node.storage.get_transaction(&hash).unwrap().is_none());
}

/// Transactions that any node can see are faulty, and the words of the refusal.
fn faulty_on_their_face() -> [(&'static str, Transaction, &'static str); 12] {
    let (sk, other) = (key(0x32), key(0x33));
    let dev = Genesis::dev().chain_id;
    let signed = |mut tx: Transaction, sk: &SigningKey, chain: &ChainId| {
        tx.signature = sk.sign(&tx.signing_payload(chain)).to_bytes();
        tx
    };
    let transfer = signed_transfer(&sk, Address([9; 32]), 5, 0);
    let receipt = |metadata, version| signed_receipt_for(&sk, [7; 32], metadata, version);
    let task =
        |submitter: &SigningKey, spec| task_for(address(submitter), address(&other), [8; 32], spec);

    let mut forged = transfer.clone();
    forged.amount += 1;
    let mut mismatched = transfer.clone();
    mismatched.tx_type = TransactionType::ComputeTask;
    let mut paid_anchor = signed_anchor_tx(&sk, 0, receipt(vec![], 1));
    paid_anchor.amount = 1;
    let mut paid_task = signed_task_tx(&sk, 0, task(&sk, vec![]));
    paid_task.receiver = Address([1; 32]);
    let mut old_task = task(&sk, vec![]);
    old_task.version = 2;
    let mut unsigned_receipt = receipt(vec![], 1);
    unsigned_receipt.signature = [0; 64];

    [
        ("altered after signing", forged, "invalid signature"),
        (
            "signed for another network",
            signed(transfer, &sk, &ChainId([0x11; 32])),
            "invalid signature",
        ),
        (
            "payload of another type",
            signed(mismatched, &sk, &dev),
            "payload does not match transaction type",
        ),
        (
            "a receipt with an amount",
            signed(paid_anchor, &sk, &dev),
            "anchor receipt requires amount 0 and zero receiver",
        ),
        (
            "a task with a receiver",
            signed(paid_task, &sk, &dev),
            "compute task requires amount 0 and zero receiver",
        ),
        (
            "oversized receipt metadata",
            signed_anchor_tx(&sk, 0, receipt(vec![0; MAX_RECEIPT_METADATA_BYTES + 1], 1)),
            "receipt metadata too large",
        ),
        (
            "another receipt version",
            signed_anchor_tx(&sk, 0, receipt(vec![], 2)),
            "unsupported receipt version",
        ),
        (
            "another executor's receipt",
            signed_anchor_tx(&other, 0, receipt(vec![], 1)),
            "sender must equal receipt executor",
        ),
        (
            "a receipt with no valid signature",
            signed_anchor_tx(&sk, 0, unsigned_receipt),
            "invalid receipt signature",
        ),
        (
            "another task version",
            signed_task_tx(&sk, 0, old_task),
            "unsupported compute task version",
        ),
        (
            "an oversized task specification",
            signed_task_tx(&sk, 0, task(&sk, vec![0; MAX_EXECUTION_SPEC_BYTES + 1])),
            "compute task execution_spec too large",
        ),
        (
            "another submitter's task",
            signed_task_tx(&sk, 0, task(&other, vec![])),
            "sender must equal task submitter",
        ),
    ]
}

#[tokio::test]
async fn what_is_wrong_on_its_face_is_refused_without_a_request() {
    // F7, F14. Without a route too: the fault comes first.
    let (route, listener) = watched_route().await;
    let mut routed = follower(InMemoryStorage::new());
    routed.set_forwarder(route);
    let unrouted = follower(InMemoryStorage::new());
    for (name, tx, why) in faulty_on_their_face() {
        for node in [&routed, &unrouted] {
            let (kind, message) = class(node.submit_transaction(tx.clone()).await);
            assert_eq!(kind, SubmitFailure::Invalid, "{name}: {message}");
            assert_eq!(message, format!("internal backend error: {why}"), "{name}");
            assert!(!node.is_pending(&compute_tx_hash(&tx)).await, "{name}");
        }
    }
    no_request(&listener).await;
}

/// The producer's class is `rejected` for the faults that a follower calls
/// `invalid`, and for what only the producer can judge (rpc_v0.4 §4.1).
#[tokio::test]
async fn a_producer_answers_rejected_for_each_refusal() {
    let config = MempoolConfig::new(MAX_PENDING_PER_SENDER + 1, 3600).unwrap();
    let mut node = NodeBackend::with_mempool_config(InMemoryStorage::new(), true, config);
    node.set_producer_key(&mbongo_core::genesis::dev_authority_seed());
    node.ensure_genesis(&Genesis::dev()).unwrap();
    // The first two are the senders of the faulty transactions.
    let (sk, other, third) = (key(0x32), key(0x33), key(0x3B));
    for sender in [&sk, &other, &third] {
        fund(&node, sender, 1_000);
    }
    let to = Address([9; 32]);
    let refused = |tx: Transaction, why: String| {
        let node = node.clone();
        async move {
            let (kind, message) = class(node.submit_forwarded_transaction(tx).await);
            assert_eq!(kind, SubmitFailure::Rejected, "{message}");
            assert_eq!(message, format!("internal backend error: {why}"));
        }
    };

    for (_, tx, why) in faulty_on_their_face() {
        refused(tx, why.to_string()).await;
    }
    let anchor = signed_anchor_tx(&sk, 0, signed_receipt_for(&sk, [7; 32], vec![], 1));
    for (tx, why) in [
        (signed_transfer(&sk, to, 1_001, 0), "insufficient balance"),
        (signed_transfer(&sk, to, 1, 7), "invalid nonce: expected 0"),
        (anchor, "receipt task_id is not a registered task"),
    ] {
        refused(tx, why.to_string()).await;
    }
    assert_eq!(node.mempool.read().await.len(), 0);

    // 64 pending from one sender, then a full mempool.
    let most = MAX_PENDING_PER_SENDER as u64;
    for nonce in 0..most {
        node.submit_transaction(signed_transfer(&sk, to, 1, nonce)).await.unwrap();
    }
    let why = format!("too many pending transactions for sender (max {most})");
    refused(signed_transfer(&sk, to, 1, most), why).await;
    node.submit_transaction(signed_transfer(&other, to, 1, 0)).await.unwrap();
    let why = format!("mempool full (max {})", most + 1);
    refused(signed_transfer(&third, to, 1, 0), why).await;
}

#[tokio::test]
async fn a_transaction_already_in_a_block_is_answered_without_a_request() {
    // F8, with and without a route: the same answer as a producer's.
    let sk = key(0x34);
    let plain = signed_transfer(&sk, Address([9; 32]), 5, 0);
    let anchor = signed_anchor_tx(&sk, 0, signed_receipt_for(&sk, [7; 32], vec![], 1));
    let task = signed_task_tx(
        &sk,
        0,
        task_for(address(&sk), address(&key(0x35)), [8; 32], vec![]),
    );
    let (route, listener) = watched_route().await;
    let mut routed = follower(InMemoryStorage::new());
    routed.set_forwarder(route);
    let unrouted = follower(InMemoryStorage::new());
    let producer = dev_producer(InMemoryStorage::new());
    producer.ensure_genesis(&Genesis::dev()).unwrap();
    for node in [&routed, &unrouted, &producer] {
        for tx in [&plain, &anchor, &task] {
            node.storage.put_transaction(&compute_tx_hash(tx), tx).unwrap();
        }
        let hash = node.submit_transaction(plain.clone()).await.unwrap();
        assert_eq!(hash, compute_tx_hash(&plain).to_string());
        for (tx, why) in [
            (&anchor, "task_id already anchored"),
            (&task, "task_id already registered"),
        ] {
            let (kind, message) = class(node.submit_transaction(tx.clone()).await);
            assert_eq!(kind, SubmitFailure::AlreadyIncluded, "{message}");
            assert!(message.ends_with(why), "{message}");
        }
    }
    no_request(&listener).await;
}

#[tokio::test]
async fn a_forwarded_transaction_stops_at_a_node_that_is_not_the_producer() {
    // F9: one hop, even with a route.
    let (route, listener) = watched_route().await;
    let mut node = follower(InMemoryStorage::new());
    node.set_forwarder(route);
    let tx = signed_transfer(&key(0x36), Address([9; 32]), 5, 0);
    let (kind, _) = class(node.submit_forwarded_transaction(tx.clone()).await);
    assert_eq!(kind, SubmitFailure::Misrouted);
    assert!(!node.is_pending(&compute_tx_hash(&tx)).await);
    no_request(&listener).await;
}

#[tokio::test]
async fn a_producer_admits_a_forwarded_transaction_as_any_other() {
    // F15, and the producer's own class for a refusal (F5).
    let sk = key(0x37);
    let node = dev_producer(InMemoryStorage::new());
    node.ensure_genesis(&Genesis::dev()).unwrap();
    fund(&node, &sk, 100);
    let first = signed_transfer(&sk, Address([9; 32]), 5, 0);
    let hash = compute_tx_hash(&first);
    for _ in 0..2 {
        let got = node.submit_forwarded_transaction(first.clone()).await.unwrap();
        assert_eq!(got, hash.to_string());
    }
    assert!(node.is_pending(&hash).await);
    let gap = signed_transfer(&sk, Address([9; 32]), 5, 7);
    let direct = class(node.submit_transaction(gap.clone()).await);
    assert_eq!(direct.0, SubmitFailure::Rejected);
    assert_eq!(
        direct.1,
        "internal backend error: invalid nonce: expected 1"
    );
    assert_eq!(class(node.submit_forwarded_transaction(gap).await), direct);
}

/// F17. A store whose record for one transaction does not decode: the
/// producer failed, and did not refuse; a follower sends nothing.
#[tokio::test]
async fn a_storage_failure_is_not_a_refusal() {
    use mbongo_storage::RocksDbStorage;
    let dir = std::env::temp_dir().join(format!("mbongo-forward-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let tx = signed_transfer(&key(0x38), Address([9; 32]), 5, 0);
    follower(RocksDbStorage::open(&dir).unwrap());
    {
        let options = rocksdb::Options::default();
        let families = rocksdb::DB::list_cf(&options, &dir).unwrap();
        let db = rocksdb::DB::open_cf(&options, &dir, &families).unwrap();
        let transactions = db.cf_handle("transactions").unwrap();
        db.put_cf(&transactions, compute_tx_hash(&tx).0, [0xFF]).unwrap();
    }
    {
        let node = dev_producer(RocksDbStorage::open(&dir).unwrap());
        node.ensure_genesis(&Genesis::dev()).unwrap();
        let (kind, message) = class(node.submit_transaction(tx.clone()).await);
        assert_eq!(kind, SubmitFailure::ProducerError, "{message}");
    }
    {
        let (route, listener) = watched_route().await;
        let mut node = follower(RocksDbStorage::open(&dir).unwrap());
        node.set_forwarder(route);
        let (kind, message) = class(node.submit_transaction(tx).await);
        assert_eq!(kind, SubmitFailure::NotDelivered, "{message}");
        no_request(&listener).await;
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A transaction sent again while the block that holds it is being committed:
/// the answer is that it is included, and never a refusal.
#[tokio::test]
async fn a_resend_that_waits_for_its_own_block_is_told_that_it_is_included() {
    let node = dev_producer(InMemoryStorage::new());
    node.ensure_genesis(&Genesis::dev()).unwrap();
    let sk = key(0x3A);
    fund(&node, &sk, 100);
    let transfer = signed_transfer(&sk, Address([9; 32]), 5, 0);
    let task = signed_task_tx(
        &sk,
        1,
        task_for(address(&sk), address(&sk), [8; 32], vec![]),
    );
    for tx in [&transfer, &task] {
        node.submit_transaction(tx.clone()).await.unwrap();
    }
    // The writer is fair: the block first, then the two that wait behind it.
    let writer = node.lock_writer().await;
    let spawn = |tx: &Transaction| {
        let (node, tx) = (node.clone(), tx.clone());
        tokio::spawn(async move { node.submit_forwarded_transaction(tx).await })
    };
    let block = tokio::spawn({
        let node = node.clone();
        async move { node.produce_block().await }
    });
    tokio::task::yield_now().await;
    let again = [spawn(&transfer), spawn(&task)];
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert!(!block.is_finished() && !again[0].is_finished());
    drop(writer);
    block.await.unwrap().unwrap();
    assert_eq!(node.get_block_height().await.unwrap(), 1);
    let [transfer_again, task_again] = again;
    let hash = compute_tx_hash(&transfer).to_string();
    assert_eq!(transfer_again.await.unwrap().unwrap(), hash);
    let (kind, message) = class(task_again.await.unwrap());
    assert_eq!(kind, SubmitFailure::AlreadyIncluded, "{message}");
}
