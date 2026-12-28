//! The transaction location index (RFC 0007 §3, storage schema 5; EXP-4B1).
//!
//! What these tests hold the node to:
//! - every transaction a block applies gets one location, `(height,
//!   position in the body)`, written in that block's one batch;
//! - a skipped re-inclusion gets none, and the first location is kept;
//! - a refused block, or a batch that fails, leaves no location;
//! - production, a peer's block and a replay write the same entries.
//!
//! Every chain here starts from the dev genesis and funds its accounts with
//! real transfers from the dev account, so the same blocks apply on any node.

use super::tests::{
    build_valid_block, dev_producer, make_backend, signed_anchor_tx, signed_receipt_for,
    signed_task_tx, signed_transfer, task_for,
};
use super::*;
use ed25519_dalek::{Signer, SigningKey};
use mbongo_core::{Address, ComputeTask, Receipt, Transaction, TransactionType};
use mbongo_storage::InMemoryStorage;

// ── Keys, transactions and blocks ───────────────────────────────────────

/// The dev account: the only funded account of the dev genesis.
pub(super) fn dev_key() -> SigningKey {
    SigningKey::from_bytes(&[0xAA; 32])
}

pub(super) fn alice_key() -> SigningKey {
    SigningKey::from_bytes(&[0x71; 32])
}

/// Names itself executor of the workload's task, and anchors its receipt.
pub(super) fn executor_key() -> SigningKey {
    SigningKey::from_bytes(&[0x72; 32])
}

/// Receives, never signs.
pub(super) const CAROL: Address = Address([0x73; 32]);

pub(super) fn addr(sk: &SigningKey) -> Address {
    Address(sk.verifying_key().to_bytes())
}

/// A signed `Stake`, which takes the transfer path (RFC 0002 Non-Goals).
pub(super) fn stake(sk: &SigningKey, receiver: Address, amount: u128, nonce: u64) -> Transaction {
    let mut tx = signed_transfer(sk, receiver, amount, nonce);
    tx.tx_type = TransactionType::Stake;
    tx.signature = sk.sign(&tx.signing_payload(&Genesis::dev().chain_id)).to_bytes();
    tx
}

/// The task the workload commits: alice submits, the executor key answers.
pub(super) fn workload_task() -> ComputeTask {
    task_for(
        addr(&alice_key()),
        addr(&executor_key()),
        [0x5A; 32],
        vec![1, 2, 3],
    )
}

/// The executor's receipt for [`workload_task`], over its input.
pub(super) fn workload_receipt() -> Receipt {
    let sk = executor_key();
    let task = workload_task();
    let mut receipt = signed_receipt_for(&sk, task.task_id(), vec![0xAB], 1);
    receipt.input_commitment = task.input_commitment;
    receipt.signature = sk.sign(&receipt.receipt_hash().0).to_bytes();
    receipt
}

/// The transactions of each block of the workload chain, in order, from
/// height 1:
///
/// | Height | Body | Applied at |
/// |---|---|---|
/// | 1 | three transfers from the dev account | 0, 1, 2 |
/// | 2 | a `Stake` from alice | 0 |
/// | 3 | a `ComputeTask` from alice | 0 |
/// | 4 | its `AnchorReceipt`, from the executor | 0 |
/// | 5 | the transfer at 1/0 again, the stake at 2/0 again, a new transfer | 2 (0 and 1 skipped) |
/// | 6 | nothing | — |
/// | 7 | a transfer from alice | 0 |
pub(super) fn workload() -> Vec<Vec<Transaction>> {
    let (dev, alice, executor) = (dev_key(), alice_key(), executor_key());
    let fund_alice = signed_transfer(&dev, addr(&alice), 10_000, 0);
    let alice_stake = stake(&alice, CAROL, 100, 0);
    vec![
        vec![
            fund_alice.clone(),
            signed_transfer(&dev, addr(&executor), 1_000, 1),
            signed_transfer(&dev, CAROL, 5, 2),
        ],
        vec![alice_stake.clone()],
        vec![signed_task_tx(&alice, 1, workload_task())],
        vec![signed_anchor_tx(&executor, 0, workload_receipt())],
        vec![fund_alice, alice_stake, signed_transfer(&dev, CAROL, 7, 3)],
        vec![],
        vec![signed_transfer(&alice, CAROL, 1, 2)],
    ]
}

/// Where each applied transaction of [`workload`] must be: `(height,
/// position)`, eight entries, in sequence order.
pub(super) const WORKLOAD_APPLIED: [(u64, u32); 8] = [
    (1, 0),
    (1, 1),
    (1, 2),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 2),
    (7, 0),
];

/// A node of the dev chain, at its genesis.
fn genesis_node() -> NodeBackend<InMemoryStorage> {
    let node = make_backend();
    node.ensure_genesis(&Genesis::dev()).unwrap();
    node
}

/// Builds a valid block of `txs` on `node`'s tip, applies it, returns it.
pub(super) fn commit<S: Storage>(node: &NodeBackend<S>, txs: Vec<Transaction>) -> Block {
    let block = build_valid_block(node, txs);
    node.apply_block(&block).unwrap();
    block
}

