//! The status of a node and of a transaction (design §8: T1 to T3, T3c, T3d,
//! T4). What is claimed, and above all what is not.

use mbongo_api::rest::{ApiBackend, NodeStatus};
use mbongo_core::{Address, Genesis};
use mbongo_storage::InMemoryStorage;

use super::super::forwarder::Forwarder;
use super::super::producer_gate::{ProducerGate, CATCH_UP_PERIOD};
use super::super::tests::{dev_producer, fund, signed_transfer};
use super::super::{compute_tx_hash, RpcBackend};
use super::*;
use crate::mempool::MempoolConfig;

const TTL: Duration = Duration::from_secs(3600);

fn key(seed: u8) -> ed25519_dalek::SigningKey {
    ed25519_dalek::SigningKey::from_bytes(&[seed; 32])
}

fn follower() -> NodeBackend<InMemoryStorage> {
    let node = NodeBackend::new(InMemoryStorage::new(), false);
    node.ensure_genesis(&Genesis::dev()).unwrap();
    node
}

async fn status_of<S: Storage + Send + Sync + 'static>(
    node: &NodeBackend<S>,
    hash: &Hash,
) -> (String, Option<String>) {
    let status = node.transaction_status(hash.to_string()).await.unwrap();
    assert_eq!(status.hash, hash.to_string());
    (status.status, status.reason)
}

fn is(status: &str, reason: Option<&str>) -> (String, Option<String>) {
    (status.to_string(), reason.map(str::to_string))
}

// ── transactions ─────────────────────────────────────────────────────

#[tokio::test]
async fn admission_is_pending_and_only_a_block_is_included() {
    let node = dev_producer(InMemoryStorage::new());
    node.ensure_genesis(&Genesis::dev()).unwrap();
    let sk = key(0x41);
    fund(&node, &sk, 100);
    let tx = signed_transfer(&sk, Address([9; 32]), 5, 0);
    let hash = compute_tx_hash(&tx);
    assert_eq!(status_of(&node, &hash).await, is("unknown", None));

    node.submit_transaction(tx).await.unwrap();
    assert_eq!(status_of(&node, &hash).await, is("pending", None));
    // The older endpoint is unchanged: it knows committed ones only.
    assert!(matches!(
        node.get_transaction(hash.to_string()).await,
        Err(ApiError::NotFound)
    ));

    node.produce_block().await.unwrap();
    assert_eq!(status_of(&node, &hash).await, is("included", None));
    let status = node.node_status().await.unwrap();
    assert_eq!((status.height, status.mempool.pending), (1, 0));
    assert_eq!(
        status.head_hash,
        node.get_latest_block_hash().await.unwrap()
    );
    // Leaving the pool for a block is not an eviction.
    assert!(status.evictions.is_empty(), "{:?}", status.evictions);
}

