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