/// Applies the first `blocks` blocks of [`workload`] to `node`, from its
/// genesis, and returns them.
pub(super) fn apply_workload<S: Storage>(node: &NodeBackend<S>, blocks: usize) -> Vec<Block> {
    workload().into_iter().take(blocks).map(|txs| commit(node, txs)).collect()
}

/// The stored location of `tx`, by its canonical hash.
pub(super) fn location<S: Storage>(node: &NodeBackend<S>, tx: &Transaction) -> Option<(u64, u32)> {
    node.storage.get_tx_location(&compute_tx_hash(tx)).unwrap()
}

/// What a refused block must leave as it was.
#[derive(Debug, PartialEq, Eq)]
struct Tip {
    height: u64,
    last_seq: u64,
}

fn tip<S: Storage>(node: &NodeBackend<S>) -> Tip {
    Tip {
        height: node.storage.get_latest_height().unwrap(),
        last_seq: node.storage.get_last_included_tx_seq().unwrap(),
    }
}

// ── The write rule, case by case ────────────────────────────────────────

#[test]
fn genesis_without_transactions_has_no_location() {
    let node = genesis_node();
    assert_eq!(
        tip(&node),
        Tip {
            height: 0,
            last_seq: 0
        }
    );
    let genesis = node.storage.get_block_by_height(0).unwrap().unwrap();
    assert!(genesis.body.transactions.is_empty());
    for txs in workload() {
        for tx in &txs {
            assert_eq!(location(&node, tx), None);
        }
    }
}

#[test]
fn one_applied_transfer_is_located_at_its_height_and_position() {
    let node = genesis_node();
    let tx = signed_transfer(&dev_key(), CAROL, 1, 0);
    commit(&node, vec![tx.clone()]);
    assert_eq!(location(&node, &tx), Some((1, 0)));
    assert_eq!(
        tip(&node),
        Tip {
            height: 1,
            last_seq: 1
        }
    );
}

#[test]
fn several_transfers_in_one_block_take_their_body_positions() {
    let node = genesis_node();
    let block = apply_workload(&node, 1).remove(0);
    assert_eq!(block.body.transactions.len(), 3);
    for (i, tx) in block.body.transactions.iter().enumerate() {
        assert_eq!(location(&node, tx), Some((1, u32::try_from(i).unwrap())));
    }
    assert_eq!(
        tip(&node),
        Tip {
            height: 1,
            last_seq: 3
        }
    );
}

#[test]
fn an_applied_stake_is_located() {
    let node = genesis_node();
    let blocks = apply_workload(&node, 2);
    let stake = &blocks[1].body.transactions[0];
    assert_eq!(stake.tx_type, TransactionType::Stake);
    assert_eq!(location(&node, stake), Some((2, 0)));
}

#[test]
fn an_applied_compute_task_is_located() {
    let node = genesis_node();
    let blocks = apply_workload(&node, 3);
    let task = &blocks[2].body.transactions[0];
    assert_eq!(task.tx_type, TransactionType::ComputeTask);
    assert!(node.storage.has_task(&workload_task().task_id()).unwrap());
    assert_eq!(location(&node, task), Some((3, 0)));
}

#[test]
fn an_applied_anchor_receipt_is_located() {
    let node = genesis_node();
    let blocks = apply_workload(&node, 4);
    let anchor = &blocks[3].body.transactions[0];
    assert_eq!(anchor.tx_type, TransactionType::AnchorReceipt);
    assert!(node.storage.has_receipt(&workload_task().task_id()).unwrap());
    assert_eq!(location(&node, anchor), Some((4, 0)));
}

#[test]
fn a_transfer_and_a_stake_included_again_keep_their_first_location() {
    // Block 5 carries the transfer of 1/0 and the stake of 2/0 again, then a
    // new transfer. The two are skipped: no entry, no sequence, and their
    // first locations unchanged. The new one keeps its body position, 2.
    let node = genesis_node();
    let blocks = apply_workload(&node, 4);
    let (transfer, stake) = (
        blocks[0].body.transactions[0].clone(),
        blocks[1].body.transactions[0].clone(),
    );
    assert_eq!(transfer.tx_type, TransactionType::Transfer);
    assert_eq!(stake.tx_type, TransactionType::Stake);
    let before = tip(&node);
    let block5 = commit(&node, workload().remove(4));
    assert_eq!(block5.body.transactions[0], transfer);
    assert_eq!(block5.body.transactions[1], stake);
    assert_eq!(location(&node, &transfer), Some((1, 0)));
    assert_eq!(location(&node, &stake), Some((2, 0)));
    assert_eq!(location(&node, &block5.body.transactions[2]), Some((5, 2)));
    // One sequence for the one applied transaction.
    assert_eq!(
        tip(&node),
        Tip {
            height: 5,
            last_seq: before.last_seq + 1
        }
    );
    assert_eq!(
        node.storage.get_tx_hash_by_seq(before.last_seq + 1).unwrap(),
        Some(compute_tx_hash(&block5.body.transactions[2]))
    );
}