#[tokio::test]
async fn an_expired_transaction_is_evicted_with_its_reason_and_counted() {
    let config = MempoolConfig::new(16, 1).unwrap();
    let mut node = NodeBackend::with_mempool_config(InMemoryStorage::new(), true, config);
    node.set_producer_key(&mbongo_core::genesis::dev_authority_seed());
    node.ensure_genesis(&Genesis::dev()).unwrap();
    let sk = key(0x42);
    fund(&node, &sk, 100);
    let mut hashes = Vec::new();
    for nonce in 0..2 {
        let tx = signed_transfer(&sk, Address([9; 32]), 5, nonce);
        hashes.push(compute_tx_hash(&tx));
        node.submit_transaction(tx).await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    node.sweep_mempool().await;
    for hash in &hashes {
        let (status, reason) = status_of(&node, hash).await;
        assert_eq!(status, "evicted");
        let reason = reason.unwrap();
        assert!(
            ["expired", "dependent"].contains(&reason.as_str()),
            "{reason}"
        );
    }
    let status = node.node_status().await.unwrap();
    assert_eq!(status.evictions.values().sum::<u64>(), 2);
    assert_eq!(status.mempool.pending, 0);
}

#[tokio::test]
async fn a_follower_tells_a_failed_forward_from_an_unknown_transaction() {
    let mut node = follower();
    let tx = signed_transfer(&key(0x43), Address([9; 32]), 5, 0);
    let hash = compute_tx_hash(&tx);
    // With no route nothing was attempted, and nothing is remembered.
    node.submit_transaction(tx.clone()).await.unwrap_err();
    assert_eq!(status_of(&node, &hash).await, is("unknown", None));
    assert!(!node.node_status().await.unwrap().accepts_transactions);

    let free = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/rpc", free.local_addr().unwrap());
    drop(free);
    let chain = Genesis::dev().chain_id;
    node.set_forwarder(Forwarder::loopback(&url, Duration::from_secs(2), chain).unwrap());
    node.submit_transaction(tx).await.unwrap_err();
    assert_eq!(
        status_of(&node, &hash).await,
        is("forward_failed", Some("not_delivered"))
    );
    let status = node.node_status().await.unwrap();
    assert_eq!(status.forwards.get("not_delivered"), Some(&1));
    assert_eq!(status.forwards.len(), 1);
    assert_eq!(status.last_forwarded_at, None);
    assert!(status.accepts_transactions);
}

/// A client that goes away while its transaction is on its way leaves an
/// unknown outcome, and not silence.
#[tokio::test]
async fn an_abandoned_forward_stays_an_unknown_outcome() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/rpc", listener.local_addr().unwrap());
    let mut node = follower();
    let chain = Genesis::dev().chain_id;
    node.set_forwarder(Forwarder::loopback(&url, Duration::from_secs(30), chain).unwrap());
    let tx = signed_transfer(&key(0x44), Address([9; 32]), 5, 0);
    let hash = compute_tx_hash(&tx);
    let submission = node.submit_transaction(tx);
    let gone = tokio::time::timeout(Duration::from_millis(300), submission).await;
    assert!(gone.is_err(), "the target answers nothing");
    assert_eq!(status_of(&node, &hash).await, is("outcome_unknown", None));
}

/// From admission on, a transaction is pending or included and never anything
/// else, whenever it is asked for: also while its block is being committed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_admitted_transaction_is_never_lost_from_sight_while_it_is_included() {
    let node = dev_producer(InMemoryStorage::new());
    node.ensure_genesis(&Genesis::dev()).unwrap();
    let sk = key(0x45);
    fund(&node, &sk, 10_000);
    let (latest, seen) = tokio::sync::watch::channel(None::<Hash>);
    let watchers: Vec<_> = (0..3)
        .map(|_| {
            let (node, seen) = (node.clone(), seen.clone());
            tokio::spawn(async move {
                let (mut answers, mut included) = (0u32, None);
                while seen.has_changed().is_ok() {
                    let Some(hash) = *seen.borrow() else {
                        tokio::task::yield_now().await;
                        continue;
                    };
                    let status = node.transaction_status(hash.to_string()).await.unwrap().status;
                    let known = ["pending", "included"].contains(&status.as_str());
                    assert!(known, "{hash} became {status}");
                    assert!(
                        included != Some(hash) || status == "included",
                        "{hash} went back to {status}"
                    );
                    if status == "included" {
                        included = Some(hash);
                    }
                    answers += 1;
                }
                answers
            })
        })
        .collect();
    for nonce in 0..200 {
        let tx = signed_transfer(&sk, Address([9; 32]), 5, nonce);
        let hash = compute_tx_hash(&tx);
        node.submit_transaction(tx).await.unwrap();
        latest.send(Some(hash)).unwrap();
        node.produce_block().await.unwrap();
    }
    drop(latest);
    let mut answers = 0;
    for watcher in watchers {
        answers += watcher.await.unwrap();
    }
    assert!(answers > 200, "only {answers} answers");
}

#[tokio::test]
async fn a_hash_that_is_not_one_is_invalid() {
    for bad in ["", "0x", "0x00", "zz", "missing"] {
        let answer = follower().transaction_status(bad.to_string()).await;
        assert!(matches!(answer, Err(ApiError::Invalid(_))), "{bad}");
    }
}

// ── the memory ───────────────────────────────────────────────────────

fn hash(n: u64) -> Hash {
    let mut bytes = [0; 32];
    bytes[..8].copy_from_slice(&n.to_le_bytes());
    Hash(bytes)
}

fn failed(failure: SubmitFailure) -> Result<(), BackendError> {
    Err(BackendError::submission(failure, "why"))
}

