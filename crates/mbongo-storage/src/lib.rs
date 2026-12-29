//! Storage backends for Mbongo Chain.
//!
//! Provides the [`Storage`] trait for domain-oriented persistence and two
//! implementations:
//!
//! - [`InMemoryStorage`] — `HashMap`-backed store for tests.
//! - [`RocksDbStorage`] — persistent store using RocksDB column families.

pub mod memory;
pub mod rocksdb;
pub mod storage;

pub use memory::InMemoryStorage;
pub use rocksdb::Opened;
pub use rocksdb::RocksDbStorage;
pub use storage::{BatchOp, ChainIdentity, Durability, Storage, StorageError, StoredBlock};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rocksdb::SCHEMA_VERSION_CURRENT;
    use mbongo_core::{
        Account, Address, Block, BlockBody, BlockHeader, Hash, Transaction, TransactionPayload,
        TransactionType,
    };

    fn sample_account() -> (Address, Account) {
        let addr = Address([1u8; 32]);
        let mut account = Account::new(addr);
        account.balance = 42_000;
        account.nonce = 3;
        (addr, account)
    }

    fn sample_transaction() -> (Hash, Transaction) {
        let hash = Hash([2u8; 32]);
        let tx = Transaction {
            tx_type: TransactionType::Transfer,
            sender: Address([3u8; 32]),
            receiver: Address([4u8; 32]),
            amount: 100,
            nonce: 0,
            payload: TransactionPayload::None,
            signature: [0u8; 64],
        };
        (hash, tx)
    }

    fn sample_block() -> (Hash, Block) {
        let hash = Hash([5u8; 32]);
        let block = Block {
            header: BlockHeader {
                parent_hash: Hash::zero(),
                state_root: Hash::zero(),
                transactions_root: Hash::zero(),
                timestamp: 1_700_000_000,
                height: 1,
                producer: mbongo_core::Address::zero(),
            },
            body: BlockBody {
                transactions: vec![Transaction {
                    tx_type: TransactionType::Transfer,
                    sender: Address::zero(),
                    receiver: Address([6u8; 32]),
                    amount: 50,
                    nonce: 0,
                    payload: TransactionPayload::None,
                    signature: [0u8; 64],
                }],
            },
            producer_signature: [0u8; 64],
        };
        (hash, block)
    }

    /// Run the height-index suite against any [`Storage`] implementation.
    fn height_index_suite(store: &dyn Storage) {
        // Initially latest height is 0.
        assert_eq!(store.get_latest_height().unwrap(), 0);
        assert!(store.get_block_by_height(0).unwrap().is_none());

        // Store a block and index it at height 0.
        let (hash, block) = sample_block();
        store.put_block(&hash, &block).unwrap();
        store.put_block_height_index(0, hash).unwrap();

        // Latest height should now be 0 (the height we just stored is 0, and
        // it's only written when > current, but current starts at 0).
        // Actually 0 is not > 0, so the meta won't update past the initial 0.
        // Let's verify lookup works:
        let loaded = store.get_block_by_height(0).unwrap().expect("block at height 0");
        assert_eq!(loaded.header.height, block.header.height);

        // Index at height 1 to test latest-height update.
        let hash2 = Hash([7u8; 32]);
        let block2 = Block {
            header: BlockHeader {
                parent_hash: hash,
                state_root: Hash::zero(),
                transactions_root: Hash::zero(),
                timestamp: 1_700_000_001,
                height: 2,
                producer: mbongo_core::Address::zero(),
            },
            body: BlockBody {
                transactions: vec![],
            },
            producer_signature: [0u8; 64],
        };
        store.put_block(&hash2, &block2).unwrap();
        store.put_block_height_index(2, hash2).unwrap();
        assert_eq!(store.get_latest_height().unwrap(), 2);

        // Height 99 should still be None.
        assert!(store.get_block_by_height(99).unwrap().is_none());
    }

    /// Run the tx-seq suite against any [`Storage`] implementation.
    fn tx_seq_suite(store: &dyn Storage) {
        // Initial state.
        assert_eq!(store.get_last_included_tx_seq().unwrap(), 0);
        assert!(store.get_tx_hash_by_seq(1).unwrap().is_none());

        // Allocate sequence numbers.
        assert_eq!(store.next_tx_seq().unwrap(), 1);
        assert_eq!(store.next_tx_seq().unwrap(), 2);
        assert_eq!(store.next_tx_seq().unwrap(), 3);

        // Index two hashes.
        let h1 = Hash([10u8; 32]);
        let h2 = Hash([11u8; 32]);
        store.put_tx_seq_index(1, &h1).unwrap();
        store.put_tx_seq_index(2, &h2).unwrap();

        assert_eq!(store.get_tx_hash_by_seq(1).unwrap(), Some(h1));
        assert_eq!(store.get_tx_hash_by_seq(2).unwrap(), Some(h2));
        assert!(store.get_tx_hash_by_seq(3).unwrap().is_none());

        // last_included tracking.
        store.set_last_included_tx_seq(2).unwrap();
        assert_eq!(store.get_last_included_tx_seq().unwrap(), 2);
    }

    /// Run the full roundtrip suite against any [`Storage`] implementation.
    fn roundtrip_suite(store: &dyn Storage) {
        // Account roundtrip
        let (addr, account) = sample_account();
        assert!(store.get_account(&addr).unwrap().is_none());
        store.put_account(&addr, &account).unwrap();
        let loaded = store.get_account(&addr).unwrap().expect("account missing");
        assert_eq!(loaded, account);

        // Block roundtrip
        let (hash, block) = sample_block();
        assert!(store.get_block(&hash).unwrap().is_none());
        store.put_block(&hash, &block).unwrap();
        let loaded = store.get_block(&hash).unwrap().expect("block missing");
        assert_eq!(loaded, block);

        // Transaction roundtrip
        let (hash, tx) = sample_transaction();
        assert!(store.get_transaction(&hash).unwrap().is_none());
        store.put_transaction(&hash, &tx).unwrap();
        let loaded = store.get_transaction(&hash).unwrap().expect("transaction missing");
        assert_eq!(loaded, tx);
    }

    /// Run the write_batch suite against any [`Storage`] implementation.
    fn write_batch_suite(store: &dyn Storage) {
        let (addr1, account1) = sample_account();
        let (tx_hash, tx) = sample_transaction();
        let (block_hash, block) = sample_block();

        // All state should be empty before batch.
        assert!(store.get_account(&addr1).unwrap().is_none());
        assert!(store.get_transaction(&tx_hash).unwrap().is_none());
        assert!(store.get_block(&block_hash).unwrap().is_none());
        assert!(store.get_block_by_height(1).unwrap().is_none());
        assert!(store.get_tx_hash_by_seq(1).unwrap().is_none());
        assert_eq!(store.get_last_included_tx_seq().unwrap(), 0);

        // Apply all mutations in a single batch.
        store
            .write_batch(vec![
                BatchOp::PutAccount(addr1, account1.clone()),
                BatchOp::PutTransaction(tx_hash, tx.clone()),
                BatchOp::PutBlock(block_hash, block.clone()),
                BatchOp::PutBlockHeightIndex(1, block_hash),
                BatchOp::PutTxSeqIndex(1, tx_hash),
                BatchOp::SetTxSeq(1),
                BatchOp::SetLastIncludedTxSeq(1),
            ])
            .unwrap();

        // All state should now be readable.
        let loaded_acc = store.get_account(&addr1).unwrap().expect("account");
        assert_eq!(loaded_acc, account1);

        let loaded_tx = store.get_transaction(&tx_hash).unwrap().expect("tx");
        assert_eq!(loaded_tx, tx);

        let loaded_block = store.get_block(&block_hash).unwrap().expect("block");
        assert_eq!(loaded_block, block);

        let loaded_by_height = store.get_block_by_height(1).unwrap().expect("block at height 1");
        assert_eq!(loaded_by_height, block);

        assert_eq!(store.get_latest_height().unwrap(), 1);

        let loaded_seq = store.get_tx_hash_by_seq(1).unwrap().expect("tx seq");
        assert_eq!(loaded_seq, tx_hash);

        assert_eq!(store.get_last_included_tx_seq().unwrap(), 1);
    }

    // ── InMemoryStorage tests ────────────────────────────────────────

    #[test]
    fn memory_account_roundtrip() {
        let store = InMemoryStorage::new();
        let (addr, account) = sample_account();
        store.put_account(&addr, &account).unwrap();
        let loaded = store.get_account(&addr).unwrap().expect("account missing");
        assert_eq!(loaded, account);
    }

    #[test]
    fn memory_block_roundtrip() {
        let store = InMemoryStorage::new();
        let (hash, block) = sample_block();
        store.put_block(&hash, &block).unwrap();
        let loaded = store.get_block(&hash).unwrap().expect("block missing");
        assert_eq!(loaded, block);
    }

    #[test]
    fn memory_transaction_roundtrip() {
        let store = InMemoryStorage::new();
        let (hash, tx) = sample_transaction();
        store.put_transaction(&hash, &tx).unwrap();
        let loaded = store.get_transaction(&hash).unwrap().expect("transaction missing");
        assert_eq!(loaded, tx);
    }

    #[test]
    fn memory_full_roundtrip() {
        let store = InMemoryStorage::new();
        roundtrip_suite(&store);
    }

    #[test]
    fn memory_height_index() {
        let store = InMemoryStorage::new();
        height_index_suite(&store);
    }

    #[test]
    fn memory_tx_seq() {
        let store = InMemoryStorage::new();
        tx_seq_suite(&store);
    }

    #[test]
    fn memory_write_batch() {
        let store = InMemoryStorage::new();
        write_batch_suite(&store);
    }

    // ── RocksDbStorage tests ─────────────────────────────────────────

    #[test]
    fn rocksdb_account_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = RocksDbStorage::open(dir.path()).unwrap();
        let (addr, account) = sample_account();
        store.put_account(&addr, &account).unwrap();
        let loaded = store.get_account(&addr).unwrap().expect("account missing");
        assert_eq!(loaded, account);
    }

    #[test]
    fn rocksdb_block_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = RocksDbStorage::open(dir.path()).unwrap();
        let (hash, block) = sample_block();
        store.put_block(&hash, &block).unwrap();
        let loaded = store.get_block(&hash).unwrap().expect("block missing");
        assert_eq!(loaded, block);
    }

    #[test]
    fn rocksdb_transaction_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = RocksDbStorage::open(dir.path()).unwrap();
        let (hash, tx) = sample_transaction();
        store.put_transaction(&hash, &tx).unwrap();
        let loaded = store.get_transaction(&hash).unwrap().expect("transaction missing");
        assert_eq!(loaded, tx);
    }

    #[test]
    fn rocksdb_full_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = RocksDbStorage::open(dir.path()).unwrap();
        roundtrip_suite(&store);
    }

    #[test]
    fn rocksdb_height_index() {
        let dir = tempfile::tempdir().unwrap();
        let store = RocksDbStorage::open(dir.path()).unwrap();
        height_index_suite(&store);
    }

    #[test]
    fn rocksdb_tx_seq() {
        let dir = tempfile::tempdir().unwrap();
        let store = RocksDbStorage::open(dir.path()).unwrap();
        tx_seq_suite(&store);
    }

    #[test]
    fn rocksdb_write_batch() {
        let dir = tempfile::tempdir().unwrap();
        let store = RocksDbStorage::open(dir.path()).unwrap();
        write_batch_suite(&store);
    }

    // ── Receipt store tests (RFC 0002 Phase 1) ───────────────────────

    /// Run the receipt suite against any [`Storage`] implementation.
    /// Storage treats receipt bytes as opaque; these are arbitrary bytes.
    fn receipt_suite(store: &dyn Storage) {
        let task_a = [0xA1u8; 32];
        let task_b = [0xB2u8; 32];
        let bytes_a = vec![1u8, 2, 3, 4, 5];

        // Missing lookup.
        assert!(!store.has_receipt(&task_a).unwrap());
        assert!(store.get_receipt(&task_a).unwrap().is_none());

        // Write via batch, read back.
        store.write_batch(vec![BatchOp::PutReceipt(task_a, bytes_a.clone())]).unwrap();
        assert!(store.has_receipt(&task_a).unwrap());
        assert_eq!(store.get_receipt(&task_a).unwrap(), Some(bytes_a));

        // Unrelated task id still missing.
        assert!(!store.has_receipt(&task_b).unwrap());

        // Receipt write participates in a batch with existing op kinds.
        let (addr, account) = sample_account();
        let bytes_b = vec![9u8; 64];
        store
            .write_batch(vec![
                BatchOp::PutAccount(addr, account.clone()),
                BatchOp::PutReceipt(task_b, bytes_b.clone()),
            ])
            .unwrap();
        assert!(store.has_receipt(&task_b).unwrap());
        assert_eq!(store.get_receipt(&task_b).unwrap(), Some(bytes_b));
        assert_eq!(store.get_account(&addr).unwrap(), Some(account));
    }

    #[test]
    fn memory_receipts() {
        let store = InMemoryStorage::new();
        receipt_suite(&store);
    }

    #[test]
    fn rocksdb_receipts() {
        let dir = tempfile::tempdir().unwrap();
        let store = RocksDbStorage::open(dir.path()).unwrap();
        receipt_suite(&store);
    }

    // ── Task store tests (RFC 0005 §4) ───────────────────────────────

    /// Run the task suite against any [`Storage`] implementation.
    /// Storage treats task bytes as opaque; these are arbitrary bytes.
    fn task_suite(store: &dyn Storage) {
        let task_a = [0xC1u8; 32];
        let task_b = [0xD2u8; 32];
        let bytes_a = vec![7u8, 8, 9];

        // Missing lookup.
        assert!(!store.has_task(&task_a).unwrap());
        assert!(store.get_task(&task_a).unwrap().is_none());

        // Write via batch, read back.
        store.write_batch(vec![BatchOp::PutTask(task_a, bytes_a.clone())]).unwrap();
        assert!(store.has_task(&task_a).unwrap());
        assert_eq!(store.get_task(&task_a).unwrap(), Some(bytes_a));

        // Unrelated task id still missing.
        assert!(!store.has_task(&task_b).unwrap());

        // The tasks and receipts indexes are distinct keyspaces: a task
        // under an id says nothing about a receipt under the same id, and
        // vice versa (RFC 0005 §4.1 — two derived states, two indexes).
        assert!(!store.has_receipt(&task_a).unwrap());
        store.write_batch(vec![BatchOp::PutReceipt(task_b, vec![1u8])]).unwrap();
        assert!(store.has_receipt(&task_b).unwrap());
        assert!(!store.has_task(&task_b).unwrap());

        // Task write participates in a batch with existing op kinds.
        let (addr, account) = sample_account();
        let bytes_b = vec![3u8; 1155];
        store
            .write_batch(vec![
                BatchOp::PutAccount(addr, account.clone()),
                BatchOp::PutTask(task_b, bytes_b.clone()),
            ])
            .unwrap();
        assert!(store.has_task(&task_b).unwrap());
        assert_eq!(store.get_task(&task_b).unwrap(), Some(bytes_b));
        assert_eq!(store.get_account(&addr).unwrap(), Some(account));
    }

    #[test]
    fn memory_tasks() {
        let store = InMemoryStorage::new();
        task_suite(&store);
    }

    #[test]
    fn rocksdb_tasks() {
        let dir = tempfile::tempdir().unwrap();
        let store = RocksDbStorage::open(dir.path()).unwrap();
        task_suite(&store);
    }

    // ── Schema version and migration tests (RFC 0002 §5) ─────────────

    use ::rocksdb::{ColumnFamilyDescriptor, Options, DB};

    const V1_CFS: [&str; 6] = [
        "accounts",
        "blocks",
        "transactions",
        "meta",
        "height_index",
        "tx_seq_index",
    ];

    /// Creates a database with the v0.2 (schema v1) layout the way v0.2
    /// code did, bypassing the new open sequence. Optionally seeds sample
    /// account/block/transaction data through raw handles.
    fn create_v1_database(path: &std::path::Path, seed_data: bool) {
        use parity_scale_codec::Encode;
        let mut db_opts = Options::default();
        db_opts.create_if_missing(true);
        db_opts.create_missing_column_families(true);
        let cfs: Vec<ColumnFamilyDescriptor> = V1_CFS
            .iter()
            .map(|name| ColumnFamilyDescriptor::new(*name, Options::default()))
            .collect();
        let db = DB::open_cf_descriptors(&db_opts, path, cfs).unwrap();
        if seed_data {
            let (addr, account) = sample_account();
            let (block_hash, block) = sample_block();
            let (tx_hash, tx) = sample_transaction();
            let cf = db.cf_handle("accounts").unwrap();
            db.put_cf(&cf, addr.0, account.encode()).unwrap();
            let cf = db.cf_handle("blocks").unwrap();
            db.put_cf(&cf, block_hash.0, block.encode()).unwrap();
            let cf = db.cf_handle("transactions").unwrap();
            db.put_cf(&cf, tx_hash.0, tx.encode()).unwrap();
        }
        // Dropped here: database closed with no schema_version key and no
        // receipts column family — exactly the v0.2 on-disk state.
    }

    // ── Storage schema 4 (RFC 0006) ──────────────────────────────────────

    use crate::storage::{ChainIdentity, Durability};
    use crate::Opened;
    use mbongo_core::ChainId;
    use std::collections::BTreeMap;
    use std::path::Path;

    const SCHEMA_4_CFS: [&str; 8] = [
        "accounts",
        "blocks",
        "transactions",
        "meta",
        "height_index",
        "tx_seq_index",
        "receipts",
        "tasks",
    ];

    /// The column families of the current schema (5, RFC 0007): those of
    /// schema 4 and `tx_locations`, `default` excluded.
    const CURRENT_CFS: [&str; 9] = [
        "accounts",
        "blocks",
        "transactions",
        "meta",
        "height_index",
        "tx_seq_index",
        "receipts",
        "tasks",
        "tx_locations",
    ];

    /// The identity of test chain `n`, whose genesis block hashes to
    /// `[0xC0 + n; 32]` (the storage layer stores hashes, it does not
    /// compute them).
    fn identity(n: u8) -> ChainIdentity {
        ChainIdentity {
            chain_id: ChainId([n; 32]),
            genesis_hash: Hash([0xC0 + n; 32]),
        }
    }

    /// The genesis batch of test chain `n`: block 0, its height index, one
    /// allocation, and the identity, synced.
    fn genesis_ops(n: u8) -> Vec<BatchOp> {
        let id = identity(n);
        let (_, mut block) = sample_block();
        block.header.height = 0;
        let (addr, account) = sample_account();
        vec![
            BatchOp::PutBlock(id.genesis_hash, block),
            BatchOp::PutBlockHeightIndex(0, id.genesis_hash),
            BatchOp::PutAccount(addr, account),
            BatchOp::PutChainIdentity(id),
        ]
    }

    fn write_genesis(store: &dyn Storage, n: u8) {
        store.write_batch_with(genesis_ops(n), Durability::Synced).unwrap();
    }

    /// Opens an existing database with raw RocksDB, every column family it
    /// has, to build the states a test needs.
    fn raw(path: &Path) -> DB {
        let existing = DB::list_cf(&Options::default(), path).unwrap();
        let cfs: Vec<ColumnFamilyDescriptor> = existing
            .iter()
            .map(|n| ColumnFamilyDescriptor::new(n.clone(), Options::default()))
            .collect();
        DB::open_cf_descriptors(&Options::default(), path, cfs).unwrap()
    }

    /// Creates a database of the schema-4 layout with raw RocksDB, `stamp`
    /// written if given, nothing else.
    fn create_layout(path: &Path, names: &[&str], stamp: Option<&[u8]>) {
        let mut opts = Options::default();
        opts.create_if_missing(true);
        opts.create_missing_column_families(true);
        let cfs: Vec<ColumnFamilyDescriptor> = names
            .iter()
            .map(|n| ColumnFamilyDescriptor::new(*n, Options::default()))
            .collect();
        let db = DB::open_cf_descriptors(&opts, path, cfs).unwrap();
        if let Some(stamp) = stamp {
            let cf = db.cf_handle("meta").unwrap();
            db.put_cf(&cf, b"schema_version", stamp).unwrap();
        }
    }

    /// A schema-3 (v0.4) database: the eight column families, stamp 3, and
    /// a block if `with_block`.
    fn create_v3_database(path: &Path, with_block: bool) {
        create_layout(path, &SCHEMA_4_CFS, Some(&3u32.to_be_bytes()));
        if with_block {
            let db = raw(path);
            let (hash, block) = sample_block();
            let cf = db.cf_handle("blocks").unwrap();
            db.put_cf(&cf, hash.0, parity_scale_codec::Encode::encode(&block)).unwrap();
            let cf = db.cf_handle("height_index").unwrap();
            db.put_cf(&cf, 0u64.to_be_bytes(), hash.0).unwrap();
        }
    }

    /// Creates a database with the v0.3 (schema v2) layout the way v0.3
    /// code did: the six v1 column families plus `receipts`, stamped 2.
    /// Optionally seeds one receipt through raw handles.
    fn create_v2_database(path: &Path, seed_receipt: Option<([u8; 32], Vec<u8>)>) {
        let mut names: Vec<&str> = V1_CFS.to_vec();
        names.push("receipts");
        create_layout(path, &names, Some(&2u32.to_be_bytes()));
        if let Some((task_id, bytes)) = seed_receipt {
            let db = raw(path);
            let cf = db.cf_handle("receipts").unwrap();
            db.put_cf(&cf, task_id, bytes).unwrap();
        }
    }

    type Snapshot = BTreeMap<String, Vec<(Vec<u8>, Vec<u8>)>>;

    /// Every column family of the database at `path`, with every key and
    /// value: what "logically unchanged" compares.
    fn snapshot(path: &Path) -> Snapshot {
        let names = DB::list_cf(&Options::default(), path).unwrap();
        let db = DB::open_cf_for_read_only(&Options::default(), path, &names, false).unwrap();
        names
            .iter()
            .map(|name| {
                let iter = if name == "default" {
                    db.iterator(::rocksdb::IteratorMode::Start)
                } else {
                    let cf = db.cf_handle(name).unwrap();
                    db.iterator_cf(&cf, ::rocksdb::IteratorMode::Start)
                };
                let entries = iter.map(|r| {
                    let (k, v) = r.unwrap();
                    (k.to_vec(), v.to_vec())
                });
                (name.clone(), entries.collect())
            })
            .collect()
    }

    /// Every file of `dir`, with its bytes, except RocksDB's info `LOG`
    /// files, which a read-only open may write.
    fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap())
            .filter(|e| e.file_type().unwrap().is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with("LOG"))
            .map(|name| {
                let bytes = std::fs::read(dir.join(&name)).unwrap();
                (name, bytes)
            })
            .collect()
    }

    /// `open` and `open_chain` both refuse the directory, with a message
    /// containing `needle`, and leave it logically unchanged, and every file
    /// but RocksDB's info log byte for byte.
    fn assert_refused(path: &Path, needle: &str) {
        let (keys, bytes) = (snapshot(path), files(path));
        for result in [
            RocksDbStorage::open(path).map(|_| ()),
            RocksDbStorage::open_chain(path, &identity(1)).map(|_| ()),
        ] {
            match result {
                Err(StorageError::Schema(msg)) => {
                    assert!(msg.contains(needle), "expected {needle:?} in: {msg}");
                }
                Err(other) => panic!("expected a Schema refusal ({needle}), got {other:?}"),
                Ok(()) => panic!("expected a refusal ({needle}), the directory was opened"),
            }
        }
        assert_eq!(snapshot(path), keys, "{needle}: the database changed");
        assert_eq!(files(path), bytes, "{needle}: a file changed");
    }

    #[test]
    fn rocksdb_fresh_database_is_schema_5() {
        let dir = tempfile::tempdir().unwrap();
        let store = RocksDbStorage::open(dir.path()).unwrap();
        assert_eq!(SCHEMA_VERSION_CURRENT, 5);
        assert_eq!(store.schema_version().unwrap(), Some(5));
        assert_eq!(store.chain_identity().unwrap(), None);
        assert!(!store.has_receipt(&[0u8; 32]).unwrap());
        assert!(!store.has_task(&[0u8; 32]).unwrap());
        drop(store);
        // The layout is exactly the nine column families and the default.
        let mut names = DB::list_cf(&Options::default(), dir.path()).unwrap();
        names.sort();
        let mut expected: Vec<String> = CURRENT_CFS.iter().map(ToString::to_string).collect();
        expected.push("default".to_string());
        expected.sort();
        assert_eq!(names, expected);
        // Reopening a store that holds only its stamp writes nothing.
        let before = snapshot(dir.path());
        drop(RocksDbStorage::open(dir.path()).unwrap());
        assert_eq!(snapshot(dir.path()), before);
    }

    #[test]
    fn rocksdb_chain_data_without_an_identity_is_refused() {
        type Write = Box<dyn Fn(&RocksDbStorage)>;
        let cases: Vec<(&str, Write)> = vec![
            (
                "account",
                Box::new(|s| {
                    let (addr, account) = sample_account();
                    s.put_account(&addr, &account).unwrap();
                }),
            ),
            (
                "block",
                Box::new(|s| {
                    let (hash, block) = sample_block();
                    s.put_block(&hash, &block).unwrap();
                }),
            ),
            (
                "transaction",
                Box::new(|s| {
                    let (hash, tx) = sample_transaction();
                    s.put_transaction(&hash, &tx).unwrap();
                }),
            ),
            (
                "height index and meta latest_height",
                Box::new(|s| s.put_block_height_index(0, Hash([1u8; 32])).unwrap()),
            ),
            (
                "tx seq index",
                Box::new(|s| s.put_tx_seq_index(0, &Hash([2u8; 32])).unwrap()),
            ),
            (
                "meta only",
                Box::new(|s| s.set_last_included_tx_seq(1).unwrap()),
            ),
            (
                "receipt",
                Box::new(|s| s.write_batch(vec![BatchOp::PutReceipt([3u8; 32], vec![1])]).unwrap()),
            ),
            (
                "task",
                Box::new(|s| s.write_batch(vec![BatchOp::PutTask([4u8; 32], vec![1])]).unwrap()),
            ),
            (
                "transaction location",
                Box::new(|s| {
                    s.write_batch(vec![BatchOp::PutTxLocation(Hash([5u8; 32]), 1, 0)]).unwrap();
                }),
            ),
        ];
        assert_eq!(cases.len(), 9);
        for (name, write) in &cases {
            let dir = tempfile::tempdir().unwrap();
            write(&RocksDbStorage::open(dir.path()).unwrap());
            assert_refused(dir.path(), "chain data but no chain identity");
            let _ = name;
        }
        // The default column family, which no API writes, counts too.
        let dir = tempfile::tempdir().unwrap();
        drop(RocksDbStorage::open(dir.path()).unwrap());
        raw(dir.path()).put(b"stray", b"x").unwrap();
        assert_refused(dir.path(), "chain data but no chain identity");
    }

    #[test]
    fn rocksdb_earlier_schemas_are_refused_unchanged() {
        type Make = Box<dyn Fn(&Path)>;
        let cases: Vec<(&str, Make, &str)> = vec![
            (
                "schema 1, empty",
                Box::new(|p| create_v1_database(p, false)),
                "schema 1",
            ),
            (
                "schema 1, with data",
                Box::new(|p| create_v1_database(p, true)),
                "schema 1",
            ),
            (
                "schema 2, empty",
                Box::new(|p| create_v2_database(p, None)),
                "schema 2",
            ),
            (
                "schema 2, with a receipt",
                Box::new(|p| create_v2_database(p, Some(([7u8; 32], vec![1])))),
                "schema 2",
            ),
            (
                "schema 3, stamp only",
                Box::new(|p| create_v3_database(p, false)),
                "schema 3",
            ),
            (
                "schema 3, with a block",
                Box::new(|p| create_v3_database(p, true)),
                "schema 3",
            ),
        ];
        assert_eq!(cases.len(), 6, "cases stated before they run");
        for (name, make, needle) in &cases {
            let dir = tempfile::tempdir().unwrap();
            make(dir.path());
            assert_refused(dir.path(), needle);
            // Neither stamped nor given a column family.
            let after = snapshot(dir.path());
            let stamp = after["meta"].iter().find(|(k, _)| k == b"schema_version");
            match *needle {
                "schema 1" => assert!(stamp.is_none(), "{name}"),
                _ => assert_ne!(
                    stamp.unwrap().1,
                    SCHEMA_VERSION_CURRENT.to_be_bytes().to_vec(),
                    "{name}"
                ),
            }
            if *needle != "schema 3" {
                assert!(
                    !after.contains_key("tasks"),
                    "{name}: a column family was added"
                );
            }
            assert!(
                matches!(RocksDbStorage::open(dir.path()), Err(StorageError::Schema(m)) if m.contains("not migrated")),
                "{name}"
            );
        }
    }

    /// What a refused open leaves on disk. Every file but RocksDB's info logs
    /// is byte for byte the same (asserted in every refusal test); this test
    /// records, without asserting, what happens to the info logs, which
    /// RocksDB may write even on a read-only open.
    #[test]
    fn rocksdb_refusal_changes_at_most_the_info_logs() {
        let dir = tempfile::tempdir().unwrap();
        create_v3_database(dir.path(), true);
        let logs = |dir: &Path| -> BTreeMap<String, u64> {
            std::fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap())
                .filter(|e| e.file_name().to_string_lossy().starts_with("LOG"))
                .map(|e| {
                    (
                        e.file_name().to_string_lossy().into_owned(),
                        e.metadata().unwrap().len(),
                    )
                })
                .collect()
        };
        let (before, bytes) = (logs(dir.path()), files(dir.path()));
        assert!(RocksDbStorage::open(dir.path()).is_err());
        let after = logs(dir.path());
        assert_eq!(files(dir.path()), bytes);
        println!("REFUSAL-LOGS before {before:?} after {after:?}");
    }

    #[test]
    fn rocksdb_newer_or_malformed_stamps_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        create_layout(dir.path(), &CURRENT_CFS, Some(&6u32.to_be_bytes()));
        assert_refused(dir.path(), "schema 6 is newer than supported version 5");

        let dir = tempfile::tempdir().unwrap();
        create_layout(dir.path(), &CURRENT_CFS, Some(&[0, 0, 5]));
        assert_refused(dir.path(), "malformed schema_version");
    }

    #[test]
    fn rocksdb_unknown_or_missing_column_families_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut names = CURRENT_CFS.to_vec();
        names.push("future_cf");
        create_layout(dir.path(), &names, Some(&5u32.to_be_bytes()));
        assert_refused(dir.path(), "unknown column family 'future_cf'");

        // Stamp 5 without `tasks`.
        let dir = tempfile::tempdir().unwrap();
        let names: Vec<&str> = CURRENT_CFS.iter().copied().filter(|n| *n != "tasks").collect();
        create_layout(dir.path(), &names, Some(&5u32.to_be_bytes()));
        assert_refused(dir.path(), "missing column family 'tasks'");

        // No meta at all.
        let dir = tempfile::tempdir().unwrap();
        create_layout(dir.path(), &["accounts", "blocks"], None);
        assert_refused(dir.path(), "missing column family 'meta'");
    }

    #[test]
    fn rocksdb_files_that_are_not_a_database_are_refused_unchanged() {
        // Any other file.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"keep me").unwrap();
        let before = files(dir.path());
        for result in [
            RocksDbStorage::open(dir.path()).map(|_| ()),
            RocksDbStorage::open_chain(dir.path(), &identity(1)).map(|_| ()),
        ] {
            assert!(
                matches!(result, Err(StorageError::Schema(m)) if m.contains("no database")),
                "a directory of other files must be refused"
            );
        }
        assert_eq!(files(dir.path()), before);

        // Crash point 1: interrupted before the database existed. RocksDB
        // writes CURRENT last; without it the files are no database yet.
        let dir = tempfile::tempdir().unwrap();
        create_layout(dir.path(), &CURRENT_CFS, None);
        std::fs::remove_file(dir.path().join("CURRENT")).unwrap();
        let before = files(dir.path());
        assert!(matches!(
            RocksDbStorage::open(dir.path()),
            Err(StorageError::Schema(m)) if m.contains("no database")
        ));
        assert_eq!(files(dir.path()), before, "nothing reinitialized");
    }

    #[test]
    fn rocksdb_identity_is_checked_on_reopen() {
        let dir = tempfile::tempdir().unwrap();
        {
            let (store, opened) = RocksDbStorage::open_chain(dir.path(), &identity(1)).unwrap();
            assert_eq!(opened, Opened::Created);
            write_genesis(&store, 1);
            assert_eq!(store.chain_identity().unwrap(), Some(identity(1)));
        }
        let (store, opened) = RocksDbStorage::open_chain(dir.path(), &identity(1)).unwrap();
        assert_eq!(opened, Opened::Reopened);
        assert_eq!(store.chain_identity().unwrap(), Some(identity(1)));
        drop(store);

        // Another chain id, and the same chain id with another genesis hash.
        let other_chain = identity(2);
        let other_genesis = ChainIdentity {
            genesis_hash: Hash([0xEE; 32]),
            ..identity(1)
        };
        for other in [other_chain, other_genesis] {
            let (keys, bytes) = (snapshot(dir.path()), files(dir.path()));
            match RocksDbStorage::open_chain(dir.path(), &other) {
                Err(StorageError::Schema(msg)) => {
                    assert!(msg.contains("belongs to chain"), "{msg}");
                }
                Err(e) => panic!("expected a refusal, got {e:?}"),
                Ok(_) => panic!("another chain's directory was opened"),
            }
            assert_eq!(snapshot(dir.path()), keys);
            assert_eq!(files(dir.path()), bytes);
        }
        // Plain `open` does not choose a chain: it opens it.
        assert_eq!(
            RocksDbStorage::open(dir.path()).unwrap().chain_identity().unwrap(),
            Some(identity(1))
        );
    }

    #[test]
    fn rocksdb_partial_malformed_or_inconsistent_identities_are_refused() {
        type Damage = Box<dyn Fn(&DB)>;
        let cases: Vec<(&str, Damage, &str)> = vec![
            (
                "chain_id only",
                Box::new(|db| {
                    db.delete_cf(&db.cf_handle("meta").unwrap(), b"genesis_hash").unwrap()
                }),
                "partial",
            ),
            (
                "genesis_hash only",
                Box::new(|db| db.delete_cf(&db.cf_handle("meta").unwrap(), b"chain_id").unwrap()),
                "partial",
            ),
            (
                "chain_id of 31 bytes",
                Box::new(|db| {
                    db.put_cf(&db.cf_handle("meta").unwrap(), b"chain_id", [1u8; 31]).unwrap()
                }),
                "not 32 bytes",
            ),
            (
                "genesis_hash of 33 bytes",
                Box::new(|db| {
                    db.put_cf(&db.cf_handle("meta").unwrap(), b"genesis_hash", [1u8; 33]).unwrap();
                }),
                "not 32 bytes",
            ),
            (
                "genesis_hash not the indexed block 0",
                Box::new(|db| {
                    db.put_cf(
                        &db.cf_handle("height_index").unwrap(),
                        0u64.to_be_bytes(),
                        [9u8; 32],
                    )
                    .unwrap();
                }),
                "not this database's block 0",
            ),
            (
                "block 0 missing",
                Box::new(|db| {
                    db.delete_cf(&db.cf_handle("blocks").unwrap(), identity(1).genesis_hash.0)
                        .unwrap();
                }),
                "not this database's block 0",
            ),
        ];
        assert_eq!(cases.len(), 6, "cases stated before they run");
        for (name, damage, needle) in &cases {
            let dir = tempfile::tempdir().unwrap();
            write_genesis(&RocksDbStorage::open(dir.path()).unwrap(), 1);
            damage(&raw(dir.path()));
            assert_refused(dir.path(), needle);
            let _ = name;
        }
    }

    #[test]
    fn rocksdb_identity_and_genesis_are_one_atomic_batch() {
        let dir = tempfile::tempdir().unwrap();
        let store = RocksDbStorage::open(dir.path()).unwrap();
        write_genesis(&store, 1);
        assert_eq!(store.chain_identity().unwrap(), Some(identity(1)));
        assert!(store.get_block(&identity(1).genesis_hash).unwrap().is_some());

        // A second genesis batch of another chain is refused whole: its
        // block, account and identity are all absent afterwards.
        let before = snapshot(dir.path());
        drop(store);
        let store = RocksDbStorage::open(dir.path()).unwrap();
        assert!(matches!(
            store.write_batch_with(genesis_ops(2), Durability::Synced),
            Err(StorageError::Schema(m)) if m.contains("refusing to record chain")
        ));
        assert!(store.get_block(&identity(2).genesis_hash).unwrap().is_none());
        assert_eq!(store.chain_identity().unwrap(), Some(identity(1)));
        drop(store);
        assert_eq!(snapshot(dir.path()), before);
        // Writing the same identity again is allowed and changes nothing.
        let store = RocksDbStorage::open(dir.path()).unwrap();
        store.write_batch(vec![BatchOp::PutChainIdentity(identity(1))]).unwrap();
        drop(store);
        assert_eq!(snapshot(dir.path()), before);
    }

    #[test]
    fn rocksdb_interrupted_creation_resumes_only_when_empty() {
        // Crash points 2 and 3: every column family, no stamp, nothing else.
        let dir = tempfile::tempdir().unwrap();
        create_layout(dir.path(), &CURRENT_CFS, None);
        let (store, opened) = RocksDbStorage::open_chain(dir.path(), &identity(1)).unwrap();
        assert_eq!(opened, Opened::Resumed);
        assert_eq!(store.schema_version().unwrap(), Some(5));
        write_genesis(&store, 1);
        drop(store);
        assert_eq!(
            RocksDbStorage::open_chain(dir.path(), &identity(1)).unwrap().1,
            Opened::Reopened
        );

        // Crash point 4: stamp 5, nothing else.
        let dir = tempfile::tempdir().unwrap();
        create_layout(dir.path(), &CURRENT_CFS, Some(&5u32.to_be_bytes()));
        let (_, opened) = RocksDbStorage::open_chain(dir.path(), &identity(1)).unwrap();
        assert_eq!(opened, Opened::Resumed);

        // During column-family creation: some column families, no stamp. It
        // cannot be told from an empty v0.2 database, so it is refused.
        let dir = tempfile::tempdir().unwrap();
        create_layout(dir.path(), &V1_CFS, None);
        assert_refused(dir.path(), "schema 1");

        // No stamp with any data is not an interrupted creation.
        let dir = tempfile::tempdir().unwrap();
        create_layout(dir.path(), &CURRENT_CFS, None);
        let db = raw(dir.path());
        db.put_cf(&db.cf_handle("accounts").unwrap(), b"a", b"b").unwrap();
        drop(db);
        assert_refused(dir.path(), "schema 1");
    }

    #[test]
    fn rocksdb_one_store_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let (first, _) = RocksDbStorage::open_chain(dir.path(), &identity(1)).unwrap();
        // While it is open, nothing else opens the directory, whatever chain.
        for chain in [1, 2] {
            assert!(RocksDbStorage::open_chain(dir.path(), &identity(chain)).is_err());
        }
        write_genesis(&first, 1);
        drop(first);
        // Two starts at once on a new directory, for two chains: at most one
        // opens it, and the directory ends up with exactly one identity.
        for _ in 0..10 {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().to_path_buf();
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
            let starts: Vec<_> = [1u8, 2]
                .into_iter()
                .map(|n| {
                    let (path, barrier) = (path.clone(), barrier.clone());
                    std::thread::spawn(move || {
                        barrier.wait();
                        let (store, _) = RocksDbStorage::open_chain(&path, &identity(n)).ok()?;
                        store.write_batch_with(genesis_ops(n), Durability::Synced).ok()?;
                        Some(n)
                    })
                })
                .collect();
            let won: Vec<u8> = starts.into_iter().filter_map(|t| t.join().unwrap()).collect();
            assert!(
                won.len() <= 1,
                "two starts initialized one directory: {won:?}"
            );
            if let [n] = won[..] {
                let store = RocksDbStorage::open_chain(&path, &identity(n)).unwrap().0;
                assert_eq!(store.chain_identity().unwrap(), Some(identity(n)));
            }
        }
    }

    #[test]
    fn rocksdb_a_directory_changed_while_opening_is_refused() {
        // Between the read-only decision and the lock, another start records
        // a chain in a directory that held only the stamp. The decision under
        // the lock sees it and refuses, whichever chain is expected: without
        // that second decision, the open would report a resumed creation.
        for chain in [1, 2] {
            let dir = tempfile::tempdir().unwrap();
            drop(RocksDbStorage::open(dir.path()).unwrap());
            crate::rocksdb::BETWEEN_INSPECT_AND_OPEN.with(|h| {
                *h.borrow_mut() = Some(Box::new(|p: &Path| {
                    let (other, _) = RocksDbStorage::open_chain(p, &identity(1)).unwrap();
                    write_genesis(&other, 1);
                }));
            });
            let err = RocksDbStorage::open_chain(dir.path(), &identity(chain))
                .err()
                .expect("a directory that changed while opening was accepted")
                .to_string();
            assert!(err.contains("changed while it was being opened"), "{err}");
            assert!(
                crate::rocksdb::BETWEEN_INSPECT_AND_OPEN.with(|h| h.borrow().is_none()),
                "the change ran"
            );
            // Left as the other start wrote it.
            let store = RocksDbStorage::open_chain(dir.path(), &identity(1)).unwrap().0;
            assert_eq!(store.chain_identity().unwrap(), Some(identity(1)));
        }
    }

    #[test]
    fn rocksdb_synced_writes_sync_the_log_and_buffered_writes_do_not() {
        let dir = tempfile::tempdir().unwrap();
        let store = RocksDbStorage::open_with_statistics(dir.path()).unwrap();
        let base = store.wal_syncs();
        for i in 0..5u8 {
            store.write_batch(vec![BatchOp::PutTask([i; 32], vec![i])]).unwrap();
        }
        assert_eq!(store.wal_syncs(), base, "a buffered write synced the log");
        for i in 0..5u8 {
            store
                .write_batch_with(vec![BatchOp::PutTask([i; 32], vec![i])], Durability::Synced)
                .unwrap();
        }
        assert_eq!(
            store.wal_syncs(),
            base + 5,
            "each synced write syncs the log once"
        );
        // The plain write_batch is the buffered one.
        store
            .write_batch_with(
                vec![BatchOp::PutTask([9; 32], vec![9])],
                Durability::Buffered,
            )
            .unwrap();
        assert_eq!(store.wal_syncs(), base + 5);
    }

    #[test]
    fn memory_and_rocksdb_agree_on_identity() {
        let dir = tempfile::tempdir().unwrap();
        let rocks = RocksDbStorage::open(dir.path()).unwrap();
        let memory = InMemoryStorage::new();
        for store in [&rocks as &dyn Storage, &memory] {
            assert_eq!(store.chain_identity().unwrap(), None);
            write_genesis(store, 1);
            assert_eq!(store.chain_identity().unwrap(), Some(identity(1)));
            assert!(matches!(
                store.write_batch(genesis_ops(2)),
                Err(StorageError::Schema(m)) if m.contains("refusing to record chain")
            ));
            assert!(store.get_block(&identity(2).genesis_hash).unwrap().is_none());
            store.write_batch(vec![BatchOp::PutChainIdentity(identity(1))]).unwrap();
            assert_eq!(store.chain_identity().unwrap(), Some(identity(1)));
        }
    }

    // ── Schema 5 and existing directories (RFC 0007 §6, M1) ─────────────

    /// A schema-4 directory as the schema-4 binary left it: its nine column
    /// families, stamp 4, the identity, block 0 and its height index; with
    /// `history`, also block 1 holding one transaction, with its sequence.
    fn create_v4_database(path: &Path, history: bool) {
        use parity_scale_codec::Encode;
        create_layout(path, &SCHEMA_4_CFS, Some(&4u32.to_be_bytes()));
        let db = raw(path);
        let id = identity(1);
        let (_, mut block0) = sample_block();
        block0.header.height = 0;
        let cf = |name: &str| db.cf_handle(name).unwrap();
        db.put_cf(&cf("meta"), b"chain_id", id.chain_id.0).unwrap();
        db.put_cf(&cf("meta"), b"genesis_hash", id.genesis_hash.0).unwrap();
        db.put_cf(&cf("blocks"), id.genesis_hash.0, block0.encode()).unwrap();
        db.put_cf(&cf("height_index"), 0u64.to_be_bytes(), id.genesis_hash.0).unwrap();
        if history {
            let (hash, block) = sample_block();
            let (tx_hash, tx) = sample_transaction();
            db.put_cf(&cf("blocks"), hash.0, block.encode()).unwrap();
            db.put_cf(&cf("height_index"), 1u64.to_be_bytes(), hash.0).unwrap();
            db.put_cf(&cf("meta"), b"latest_height", 1u64.to_be_bytes()).unwrap();
            db.put_cf(&cf("transactions"), tx_hash.0, tx.encode()).unwrap();
            db.put_cf(&cf("tx_seq_index"), 1u64.to_be_bytes(), tx_hash.0).unwrap();
            db.put_cf(&cf("meta"), b"tx_seq", 1u64.to_be_bytes()).unwrap();
            db.put_cf(&cf("meta"), b"last_included_tx_seq", 1u64.to_be_bytes()).unwrap();
        }
    }

    /// The directory still has the schema-4 layout: no `tx_locations` column
    /// family was added, and its stamp is what it was.
    fn assert_still_schema_4(path: &Path, stamp: Option<u32>, case: &str) {
        let after = snapshot(path);
        assert!(
            !after.contains_key("tx_locations"),
            "{case}: a column family was added"
        );
        assert_eq!(after.len(), SCHEMA_4_CFS.len() + 1, "{case}");
        let stored = after["meta"]
            .iter()
            .find(|(k, _)| k == b"schema_version")
            .map(|(_, v)| v.clone());
        assert_eq!(stored, stamp.map(|s| s.to_be_bytes().to_vec()), "{case}");
    }

    #[test]
    fn schema_4_directories_are_refused_unchanged() {
        // T-M1: stamp 4, with and without history. Refused by open and by
        // open_chain, with a message naming schema 5 and RFC 0007; keys,
        // column families and files unchanged.
        let cases = [
            ("stamp 4, genesis only", false),
            ("stamp 4, with history", true),
        ];
        assert_eq!(cases.len(), 2, "cases stated before they run");
        for (case, history) in cases {
            let dir = tempfile::tempdir().unwrap();
            create_v4_database(dir.path(), history);
            assert_refused(
                dir.path(),
                "storage schema 4: written by an earlier version. This binary writes storage \
                 schema 5 (RFC 0007)",
            );
            assert_still_schema_4(dir.path(), Some(4), case);
        }
        // Stamp 4 and nothing else: an interrupted schema-4 creation after
        // its stamp is refused too, never resumed as schema 5.
        let dir = tempfile::tempdir().unwrap();
        create_layout(dir.path(), &SCHEMA_4_CFS, Some(&4u32.to_be_bytes()));
        assert_refused(
            dir.path(),
            "storage schema 4: written by an earlier version",
        );
        assert_still_schema_4(dir.path(), Some(4), "stamp 4, nothing else");
    }

    #[test]
    fn an_interrupted_schema_4_creation_is_refused_unchanged() {
        // T-M2: the nine schema-4 column families, no stamp. Never taken for
        // an interrupted schema-5 creation, whether empty or not.
        type Seed = Box<dyn Fn(&Path)>;
        let cases: Vec<(&str, Seed)> = vec![
            ("empty", Box::new(|_| {})),
            (
                "with an account",
                Box::new(|p| {
                    let db = raw(p);
                    db.put_cf(&db.cf_handle("accounts").unwrap(), b"a", b"b").unwrap();
                }),
            ),
        ];
        assert_eq!(cases.len(), 2, "cases stated before they run");
        for (case, seed) in &cases {
            let dir = tempfile::tempdir().unwrap();
            create_layout(dir.path(), &SCHEMA_4_CFS, None);
            seed(dir.path());
            assert_refused(
                dir.path(),
                "the column families of storage schema 4 and no schema_version: a creation by \
                 an earlier binary, interrupted before its stamp. This binary writes storage \
                 schema 5 (RFC 0007)",
            );
            assert_still_schema_4(dir.path(), None, case);
        }
    }

    #[test]
    fn a_schema_5_stamp_without_tx_locations_is_refused() {
        // T-M3: the stamp of schema 5 does not make a schema-4 layout one.
        let dir = tempfile::tempdir().unwrap();
        create_layout(dir.path(), &SCHEMA_4_CFS, Some(&5u32.to_be_bytes()));
        assert_refused(
            dir.path(),
            "missing column family 'tx_locations' in a schema-5 database",
        );
        assert_still_schema_4(dir.path(), Some(5), "stamp 5 without tx_locations");
    }

    // ── Transaction locations (RFC 0007 §3, storage schema 5) ────────────

    /// The three location values the suites write, with their hashes.
    const LOCATIONS: [(Hash, u64, u32); 3] = [
        (Hash([0x31; 32]), 0, 0),
        (Hash([0x32; 32]), 7, 3),
        (Hash([0x33; 32]), u64::MAX, u32::MAX),
    ];

    #[test]
    fn tx_location_encoding_is_height_then_position_big_endian() {
        let bytes = crate::storage::encode_tx_location(0x0102_0304_0506_0708, 0x090A_0B0C);
        assert_eq!(bytes, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
        assert_eq!(
            crate::storage::decode_tx_location(&bytes).unwrap(),
            (0x0102_0304_0506_0708, 0x090A_0B0C)
        );
        for (_, height, position) in LOCATIONS {
            let bytes = crate::storage::encode_tx_location(height, position);
            assert_eq!(
                crate::storage::decode_tx_location(&bytes).unwrap(),
                (height, position)
            );
        }
        // Every other length is corrupt, never a panic and never absent.
        let lengths = [0usize, 1, 8, 11, 13, 32];
        for len in lengths {
            assert!(
                matches!(
                    crate::storage::decode_tx_location(&vec![0u8; len]),
                    Err(StorageError::Serialization)
                ),
                "a {len}-byte location must be refused"
            );
        }
    }

    /// Writes, reads and leaves alone transaction locations through the
    /// trait, the same on every store.
    fn tx_location_suite(store: &dyn Storage) {
        for (hash, _, _) in LOCATIONS {
            assert_eq!(store.get_tx_location(&hash).unwrap(), None);
        }
        // Written only by a batch, together with other operations.
        let (addr, account) = sample_account();
        let mut ops: Vec<BatchOp> = LOCATIONS
            .iter()
            .map(|(hash, height, position)| BatchOp::PutTxLocation(*hash, *height, *position))
            .collect();
        ops.push(BatchOp::PutAccount(addr, account.clone()));
        store.write_batch(ops).unwrap();
        for (hash, height, position) in LOCATIONS {
            assert_eq!(
                store.get_tx_location(&hash).unwrap(),
                Some((height, position))
            );
        }
        assert_eq!(store.get_account(&addr).unwrap(), Some(account));
        // Another key is still absent; locations share nothing with the
        // transactions or the sequence index.
        assert_eq!(store.get_tx_location(&Hash([0x34; 32])).unwrap(), None);
        assert!(store.get_transaction(&LOCATIONS[1].0).unwrap().is_none());
        assert_eq!(store.get_last_included_tx_seq().unwrap(), 0);
    }

    #[test]
    fn memory_tx_locations() {
        tx_location_suite(&InMemoryStorage::new());
    }

    #[test]
    fn rocksdb_tx_locations_survive_a_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let store = RocksDbStorage::open(dir.path()).unwrap();
        write_genesis(&store, 1);
        tx_location_suite(&store);
        drop(store);
        let reopened = RocksDbStorage::open(dir.path()).unwrap();
        for (hash, height, position) in LOCATIONS {
            assert_eq!(
                reopened.get_tx_location(&hash).unwrap(),
                Some((height, position))
            );
        }
        drop(reopened);
        // Stored as exactly 32 key bytes and 12 value bytes.
        let entries = &snapshot(dir.path())["tx_locations"];
        assert_eq!(entries.len(), LOCATIONS.len());
        for (hash, height, position) in LOCATIONS {
            let value = crate::storage::encode_tx_location(height, position).to_vec();
            assert!(entries.contains(&(hash.0.to_vec(), value)));
        }
    }

    #[test]
    fn both_stores_hold_byte_identical_locations_for_the_same_batches() {
        // The test diagnostics (D3) read the whole index raw. The same
        // batches give the same keys and values on both stores, and the
        // stored bytes of a block are its encoding (D5).
        use parity_scale_codec::Encode;
        let dir = tempfile::tempdir().unwrap();
        let rocks = RocksDbStorage::open(dir.path()).unwrap();
        let memory = InMemoryStorage::new();
        let (hash, block) = sample_block();
        for store in [&rocks as &dyn Storage, &memory] {
            write_genesis(store, 1);
            store
                .write_batch(
                    LOCATIONS
                        .iter()
                        .map(|(hash, height, position)| {
                            BatchOp::PutTxLocation(*hash, *height, *position)
                        })
                        .chain([BatchOp::PutBlock(hash, block.clone())])
                        .collect(),
                )
                .unwrap();
        }
        let entries = memory.tx_location_entries().unwrap();
        assert_eq!(entries.len(), LOCATIONS.len());
        assert_eq!(rocks.tx_location_entries().unwrap(), entries);
        for (h, height, position) in LOCATIONS {
            assert_eq!(
                entries[&h.0.to_vec()],
                crate::storage::encode_tx_location(height, position).to_vec()
            );
        }
        for store_bytes in [
            memory.raw_block_bytes(&hash).unwrap(),
            rocks.raw_block_bytes(&hash).unwrap(),
        ] {
            assert_eq!(store_bytes, Some(block.encode()));
        }
        assert_eq!(memory.raw_block_bytes(&Hash([0xEE; 32])).unwrap(), None);
    }

    #[test]
    fn a_malformed_tx_location_is_an_error_on_both_stores() {
        let hash = Hash([0x41; 32]);
        let lengths = [11usize, 13];
        let memory = InMemoryStorage::new();
        let dir = tempfile::tempdir().unwrap();
        write_genesis(&RocksDbStorage::open(dir.path()).unwrap(), 1);
        for len in lengths {
            memory.put_raw("tx_locations", &hash.0, &vec![7u8; len]);
            assert!(
                matches!(
                    memory.get_tx_location(&hash),
                    Err(StorageError::Serialization)
                ),
                "memory, {len} bytes"
            );
            {
                let db = raw(dir.path());
                db.put_cf(
                    &db.cf_handle("tx_locations").unwrap(),
                    hash.0,
                    vec![7u8; len],
                )
                .unwrap();
            }
            let rocks = RocksDbStorage::open(dir.path()).unwrap();
            assert!(
                matches!(
                    rocks.get_tx_location(&hash),
                    Err(StorageError::Serialization)
                ),
                "rocksdb, {len} bytes"
            );
        }
    }

    #[test]
    fn a_failed_batch_writes_no_tx_location() {
        // The memory store takes every lock before applying anything; a
        // poisoned lock fails the batch first. A refused chain identity
        // fails it on both stores before anything is written.
        let dir = tempfile::tempdir().unwrap();
        let rocks = RocksDbStorage::open(dir.path()).unwrap();
        let memory = InMemoryStorage::new();
        for store in [&rocks as &dyn Storage, &memory] {
            write_genesis(store, 1);
            let hash = Hash([0x51; 32]);
            let mut ops = genesis_ops(2);
            ops.push(BatchOp::PutTxLocation(hash, 1, 0));
            assert!(matches!(
                store.write_batch(ops),
                Err(StorageError::Schema(m)) if m.contains("refusing to record chain")
            ));
            assert_eq!(store.get_tx_location(&hash).unwrap(), None);
        }
    }

    // ── Corruption-safe readers (RFC 0007 §4.2; EXP-4B1 D4) ──────────────

    /// A memory store and a RocksDB store, each holding test chain 1's
    /// genesis, then `value` written raw under `key` in `family`.
    fn corrupted(
        family: &str,
        key: &[u8],
        value: &[u8],
    ) -> (InMemoryStorage, RocksDbStorage, tempfile::TempDir) {
        let memory = InMemoryStorage::new();
        write_genesis(&memory, 1);
        memory.put_raw(family, key, value);
        let dir = tempfile::tempdir().unwrap();
        write_genesis(&RocksDbStorage::open(dir.path()).unwrap(), 1);
        {
            let db = raw(dir.path());
            db.put_cf(&db.cf_handle(family).unwrap(), key, value).unwrap();
        }
        let rocks = RocksDbStorage::open(dir.path()).unwrap();
        (memory, rocks, dir)
    }

    type Read = Box<dyn Fn(&dyn Storage) -> Result<(), StorageError>>;

    #[test]
    fn malformed_stored_values_are_errors_not_panics() {
        let h = Hash([0x61; 32]);
        let cases: Vec<(&str, &[u8], Vec<u8>, Read)> = vec![
            (
                "meta",
                b"latest_height",
                vec![1; 7],
                Box::new(|s| s.get_latest_height().map(drop)),
            ),
            (
                "meta",
                b"latest_height",
                vec![1; 9],
                Box::new(|s| s.get_latest_height().map(drop)),
            ),
            (
                "meta",
                b"latest_height",
                vec![1; 9],
                Box::new(move |s| s.put_block_height_index(5, h)),
            ),
            (
                "meta",
                b"tx_seq",
                vec![1; 7],
                Box::new(|s| s.next_tx_seq().map(drop)),
            ),
            (
                "meta",
                b"last_included_tx_seq",
                vec![1; 9],
                Box::new(|s| s.get_last_included_tx_seq().map(drop)),
            ),
            (
                "height_index",
                &[0, 0, 0, 0, 0, 0, 0, 1],
                vec![1; 31],
                Box::new(|s| s.get_block_by_height(1).map(drop)),
            ),
            (
                "height_index",
                &[0, 0, 0, 0, 0, 0, 0, 1],
                vec![1; 33],
                Box::new(|s| s.get_block_by_height(1).map(drop)),
            ),
            (
                "tx_seq_index",
                &[0, 0, 0, 0, 0, 0, 0, 1],
                vec![1; 31],
                Box::new(|s| s.get_tx_hash_by_seq(1).map(drop)),
            ),
            (
                "tx_seq_index",
                &[0, 0, 0, 0, 0, 0, 0, 1],
                vec![1; 33],
                Box::new(|s| s.get_tx_hash_by_seq(1).map(drop)),
            ),
            (
                "tx_locations",
                &[0x61; 32],
                vec![1; 11],
                Box::new(move |s| s.get_tx_location(&h).map(drop)),
            ),
            (
                "tx_locations",
                &[0x61; 32],
                vec![1; 13],
                Box::new(move |s| s.get_tx_location(&h).map(drop)),
            ),
        ];
        assert_eq!(cases.len(), 11, "cases stated before they run");
        for (family, key, value, read) in &cases {
            let (memory, rocks, _dir) = corrupted(family, key, value);
            for (store, name) in [(&memory as &dyn Storage, "memory"), (&rocks, "rocksdb")] {
                assert!(
                    matches!(read(store), Err(StorageError::Serialization)),
                    "{name}: {family}/{key:?} of {} bytes",
                    value.len()
                );
            }
        }
    }

    #[test]
    fn a_batch_over_a_malformed_latest_height_writes_nothing() {
        // The commit path reads latest_height before writing: a malformed
        // value fails the whole batch, block and location included.
        let (memory, rocks, _dir) = corrupted("meta", b"latest_height", &[1; 9]);
        let (hash, block) = sample_block();
        let tx = Hash([0x62; 32]);
        for (store, name) in [(&memory as &dyn Storage, "memory"), (&rocks, "rocksdb")] {
            let result = store.write_batch(vec![
                BatchOp::PutBlock(hash, block.clone()),
                BatchOp::PutBlockHeightIndex(1, hash),
                BatchOp::PutTxLocation(tx, 1, 0),
            ]);
            assert!(matches!(result, Err(StorageError::Serialization)), "{name}");
            assert!(store.get_block(&hash).unwrap().is_none(), "{name}");
            assert_eq!(store.get_tx_location(&tx).unwrap(), None, "{name}");
        }
    }

    #[test]
    fn absent_counters_are_zero_and_malformed_ones_are_errors() {
        // R-1: after the genesis, latest_height is absent (block 0 does not
        // raise it), and absent means height 0. Present with any length but
        // 8, even empty, is corruption, never 0.
        let dir = tempfile::tempdir().unwrap();
        let rocks = RocksDbStorage::open(dir.path()).unwrap();
        let memory = InMemoryStorage::new();
        for store in [&rocks as &dyn Storage, &memory] {
            write_genesis(store, 1);
            assert_eq!(store.get_latest_height().unwrap(), 0);
            assert_eq!(store.get_last_included_tx_seq().unwrap(), 0);
            assert_eq!(store.get_tx_hash_by_seq(1).unwrap(), None);
            assert!(store.get_block_by_height(1).unwrap().is_none());
            assert!(store.get_block_by_height(0).unwrap().is_some());
        }
        drop(rocks);
        let meta = &snapshot(dir.path())["meta"];
        let keys: Vec<&[u8]> = meta.iter().map(|(k, _)| k.as_slice()).collect();
        assert!(!keys.contains(&b"latest_height".as_slice()), "{keys:?}");
        assert!(
            !keys.contains(&b"last_included_tx_seq".as_slice()),
            "{keys:?}"
        );
        for len in [0usize, 1, 7, 9] {
            let (memory, rocks, _dir) = corrupted("meta", b"latest_height", &vec![0; len]);
            for store in [&memory as &dyn Storage, &rocks] {
                assert!(
                    matches!(store.get_latest_height(), Err(StorageError::Serialization)),
                    "{len} bytes"
                );
            }
        }
    }

    #[test]
    fn a_database_failure_is_not_a_malformed_value() {
        // The memory store reports a poisoned lock as a database failure.
        let store = InMemoryStorage::new();
        write_genesis(&store, 1);
        std::thread::scope(|s| {
            let poison = s.spawn(|| {
                let _guard = store.meta_for_poisoning().write().unwrap();
                panic!("poison the meta lock");
            });
            assert!(poison.join().is_err());
        });
        assert!(matches!(
            store.get_latest_height(),
            Err(StorageError::Database)
        ));
        assert!(matches!(
            store.get_last_included_tx_seq(),
            Err(StorageError::Database)
        ));
    }

    #[test]
    fn a_location_rocksdb_cannot_read_is_a_database_failure() {
        // The fourth outcome of a location read (RFC 0007 §4.2, read
        // outcomes), beside absent, valid and malformed: the index's own
        // file is damaged, so its checksum fails and RocksDB returns an error.
        let dir = tempfile::tempdir().unwrap();
        let (hash, height, position) = LOCATIONS[1];
        {
            let store = RocksDbStorage::open(dir.path()).unwrap();
            write_genesis(&store, 1);
            store.write_batch(vec![BatchOp::PutTxLocation(hash, height, position)]).unwrap();
        }
        let file = {
            let db = raw(dir.path());
            db.flush_cf(&db.cf_handle("tx_locations").unwrap()).unwrap();
            let files: Vec<String> = db
                .live_files()
                .unwrap()
                .into_iter()
                .filter(|f| f.column_family_name == "tx_locations")
                .map(|f| f.name)
                .collect();
            assert_eq!(files.len(), 1, "{files:?}");
            dir.path().join(files[0].trim_start_matches('/'))
        };
        {
            let store = RocksDbStorage::open(dir.path()).unwrap();
            assert_eq!(
                store.get_tx_location(&hash).unwrap(),
                Some((height, position))
            );
        }
        // The first data block starts the file.
        let mut bytes = std::fs::read(&file).unwrap();
        bytes[8] ^= 0xFF;
        std::fs::write(&file, bytes).unwrap();
        let store = RocksDbStorage::open(dir.path()).unwrap();
        assert!(matches!(
            store.get_tx_location(&hash),
            Err(StorageError::Database)
        ));
        assert_eq!(store.get_latest_height().unwrap(), 0);
    }

    // ── The raw stored-block read (RFC 0007 §4.2, steps 4 and 5; EXP-4B2) ─

    #[test]
    fn a_stored_block_is_its_index_hash_and_its_exact_bytes() {
        use parity_scale_codec::Encode;
        let memory = InMemoryStorage::new();
        let dir = tempfile::tempdir().unwrap();
        let rocks = RocksDbStorage::open(dir.path()).unwrap();
        // The hash it is stored under is not the hash of its bytes: what is
        // returned is the stored one, never one computed from the block.
        let (hash, block) = sample_block();
        for store in [&memory as &dyn Storage, &rocks] {
            write_genesis(store, 1);
            assert_eq!(store.get_stored_block(1).unwrap(), None, "no index entry");
            store.write_batch(vec![BatchOp::PutBlockHeightIndex(1, hash)]).unwrap();
            assert_eq!(
                store.get_stored_block(1).unwrap(),
                Some(StoredBlock { hash, bytes: None }),
                "an index entry without its block"
            );
            store.write_batch(vec![BatchOp::PutBlock(hash, block.clone())]).unwrap();
            assert_eq!(
                store.get_stored_block(1).unwrap(),
                Some(StoredBlock {
                    hash,
                    bytes: Some(block.encode())
                })
            );
            assert_eq!(store.get_stored_block(2).unwrap(), None);
        }
    }

    #[test]
    fn a_stored_block_is_returned_undecoded() {
        // Bytes that are no block are the caller's to judge.
        let hash = Hash([5u8; 32]);
        for bytes in [vec![], vec![0xFF; 3]] {
            let (memory, rocks, _dir) = corrupted("blocks", &hash.0, &bytes);
            for store in [&memory as &dyn Storage, &rocks] {
                store.write_batch(vec![BatchOp::PutBlockHeightIndex(1, hash)]).unwrap();
                let stored = store.get_stored_block(1).unwrap().unwrap();
                assert_eq!(stored.bytes.as_deref(), Some(bytes.as_slice()));
            }
        }
    }

    #[test]
    fn a_malformed_height_index_is_an_error_of_the_stored_block_read() {
        for len in [0usize, 31, 33] {
            let (memory, rocks, _dir) =
                corrupted("height_index", &1u64.to_be_bytes(), &vec![7; len]);
            for store in [&memory as &dyn Storage, &rocks] {
                assert!(
                    matches!(store.get_stored_block(1), Err(StorageError::Serialization)),
                    "{len} bytes"
                );
            }
        }
    }

    #[test]
    fn a_stored_block_rocksdb_cannot_read_is_a_database_failure() {
        // Each of its two reads, on a file whose checksum fails.
        let (hash, block) = sample_block();
        for (family, key) in [
            ("height_index", 1u64.to_be_bytes().to_vec()),
            ("blocks", hash.0.to_vec()),
        ] {
            let dir = tempfile::tempdir().unwrap();
            write_genesis(&RocksDbStorage::open(dir.path()).unwrap(), 1);
            let flush = |db: &DB| db.flush_cf(&db.cf_handle(family).unwrap()).unwrap();
            // The genesis entry in a file of its own, which stays intact, and
            // on a lower level: with files on level 0 only, RocksDB would look
            // for it in the newer file first.
            {
                let db = raw(dir.path());
                flush(&db);
                db.compact_range_cf(&db.cf_handle(family).unwrap(), None::<&[u8]>, None::<&[u8]>);
            }
            RocksDbStorage::open(dir.path())
                .unwrap()
                .write_batch(vec![
                    BatchOp::PutBlock(hash, block.clone()),
                    BatchOp::PutBlockHeightIndex(1, hash),
                ])
                .unwrap();
            let file = {
                let db = raw(dir.path());
                flush(&db);
                let files: Vec<String> = db
                    .live_files()
                    .unwrap()
                    .into_iter()
                    .filter(|f| {
                        f.column_family_name == family && f.start_key.as_ref() == Some(&key)
                    })
                    .map(|f| f.name)
                    .collect();
                assert_eq!(files.len(), 1, "{family}: {files:?}");
                dir.path().join(files[0].trim_start_matches('/'))
            };
            {
                let store = RocksDbStorage::open(dir.path()).unwrap();
                assert!(store.get_stored_block(1).unwrap().unwrap().bytes.is_some());
            }
            // The first data block starts the file.
            let mut bytes = std::fs::read(&file).unwrap();
            bytes[8] ^= 0xFF;
            std::fs::write(&file, bytes).unwrap();
            let store = RocksDbStorage::open(dir.path()).unwrap();
            assert!(
                matches!(store.get_stored_block(1), Err(StorageError::Database)),
                "{family}"
            );
            assert!(
                store.get_stored_block(0).unwrap().is_some(),
                "{family}: genesis"
            );
        }
    }

    #[test]
    fn latest_height_is_never_lowered() {
        // R-3: a batch indexing a lower height leaves latest_height where it
        // was, on both stores.
        let dir = tempfile::tempdir().unwrap();
        let rocks = RocksDbStorage::open(dir.path()).unwrap();
        let memory = InMemoryStorage::new();
        for store in [&rocks as &dyn Storage, &memory] {
            write_genesis(store, 1);
            store.write_batch(vec![BatchOp::PutBlockHeightIndex(5, Hash([5; 32]))]).unwrap();
            assert_eq!(store.get_latest_height().unwrap(), 5);
            store.write_batch(vec![BatchOp::PutBlockHeightIndex(3, Hash([3; 32]))]).unwrap();
            assert_eq!(store.get_latest_height().unwrap(), 5);
            store.put_block_height_index(2, Hash([2; 32])).unwrap();
            assert_eq!(store.get_latest_height().unwrap(), 5);
        }
    }

    /// The cost of a synced write against a buffered one, on this machine.
    /// A measurement, not a check: it changes nothing the node does.
    ///
    /// ```bash
    /// cargo test -p mbongo-storage --release -- --ignored --nocapture fsync_cost
    /// ```
    #[test]
    #[ignore = "measurement; run by hand, preferably with --release"]
    fn fsync_cost() {
        let dir = tempfile::tempdir().unwrap();
        let store = RocksDbStorage::open_with_statistics(dir.path()).unwrap();
        let (_, block) = sample_block();
        let mut report = Vec::new();
        for durability in [Durability::Buffered, Durability::Synced] {
            let mut micros: Vec<u128> = (0..200u64)
                .map(|i| {
                    let mut b = block.clone();
                    b.header.height = i;
                    let hash = Hash([u8::try_from(i % 251).unwrap(); 32]);
                    let start = std::time::Instant::now();
                    store
                        .write_batch_with(
                            vec![
                                BatchOp::PutBlock(hash, b),
                                BatchOp::PutBlockHeightIndex(i, hash),
                            ],
                            durability,
                        )
                        .unwrap();
                    start.elapsed().as_micros()
                })
                .collect();
            micros.sort_unstable();
            report.push(format!(
                "{durability:?}: p50 {} us, p95 {} us, p99 {} us",
                micros[100], micros[190], micros[198]
            ));
        }
        println!(
            "FSYNC-COST {} | wal syncs {}",
            report.join(" | "),
            store.wal_syncs()
        );
    }
}