#[test]
fn a_duplicate_within_a_block_is_refused_and_leaves_no_location() {
    let node = genesis_node();
    apply_workload(&node, 1);
    let before = tip(&node);
    let tx = signed_transfer(&dev_key(), CAROL, 9, 3);
    let block = build_valid_block(&node, vec![tx.clone(), tx.clone()]);
    assert!(matches!(
        node.apply_block(&block),
        Err(ApplyBlockError::InvalidNonce(1))
    ));
    assert_eq!(location(&node, &tx), None);
    assert_eq!(tip(&node), before);
}

#[test]
fn a_repeated_compute_task_is_refused_and_leaves_no_location() {
    let node = genesis_node();
    let blocks = apply_workload(&node, 3);
    let stored = blocks[2].body.transactions[0].clone();
    let before = tip(&node);
    // The stored transaction again, and the same envelope under a new nonce.
    let renewed = signed_task_tx(&alice_key(), 2, workload_task());
    assert_ne!(compute_tx_hash(&renewed), compute_tx_hash(&stored));
    for again in [stored.clone(), renewed.clone()] {
        let block = build_valid_block(&node, vec![again]);
        assert!(matches!(
            node.apply_block(&block),
            Err(ApplyBlockError::TaskAlreadyRegistered(0))
        ));
    }
    assert_eq!(location(&node, &stored), Some((3, 0)));
    assert_eq!(location(&node, &renewed), None);
    assert_eq!(tip(&node), before);
}

#[test]
fn a_repeated_anchor_receipt_is_refused_and_leaves_no_location() {
    let node = genesis_node();
    let blocks = apply_workload(&node, 4);
    let stored = blocks[3].body.transactions[0].clone();
    let before = tip(&node);
    let renewed = signed_anchor_tx(&executor_key(), 1, workload_receipt());
    assert_ne!(compute_tx_hash(&renewed), compute_tx_hash(&stored));
    for again in [stored.clone(), renewed.clone()] {
        let block = build_valid_block(&node, vec![again]);
        assert!(matches!(
            node.apply_block(&block),
            Err(ApplyBlockError::TaskIdAlreadyAnchored(0))
        ));
    }
    assert_eq!(location(&node, &stored), Some((4, 0)));
    assert_eq!(location(&node, &renewed), None);
    assert_eq!(tip(&node), before);
}

#[test]
fn consecutive_blocks_locate_every_applied_transaction() {
    let node = genesis_node();
    let blocks = apply_workload(&node, workload().len());
    assert_eq!(blocks.len(), 7);
    let n = u64::try_from(WORKLOAD_APPLIED.len()).unwrap();
    assert_eq!(
        tip(&node),
        Tip {
            height: 7,
            last_seq: n
        }
    );
    // Sequence s names the transaction stored at the s-th expected place.
    for (s, (height, position)) in (1..=n).zip(WORKLOAD_APPLIED) {
        let hash = node.storage.get_tx_hash_by_seq(s).unwrap().unwrap();
        assert_eq!(
            node.storage.get_tx_location(&hash).unwrap(),
            Some((height, position)),
            "sequence {s}"
        );
        let block = &blocks[usize::try_from(height).unwrap() - 1];
        let at = &block.body.transactions[usize::try_from(position).unwrap()];
        assert_eq!(compute_tx_hash(at), hash, "sequence {s}");
    }
}

#[tokio::test]
async fn a_produced_block_records_the_positions_of_its_body() {
    let node = genesis_node();
    let dev = dev_key();
    for nonce in 0..3u64 {
        let receiver = Address([0x80 + u8::try_from(nonce).unwrap(); 32]);
        node.submit_transaction(signed_transfer(&dev, receiver, 10, nonce))
            .await
            .unwrap();
    }
    node.produce_block().await.unwrap();
    let block = node.storage.get_block_by_height(1).unwrap().unwrap();
    assert_eq!(block.body.transactions.len(), 3);
    for (i, tx) in block.body.transactions.iter().enumerate() {
        assert_eq!(location(&node, tx), Some((1, u32::try_from(i).unwrap())));
    }
}

// ── Nothing of a refused block or a failed batch ────────────────────────

#[test]
fn a_refused_block_leaves_no_location() {
    let node = genesis_node();
    apply_workload(&node, 1);
    let before = tip(&node);
    let dev = dev_key();
    let valid = signed_transfer(&dev, CAROL, 1, 3);
    // Valid at 0, a wrong nonce at 1: refused at 1, nothing of 0 written.
    let block = build_valid_block(
        &node,
        vec![valid.clone(), signed_transfer(&dev, CAROL, 1, 9)],
    );
    assert!(matches!(
        node.apply_block(&block),
        Err(ApplyBlockError::InvalidNonce(1))
    ));
    // Every transaction valid, the state_root wrong: refused by rule (w).
    let mut block = build_valid_block(&node, vec![valid.clone()]);
    block.header.state_root.0[0] ^= 1;
    super::tests::sign_block(
        &mut block,
        &mbongo_core::genesis::dev_authority_seed(),
        &Genesis::dev().chain_id,
    );
    assert!(matches!(
        node.apply_block(&block),
        Err(ApplyBlockError::StateRootMismatch { .. })
    ));
    assert_eq!(location(&node, &valid), None);
    assert_eq!(tip(&node), before);
    // The same transaction in a valid block is then located normally.
    commit(&node, vec![valid.clone()]);
    assert_eq!(location(&node, &valid), Some((2, 0)));
}