/// One attempt, from its start to its end.
fn attempt(activity: &Activity, n: u64, failure: Option<SubmitFailure>, at: u64, now: Instant) {
    let running = activity.forwarding(hash(n), now);
    running.ended(&failure.map_or(Ok(()), failed), at, now);
}

/// Whatever comes after it, an attempt whose outcome is unknown leaves the
/// transaction in doubt: a later failure is about the later attempt only.
#[test]
fn a_doubt_is_never_erased_by_a_later_failure() {
    use SubmitFailure as F;
    let t = Instant::now();
    let definite = [F::NotDelivered, F::Rejected, F::ProducerError, F::Misrouted];
    for unknown in [F::OutcomeUnknown, F::BadResponse] {
        for after in definite {
            let activity = Activity::new(TTL);
            attempt(&activity, 1, Some(unknown), 1_000, t);
            attempt(&activity, 1, Some(after), 1_001, t);
            let known = activity.known(&hash(1), t);
            assert_eq!(known, Some(Known::OutcomeUnknown), "{unknown:?}, {after:?}");
            // The other order, and then the producer settles it.
            attempt(&activity, 2, Some(after), 1_000, t);
            assert_eq!(
                activity.known(&hash(2), t),
                Some(Known::ForwardFailed(after))
            );
            attempt(&activity, 2, Some(unknown), 1_001, t);
            assert_eq!(activity.known(&hash(2), t), Some(Known::OutcomeUnknown));
            attempt(&activity, 2, None, 1_002, t);
            assert_eq!(activity.known(&hash(2), t), Some(Known::Forwarded(1_002)));
        }
    }
}

/// The same transaction sent twice at once: while one attempt runs, the end of
/// the other settles nothing. An attempt that nobody waits for stays a doubt.
#[test]
fn a_running_attempt_is_a_doubt_and_so_is_an_abandoned_one() {
    let (activity, t) = (Activity::new(TTL), Instant::now());
    let first = activity.forwarding(hash(1), t);
    let second = activity.forwarding(hash(1), t);
    second.ended(&failed(SubmitFailure::NotDelivered), 1_000, t);
    assert_eq!(activity.known(&hash(1), t), Some(Known::OutcomeUnknown));
    first.ended(&failed(SubmitFailure::NotDelivered), 1_001, t);
    let neither = Known::ForwardFailed(SubmitFailure::NotDelivered);
    assert_eq!(activity.known(&hash(1), t), Some(neither));

    drop(activity.forwarding(hash(1), t));
    attempt(&activity, 1, Some(SubmitFailure::NotDelivered), 1_002, t);
    assert_eq!(activity.known(&hash(1), t), Some(Known::OutcomeUnknown));
}

#[test]
fn an_accepted_forward_is_not_undone_by_a_later_failure_and_expires() {
    let (activity, t) = (Activity::new(TTL), Instant::now());
    attempt(&activity, 1, None, 1_000, t);
    let later = t + Duration::from_secs(60);
    attempt(
        &activity,
        1,
        Some(SubmitFailure::OutcomeUnknown),
        2_000,
        later,
    );
    let accepted = Some(Known::Forwarded(1_000));
    assert_eq!(activity.known(&hash(1), t), accepted);
    // The later failure did not extend it either.
    let end = t + TTL + GRACE;
    assert_eq!(activity.known(&hash(1), end), accepted);
    assert_eq!(activity.known(&hash(1), end + Duration::from_secs(1)), None);

    // The producer refuses a task that is in a block already: it has it.
    attempt(&activity, 2, Some(SubmitFailure::OutcomeUnknown), 1_000, t);
    attempt(&activity, 2, Some(SubmitFailure::AlreadyIncluded), 3_000, t);
    assert_eq!(activity.known(&hash(2), t), Some(Known::Forwarded(3_000)));
}

/// What has expired does not hide what came after it.
#[test]
fn a_new_doubt_is_told_after_an_old_acceptance_has_expired() {
    let (activity, t) = (Activity::new(TTL), Instant::now());
    attempt(&activity, 1, None, 1_000, t);
    let later = t + TTL + GRACE + Duration::from_secs(1);
    let running = activity.forwarding(hash(1), later);
    assert_eq!(activity.known(&hash(1), later), Some(Known::OutcomeUnknown));
    running.ended(&failed(SubmitFailure::OutcomeUnknown), 9_000, later);
    assert_eq!(activity.known(&hash(1), later), Some(Known::OutcomeUnknown));
}