#[tokio::test]
async fn a_failed_batch_leaves_no_location() {
    use super::durability_tests::Recording;
    use std::sync::atomic::Ordering;
    let log = Arc::default();
    let (store, fail) = Recording::new(&log);
    let node = dev_producer(store);
    node.ensure_genesis(&Genesis::dev()).unwrap();
    let tx = signed_transfer(&dev_key(), CAROL, 1, 0);
    node.submit_transaction(tx.clone()).await.unwrap();
    fail.store(true, Ordering::SeqCst);
    assert!(node.produce_block().await.is_err());
    assert_eq!(location(&node, &tx), None);
    assert_eq!(
        tip(&node),
        Tip {
            height: 0,
            last_seq: 0
        }
    );
    fail.store(false, Ordering::SeqCst);
    node.produce_block().await.unwrap();
    assert_eq!(location(&node, &tx), Some((1, 0)));
    assert_eq!(
        tip(&node),
        Tip {
            height: 1,
            last_seq: 1
        }
    );
}

#[test]
fn locations_are_written_only_in_the_block_batches() {
    // The store logs every write. The whole workload is exactly one batch
    // per block, each indexing one height: no location is written apart
    // from its block, and every applied transaction has one.
    use super::durability_tests::Recording;
    let log: super::durability_tests::Log = Arc::default();
    let (store, _) = Recording::new(&log);
    let node = NodeBackend::new(store, false);
    node.ensure_genesis(&Genesis::dev()).unwrap();
    let blocks = apply_workload(&node, workload().len());
    let mut expected = vec!["write Synced [0]".to_string()];
    expected.extend((1..=7).map(|h| format!("write Buffered [{h}]")));
    assert_eq!(*log.lock().unwrap(), expected);
    let applied = WORKLOAD_APPLIED.len();
    let total: usize = blocks.iter().map(|b| b.body.transactions.len()).sum();
    assert_eq!((applied, total), (8, 10), "two skipped re-inclusions");
    let n = u64::try_from(applied).unwrap();
    assert_eq!(node.storage.get_last_included_tx_seq().unwrap(), n);
    for s in 1..=n {
        let hash = node.storage.get_tx_hash_by_seq(s).unwrap().unwrap();
        assert!(
            node.storage.get_tx_location(&hash).unwrap().is_some(),
            "sequence {s}"
        );
    }
}

#[test]
#[cfg(target_pointer_width = "64")]
fn a_position_beyond_u32_fails_the_batch() {
    // T-S14: the node-local guard, on a synthetic position.
    let hash = Hash([0x61; 32]);
    let last = usize::try_from(u32::MAX).unwrap();
    match tx_location_op(hash, 9, last) {
        Ok(BatchOp::PutTxLocation(h, 9, u32::MAX)) if h == hash => {}
        _ => panic!("the last u32 position must be accepted"),
    }
    match tx_location_op(hash, 9, last + 1) {
        Err(ApplyBlockError::Storage(msg)) => assert!(msg.contains("does not fit"), "{msg}"),
        _ => panic!("a position beyond u32 must fail the batch"),
    }
}

// ── Submissions to a node that is not the producer (RFC 0006 §7) ────────

#[tokio::test]
async fn a_submission_refused_by_a_follower_leaves_no_location() {
    // However it refuses, the index and the tip stay what they were. The
    // same transaction in a peer's block is then located, so the refusal is
    // what left it out; sent again, it keeps that location.
    let mut node = NodeBackend::new(InMemoryStorage::new(), false);
    node.ensure_genesis(&Genesis::dev()).unwrap();
    apply_workload(&node, 1);
    let before = (node.storage.entries(), tip(&node));
    assert_eq!(before.0.len(), 3);
    let valid = signed_transfer(&dev_key(), CAROL, 1, 3);
    let mut forged = valid.clone();
    forged.amount += 1;

    let mut refusals = vec![
        (
            "no route",
            &valid,
            SubmitFailure::NoRoute,
            node.submit_transaction(valid.clone()).await,
        ),
        (
            "altered after signing",
            &forged,
            SubmitFailure::Invalid,
            node.submit_transaction(forged.clone()).await,
        ),
        (
            "forwarded to it",
            &valid,
            SubmitFailure::Misrouted,
            node.submit_forwarded_transaction(valid.clone()).await,
        ),
    ];
    // A producer that takes the connection and never answers.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/rpc", silent.local_addr().unwrap());
    let wait = std::time::Duration::from_millis(200);
    node.set_forwarder(Forwarder::loopback(&url, wait, Genesis::dev().chain_id).unwrap());
    refusals.push((
        "a producer that does not answer",
        &valid,
        SubmitFailure::NotDelivered,
        node.submit_transaction(valid.clone()).await,
    ));
    assert_eq!(refusals.len(), 4);
    for (name, tx, expected, result) in refusals {
        assert_eq!(result.unwrap_err().submit_failure(), expected, "{name}");
        assert_eq!(location(&node, tx), None, "{name}");
        assert!(!node.is_pending(&compute_tx_hash(tx)).await, "{name}");
    }
    assert_eq!((node.storage.entries(), tip(&node)), before);

    let block = build_valid_block(&node, vec![valid.clone()]);
    assert!(matches!(
        node.receive_block(&block).await,
        Received::Applied(_)
    ));
    assert_eq!(location(&node, &valid), Some((2, 0)));
    let after = (node.storage.entries(), tip(&node));
    assert_eq!(after.0.len(), 4);
    assert_eq!(
        node.submit_transaction(valid.clone()).await.unwrap(),
        compute_tx_hash(&valid).to_string()
    );
    assert_eq!((node.storage.entries(), tip(&node)), after);
}

// ── Corrupt and absent metadata on the commit path (EXP-4B1 D4, R-1) ────

/// A data directory of its own under the system temporary directory,
/// removed when dropped.
pub(super) struct Scratch(pub(super) std::path::PathBuf);

impl Scratch {
    pub(super) fn new(name: &str) -> Self {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "mbongo-tx-location-{name}-{}-{unique}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Opens the closed database at `path` with raw RocksDB, every column
/// family, to read or damage it as a test needs.
pub(super) fn raw_db(path: &std::path::Path) -> rocksdb::DB {
    let names = rocksdb::DB::list_cf(&rocksdb::Options::default(), path).unwrap();
    rocksdb::DB::open_cf(&rocksdb::Options::default(), path, &names).unwrap()
}

/// A follower on a RocksDB directory, at the dev genesis.
fn rocks_node(dir: &Scratch) -> NodeBackend<mbongo_storage::RocksDbStorage> {
    let node = NodeBackend::new(mbongo_storage::RocksDbStorage::open(&dir.0).unwrap(), false);
    node.ensure_genesis(&Genesis::dev()).unwrap();
    node
}

#[test]
fn an_absent_latest_height_after_genesis_is_height_zero() {
    // R-1: the genesis batch indexes height 0 and leaves latest_height
    // absent. That is height 0, not corruption: block 1 applies, and the key
    // then holds 1.
    let dir = Scratch::new("r1-absent");
    {
        let node = rocks_node(&dir);
        assert_eq!(node.latest_height().unwrap(), 0);
    }
    {
        let db = raw_db(&dir.0);
        let meta = db.cf_handle("meta").unwrap();
        assert_eq!(db.get_cf(&meta, b"latest_height").unwrap(), None);
    }
    let node = rocks_node(&dir);
    let tx = signed_transfer(&dev_key(), CAROL, 1, 0);
    commit(&node, vec![tx.clone()]);
    assert_eq!(location(&node, &tx), Some((1, 0)));
    drop(node);
    let db = raw_db(&dir.0);
    let meta = db.cf_handle("meta").unwrap();
    assert_eq!(
        db.get_cf(&meta, b"latest_height").unwrap(),
        Some(1u64.to_be_bytes().to_vec())
    );
}

#[test]
fn malformed_commit_metadata_refuses_the_block_without_a_panic() {
    // At height 1, a present but malformed latest_height (R-1),
    // last_included_tx_seq, or height-index value of the tip: block 2 is
    // refused with a storage error, nothing of it is written, nothing panics.
    type Damage = fn(&rocksdb::DB);
    let cases: [(&str, Damage); 4] = [
        ("latest_height of 0 bytes", |db| {
            db.put_cf(&db.cf_handle("meta").unwrap(), b"latest_height", []).unwrap();
        }),
        ("latest_height of 9 bytes", |db| {
            db.put_cf(&db.cf_handle("meta").unwrap(), b"latest_height", [0u8; 9]).unwrap();
        }),
        ("last_included_tx_seq of 7 bytes", |db| {
            db.put_cf(
                &db.cf_handle("meta").unwrap(),
                b"last_included_tx_seq",
                [0u8; 7],
            )
            .unwrap();
        }),
        ("height index of the tip of 31 bytes", |db| {
            db.put_cf(
                &db.cf_handle("height_index").unwrap(),
                1u64.to_be_bytes(),
                [0u8; 31],
            )
            .unwrap();
        }),
    ];
    assert_eq!(cases.len(), 4, "cases stated before they run");
    // Blocks 1 and 2, built on an intact node of the same chain.
    let (first, second) = (
        signed_transfer(&dev_key(), CAROL, 1, 0),
        signed_transfer(&dev_key(), CAROL, 1, 1),
    );
    let intact = genesis_node();
    let block1 = commit(&intact, vec![first.clone()]);
    let block2 = build_valid_block(&intact, vec![second.clone()]);
    for (case, damage) in cases {
        let dir = Scratch::new("malformed");
        {
            let node = rocks_node(&dir);
            node.apply_block(&block1).unwrap();
        }
        damage(&raw_db(&dir.0));
        let node = rocks_node(&dir);
        match node.apply_block(&block2) {
            Err(ApplyBlockError::Storage(msg)) => {
                assert!(msg.contains("Serialization"), "{case}: {msg}");
            }
            other => panic!("{case}: expected a storage error, got {other:?}"),
        }
        assert_eq!(location(&node, &second), None, "{case}");
        assert_eq!(location(&node, &first), Some((1, 0)), "{case}");
        assert!(
            node.storage.get_transaction(&compute_tx_hash(&second)).unwrap().is_none(),
            "{case}"
        );
    }
}

// ── L1–L5 over the whole index (RFC 0007 §3; EXP-4B1 milestone E) ──────

/// A store whose whole location index, and whose stored block bytes, a
/// test can read (the `test-diagnostics` feature; decisions D3 and D5).
pub(super) trait Diagnostics: Storage {
    /// Every location entry, raw: key bytes to value bytes.
    fn entries(&self) -> BTreeMap<Vec<u8>, Vec<u8>>;
    /// The bytes stored for block `hash`, undecoded.
    fn raw_block(&self, hash: &Hash) -> Option<Vec<u8>>;
}

impl Diagnostics for InMemoryStorage {
    fn entries(&self) -> BTreeMap<Vec<u8>, Vec<u8>> {
        self.tx_location_entries().unwrap()
    }
    fn raw_block(&self, hash: &Hash) -> Option<Vec<u8>> {
        self.raw_block_bytes(hash).unwrap()
    }
}

impl Diagnostics for mbongo_storage::RocksDbStorage {
    fn entries(&self) -> BTreeMap<Vec<u8>, Vec<u8>> {
        self.tx_location_entries().unwrap()
    }
    fn raw_block(&self, hash: &Hash) -> Option<Vec<u8>> {
        self.raw_block_bytes(hash).unwrap()
    }
}

use std::collections::BTreeMap;

/// Where every applied transaction must be, derived from the stored chain
/// alone and never from the index: each block from height 0 to the tip, in
/// body order, by canonical hash. The first occurrence of a hash is its
/// applied one (RFC 0007 §2 theorem); a later one is a skipped re-inclusion,
/// which only a `Transfer` or a `Stake` can be.
pub(super) fn expected_index<S: Storage>(node: &NodeBackend<S>) -> BTreeMap<[u8; 32], (u64, u32)> {
    let tip = node.storage.get_latest_height().unwrap();
    let mut expected = BTreeMap::new();
    for height in 0..=tip {
        let block = node.storage.get_block_by_height(height).unwrap().unwrap();
        assert_eq!(block.header.height, height);
        for (i, tx) in block.body.transactions.iter().enumerate() {
            let position = u32::try_from(i).unwrap();
            match expected.entry(compute_tx_hash(tx).0) {
                std::collections::btree_map::Entry::Occupied(_) => assert!(
                    matches!(
                        tx.tx_type,
                        TransactionType::Transfer | TransactionType::Stake
                    ),
                    "only a Transfer or a Stake is ever included again ({height}/{i})"
                ),
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert((height, position));
                }
            }
        }
    }
    expected
}

/// Checks L1, L2, L4 and L5, and that the index equals [`expected_index`]
/// entry for entry. Returns the decoded index, for L3 across commits.
///
/// L4 is checked both on the decoded block (it re-encodes to the hash it is
/// indexed under) and on its stored bytes (they hash to that hash): only
/// the second sees bytes appended after a valid encoding.
pub(super) fn check_index<S: Diagnostics>(
    node: &NodeBackend<S>,
) -> Result<BTreeMap<[u8; 32], (u64, u32)>, String> {
    let storage = node.storage.as_ref();
    let n = storage.get_last_included_tx_seq().map_err(|e| e.to_string())?;
    let raw = storage.entries();
    // L1: exactly N entries.
    let count = u64::try_from(raw.len()).unwrap();
    if count != n {
        return Err(format!("L1: {count} entries, last_included_tx_seq {n}"));
    }
    let mut index = BTreeMap::new();
    for (key, value) in &raw {
        let key: [u8; 32] =
            key.as_slice().try_into().map_err(|_| format!("a key of {} bytes", key.len()))?;
        let location = storage.get_tx_location(&Hash(key)).map_err(|e| e.to_string())?;
        if value.len() != 12 || location.is_none() {
            return Err(format!("a value of {} bytes", value.len()));
        }
        index.insert(key, location.unwrap());
    }
    // The whole index, against the chain.
    let expected = expected_index(node);
    if index != expected {
        return Err(format!(
            "the index differs from the chain: {} entries, {} expected",
            index.len(),
            expected.len()
        ));
    }
    // L2 and L5: sequences 1..=N name indexed hashes, in chain order.
    let mut previous: Option<(u64, u32)> = None;
    for s in 1..=n {
        let hash = storage
            .get_tx_hash_by_seq(s)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("L2: no hash at sequence {s}"))?;
        let location = *index.get(&hash.0).ok_or_else(|| format!("L2: sequence {s} unindexed"))?;
        if previous.is_some_and(|p| p >= location) {
            return Err(format!(
                "L5: sequence {s} at {location:?} after {previous:?}"
            ));
        }
        previous = Some(location);
    }
    // L4: each entry names its block and its transaction.
    for (hash, &(height, position)) in &index {
        let block = storage
            .get_block_by_height(height)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("L4: no block at {height}"))?;
        if block.header.height != height {
            return Err(format!(
                "L4: the block at {height} says {}",
                block.header.height
            ));
        }
        let block_hash = compute_block_hash(&block);
        let stored = storage
            .raw_block(&block_hash)
            .ok_or_else(|| format!("L4: block {height} is not stored under its hash"))?;
        if Hash(*blake3::hash(&stored).as_bytes()) != block_hash {
            return Err(format!(
                "L4: the stored bytes of block {height} do not hash to it"
            ));
        }
        let tx = block
            .body
            .transactions
            .get(usize::try_from(position).unwrap())
            .ok_or_else(|| format!("L4: position {position} beyond block {height}"))?;
        if compute_tx_hash(tx).0 != *hash {
            return Err(format!("L4: another transaction at {height}/{position}"));
        }
    }
    Ok(index)
}