#[test]
fn the_memory_is_bounded_and_loses_the_oldest_first() {
    let activity = Activity::new(TTL);
    let t = Instant::now();
    let max = MAX_REMEMBERED as u64;
    for n in 0..max + 10 {
        // Twice each: a repeated hash takes no second place.
        attempt(&activity, n, Some(SubmitFailure::Rejected), n, t);
        attempt(&activity, n, None, n, t);
    }
    let record = activity.record();
    assert_eq!(record.fates.len(), MAX_REMEMBERED);
    assert_eq!(record.order.len(), MAX_REMEMBERED);
    drop(record);
    assert_eq!(activity.known(&hash(9), t), None);
    assert_eq!(activity.known(&hash(10), t), Some(Known::Forwarded(10)));
    assert!(activity.known(&hash(max + 9), t).is_some());
}

// ── the node ─────────────────────────────────────────────────────────

fn readiness(status: &NodeStatus) -> (bool, Vec<&str>) {
    let reasons = status.not_ready.iter().map(String::as_str).collect();
    (status.ready, reasons)
}

#[tokio::test]
async fn a_follower_is_ready_with_a_peer_and_never_claims_the_tip() {
    let node = follower();
    let status = node.node_status().await.unwrap();
    assert_eq!(status.role, "follower");
    assert_eq!(readiness(&status), (false, vec!["no_peers"]));
    assert_eq!((status.peers, status.unverified_peer_height), (0, None));

    // A peer can report any height: it is passed on as that, and changes
    // nothing else.
    node.report_peers(2, Some(u64::MAX));
    let status = node.node_status().await.unwrap();
    assert_eq!(readiness(&status), (true, vec![]));
    assert_eq!(status.peers, 2);
    assert_eq!(status.unverified_peer_height, Some(u64::MAX));
    assert_eq!(status.height, 0);

    // The last peer leaves.
    node.report_peers(0, None);
    let status = node.node_status().await.unwrap();
    assert_eq!(readiness(&status), (false, vec!["no_peers"]));
    assert_eq!(status.unverified_peer_height, None);
}

/// However often it is asked, the head block is read once for each height.
#[tokio::test]
async fn the_head_block_is_not_read_again_for_the_same_height() {
    let node = dev_producer(InMemoryStorage::new());
    node.ensure_genesis(&Genesis::dev()).unwrap();
    node.produce_block().await.unwrap();
    let first = node.node_status().await.unwrap();
    assert_eq!(first.head_hash, node.get_latest_block_hash().await.unwrap());

    // Another block under the same height, which a real node never has. A second
    // read of storage would find it.
    let mut other = node.storage.get_block_by_height(1).unwrap().unwrap();
    other.header.timestamp += 1;
    let hash = super::super::compute_block_hash(&other);
    node.storage.put_block(&hash, &other).unwrap();
    node.storage.put_block_height_index(1, hash).unwrap();
    assert_ne!(first.head_hash, node.get_latest_block_hash().await.unwrap());
    assert_eq!(first.head_hash, node.node_status().await.unwrap().head_hash);
}

/// And the next height is read.
#[tokio::test]
async fn the_tip_follows_the_chain() {
    let node = dev_producer(InMemoryStorage::new());
    node.ensure_genesis(&Genesis::dev()).unwrap();
    for height in 0..3 {
        let status = node.node_status().await.unwrap();
        assert_eq!(status.height, height);
        assert_eq!(
            status.head_hash,
            node.get_latest_block_hash().await.unwrap()
        );
        node.produce_block().await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn a_producer_is_ready_when_it_may_produce() {
    let mut node = dev_producer(InMemoryStorage::new());
    node.ensure_genesis(&Genesis::dev()).unwrap();
    assert_eq!(
        readiness(&node.node_status().await.unwrap()),
        (true, vec![])
    );

    node.set_producer_gate(ProducerGate::waiting(None));
    let status = node.node_status().await.unwrap();
    assert_eq!(status.role, "producer");
    assert_eq!(readiness(&status), (false, vec!["catching_up"]));
    // The wait can end alone, as production finds it.
    node.peer_answered(0);
    tokio::time::advance(CATCH_UP_PERIOD).await;
    assert_eq!(
        readiness(&node.node_status().await.unwrap()),
        (true, vec![])
    );
}