/// L3: every entry of `before` is in `after`, unchanged.
pub(super) fn assert_append_only(
    before: &BTreeMap<Vec<u8>, Vec<u8>>,
    after: &BTreeMap<Vec<u8>, Vec<u8>>,
) {
    for (key, value) in before {
        assert_eq!(
            after.get(key),
            Some(value),
            "L3: an entry changed or vanished"
        );
    }
}

/// Applies `blocks` to `node` one at a time, checking L1–L5 and L3 after
/// each. Returns the final raw index.
fn apply_checked<S: Diagnostics>(
    node: &NodeBackend<S>,
    blocks: &[Block],
) -> BTreeMap<Vec<u8>, Vec<u8>> {
    let mut before = node.storage.entries();
    check_index(node).unwrap();
    for block in blocks {
        node.apply_block(block).unwrap();
        check_index(node).unwrap();
        let after = node.storage.entries();
        assert_append_only(&before, &after);
        before = after;
    }
    before
}

#[test]
fn the_index_equals_the_chain_after_every_block() {
    // T-S2, T-S3, T-S4: L1–L5 after each block of the workload, with L3
    // between blocks, and the exact places of every applied transaction.
    let node = genesis_node();
    let blocks: Vec<Block> = {
        let builder = genesis_node();
        apply_workload(&builder, workload().len())
    };
    let raw = apply_checked(&node, &blocks);
    assert_eq!(raw.len(), WORKLOAD_APPLIED.len());
    let mut places: Vec<(u64, u32)> = check_index(&node).unwrap().into_values().collect();
    places.sort_unstable();
    assert_eq!(places, WORKLOAD_APPLIED);
}

#[test]
fn the_index_of_an_empty_chain_is_empty() {
    // T-S1 on both stores: N = 0, no entry.
    let node = genesis_node();
    assert!(check_index(&node).unwrap().is_empty());
    let dir = Scratch::new("empty");
    let rocks = rocks_node(&dir);
    assert!(check_index(&rocks).unwrap().is_empty());
}

#[tokio::test]
async fn producer_follower_and_replays_hold_byte_identical_indexes() {
    // T-S5, T-S6, T-S7: a producer builds the chain, producing every block
    // it can from its mempool; it commits the block of re-inclusions, which
    // no mempool admits, through apply_block. A follower receives each
    // block as a peer's; replays apply them to a memory store and to a
    // RocksDB store, which is then reopened. Every index is byte for byte
    // the same, and L1–L5 hold on each.
    let producer = genesis_node();
    for (height, txs) in workload().into_iter().enumerate() {
        let included_before = txs.iter().any(|tx| location(&producer, tx).is_some());
        if included_before {
            commit(&producer, txs);
        } else {
            for tx in txs {
                producer.submit_transaction(tx).await.unwrap();
            }
            producer.produce_block().await.unwrap();
        }
        assert_eq!(
            producer.storage.get_latest_height().unwrap(),
            u64::try_from(height).unwrap() + 1
        );
    }
    let tip = producer.storage.get_latest_height().unwrap();
    let blocks: Vec<Block> = (1..=tip)
        .map(|h| producer.storage.get_block_by_height(h).unwrap().unwrap())
        .collect();
    // The chain holds what this test is about.
    let types: Vec<TransactionType> = blocks
        .iter()
        .flat_map(|b| b.body.transactions.iter().map(|tx| tx.tx_type))
        .collect();
    assert!(types.contains(&TransactionType::ComputeTask));
    assert!(types.contains(&TransactionType::AnchorReceipt));
    assert_eq!(types.len(), 10);
    let reference = producer.storage.entries();
    assert_eq!(reference.len(), 8, "two of ten were skipped re-inclusions");
    check_index(&producer).unwrap();

    // A follower, through the path of a peer's block.
    let follower = NodeBackend::new(InMemoryStorage::new(), false);
    follower.ensure_genesis(&Genesis::dev()).unwrap();
    let mut before = follower.storage.entries();
    for block in &blocks {
        assert!(matches!(
            follower.receive_block(block).await,
            Received::Applied(_)
        ));
        check_index(&follower).unwrap();
        let after = follower.storage.entries();
        assert_append_only(&before, &after);
        before = after;
    }
    assert_eq!(follower.storage.entries(), reference, "follower");

    // Replays: memory, then RocksDB, closed and reopened.
    let memory = genesis_node();
    assert_eq!(apply_checked(&memory, &blocks), reference, "memory replay");
    let dir = Scratch::new("parity");
    {
        let rocks = rocks_node(&dir);
        assert_eq!(apply_checked(&rocks, &blocks), reference, "RocksDB replay");
    }
    let reopened = rocks_node(&dir);
    assert_eq!(
        reopened.storage.entries(),
        reference,
        "RocksDB after reopen"
    );
    check_index(&reopened).unwrap();
    // A stored block is refused after the reopen, and changes nothing.
    assert!(reopened.apply_block(&blocks[blocks.len() - 1]).is_err());
    assert_eq!(reopened.storage.entries(), reference);
}

#[test]
fn trailing_bytes_after_a_stored_block_are_seen_only_in_its_stored_bytes() {
    // D5: a block stored with bytes appended after its encoding still
    // decodes, and re-encodes to the hash it is indexed under. Only the hash
    // of the stored bytes, read by the test-only raw read, sees it.
    let dir = Scratch::new("trailing");
    let blocks: Vec<Block> = {
        let builder = genesis_node();
        apply_workload(&builder, 4)
    };
    {
        let node = rocks_node(&dir);
        apply_checked(&node, &blocks);
    }
    let target = compute_block_hash(&blocks[2]);
    {
        let db = raw_db(&dir.0);
        let cf = db.cf_handle("blocks").unwrap();
        let mut bytes = db.get_cf(&cf, target.0).unwrap().unwrap();
        bytes.push(0xFF);
        db.put_cf(&cf, target.0, bytes).unwrap();
    }
    let node = rocks_node(&dir);
    let decoded = node.storage.get_block_by_height(3).unwrap().unwrap();
    assert_eq!(
        compute_block_hash(&decoded),
        target,
        "decoding hides the bytes"
    );
    let err = check_index(&node).unwrap_err();
    assert!(err.contains("stored bytes of block 3"), "{err}");
}

#[test]
fn a_reader_racing_commits_never_sees_a_location_without_its_block() {
    // T-S13 and R-3: one writer commits 30 blocks to RocksDB while two
    // readers read as a lookup would, location first. A location seen is
    // never above latest_height read after it, its block is there, and it
    // names the transaction. latest_height never goes down.
    let blocks: Vec<Block> = {
        let builder = genesis_node();
        let dev = dev_key();
        (0..30u64)
            .map(|b| {
                let txs = (0..3u64).map(|i| signed_transfer(&dev, CAROL, 1, b * 3 + i)).collect();
                commit(&builder, txs)
            })
            .collect()
    };
    let hashes: Vec<Hash> = blocks
        .iter()
        .flat_map(|b| b.body.transactions.iter().map(compute_tx_hash))
        .collect();
    assert_eq!(hashes.len(), 90);
    let dir = Scratch::new("race");
    let node = rocks_node(&dir);
    let done = std::sync::atomic::AtomicBool::new(false);
    let seen = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..2 {
            s.spawn(|| {
                let mut last_height = 0;
                while !done.load(std::sync::atomic::Ordering::SeqCst) {
                    for hash in &hashes {
                        let Some((height, position)) = node.storage.get_tx_location(hash).unwrap()
                        else {
                            continue;
                        };
                        let latest = node.storage.get_latest_height().unwrap();
                        assert!(latest >= last_height, "latest_height went down");
                        last_height = latest;
                        assert!(height <= latest, "a location above the tip");
                        let block = node.storage.get_block_by_height(height).unwrap().unwrap();
                        let tx = &block.body.transactions[usize::try_from(position).unwrap()];
                        assert_eq!(compute_tx_hash(tx), *hash);
                        seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    }
                }
            });
        }
        for block in &blocks {
            node.apply_block(block).unwrap();
        }
        done.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    assert!(
        seen.load(std::sync::atomic::Ordering::SeqCst) > 0,
        "the readers saw nothing"
    );
    assert_eq!(check_index(&node).unwrap().len(), 90);
}

#[test]
fn a_commit_holds_the_single_writer_until_its_batch_is_written() {
    // R-3, grounded in the locking design: while one commit is inside its
    // write, a second commit is refused with WriterBusy, and no location of
    // the first is visible yet. Once the write returns, all of it is.
    use super::durability_tests::{Pause, Recording};
    let log = Arc::default();
    let (store, _) = Recording::new(&log);
    let node = NodeBackend::new(store, false);
    node.ensure_genesis(&Genesis::dev()).unwrap();
    let tx = signed_transfer(&dev_key(), CAROL, 1, 0);
    let block = {
        let builder = genesis_node();
        build_valid_block(&builder, vec![tx.clone()])
    };
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    *node.storage.pause.lock().unwrap() = Some(Pause {
        entered: entered_tx,
        release: release_rx,
    });
    std::thread::scope(|s| {
        let first = s.spawn(|| node.apply_block(&block));
        entered_rx.recv().unwrap();
        assert!(matches!(
            node.apply_block(&block),
            Err(ApplyBlockError::WriterBusy)
        ));
        assert_eq!(location(&node, &tx), None);
        assert_eq!(node.storage.get_latest_height().unwrap(), 0);
        release_tx.send(()).unwrap();
        first.join().unwrap().unwrap();
    });
    assert_eq!(location(&node, &tx), Some((1, 0)));
    assert_eq!(node.storage.get_latest_height().unwrap(), 1);
}
