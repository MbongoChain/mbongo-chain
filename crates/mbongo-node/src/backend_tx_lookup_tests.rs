//! `get_transaction_location` on a real backend (RFC 0007 §4.2 and §5;
//! EXP-4B2), asked over HTTP through the node's own JSON-RPC router.
//!
//! What these tests hold the node to:
//! - a malformed request reads nothing from the store;
//! - a location is served only when every check of §4.2 passed, with the hash
//!   of the stored block;
//! - `UNKNOWN` is served only when the store holds no location;
//! - a damaged or contradictory store gives the reason of §5.4, never a
//!   location, never `UNKNOWN`, never a panic;
//! - a lookup writes nothing.
//!
//! Every damaged store is a real RocksDB directory, closed, damaged with raw
//! RocksDB and opened again by the node.

use super::tests::signed_transfer;
use super::tx_location_tests::{
    apply_workload, commit, dev_key, expected_index, raw_db, workload, Diagnostics, Scratch, CAROL,
    WORKLOAD_APPLIED,
};
use super::*;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use mbongo_storage::{InMemoryStorage, RocksDbStorage, StoredBlock};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

const LOCATION: &str = include_str!("../../../test-vectors/rpc/transaction-location-v1.json");
const RPC_BLOCK: &str = include_str!("../../../test-vectors/rpc/compute-task-rpc-v3.json");

fn doc() -> Value {
    let doc: Value = serde_json::from_str(LOCATION).unwrap();
    assert_eq!(doc["fixture_version"], 1, "unsupported fixture version");
    doc
}

// ── A store that records every call ─────────────────────────────────────

/// The three reads of a lookup, in the order of RFC 0007 §4.2.
const LOOKUP: [&str; 3] = ["get_tx_location", "get_latest_height", "get_stored_block"];

/// `inner`, with every call to it recorded by name, reads and writes alike,
/// and one call that fails as a database failure when a test says so.
struct Probe<S> {
    inner: S,
    calls: Mutex<Vec<&'static str>>,
    fails: Mutex<Option<&'static str>>,
}

impl<S> Probe<S> {
    fn new(inner: S) -> Self {
        Self {
            inner,
            calls: Mutex::default(),
            fails: Mutex::default(),
        }
    }

    fn called(&self, name: &'static str) -> Result<(), StorageError> {
        self.calls.lock().unwrap().push(name);
        if *self.fails.lock().unwrap() == Some(name) {
            return Err(StorageError::Database);
        }
        Ok(())
    }

    /// The calls since the last time this was asked.
    fn take_calls(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }
}

impl<S: Storage> Storage for Probe<S> {
    fn get_account(&self, a: &Address) -> Result<Option<Account>, StorageError> {
        self.called("get_account")?;
        self.inner.get_account(a)
    }
    fn put_account(&self, a: &Address, account: &Account) -> Result<(), StorageError> {
        self.called("put_account")?;
        self.inner.put_account(a, account)
    }
    fn get_block(&self, h: &Hash) -> Result<Option<Block>, StorageError> {
        self.called("get_block")?;
        self.inner.get_block(h)
    }
    fn put_block(&self, h: &Hash, b: &Block) -> Result<(), StorageError> {
        self.called("put_block")?;
        self.inner.put_block(h, b)
    }
    fn get_transaction(&self, h: &Hash) -> Result<Option<Transaction>, StorageError> {
        self.called("get_transaction")?;
        self.inner.get_transaction(h)
    }
    fn put_transaction(&self, h: &Hash, tx: &Transaction) -> Result<(), StorageError> {
        self.called("put_transaction")?;
        self.inner.put_transaction(h, tx)
    }
    fn get_block_by_height(&self, height: u64) -> Result<Option<Block>, StorageError> {
        self.called("get_block_by_height")?;
        self.inner.get_block_by_height(height)
    }
    fn put_block_height_index(&self, height: u64, h: Hash) -> Result<(), StorageError> {
        self.called("put_block_height_index")?;
        self.inner.put_block_height_index(height, h)
    }
    fn get_latest_height(&self) -> Result<u64, StorageError> {
        self.called("get_latest_height")?;
        self.inner.get_latest_height()
    }
    fn next_tx_seq(&self) -> Result<u64, StorageError> {
        self.called("next_tx_seq")?;
        self.inner.next_tx_seq()
    }
    fn put_tx_seq_index(&self, seq: u64, h: &Hash) -> Result<(), StorageError> {
        self.called("put_tx_seq_index")?;
        self.inner.put_tx_seq_index(seq, h)
    }
    fn get_tx_hash_by_seq(&self, seq: u64) -> Result<Option<Hash>, StorageError> {
        self.called("get_tx_hash_by_seq")?;
        self.inner.get_tx_hash_by_seq(seq)
    }
    fn get_last_included_tx_seq(&self) -> Result<u64, StorageError> {
        self.called("get_last_included_tx_seq")?;
        self.inner.get_last_included_tx_seq()
    }
    fn set_last_included_tx_seq(&self, seq: u64) -> Result<(), StorageError> {
        self.called("set_last_included_tx_seq")?;
        self.inner.set_last_included_tx_seq(seq)
    }
    fn has_receipt(&self, id: &[u8; 32]) -> Result<bool, StorageError> {
        self.called("has_receipt")?;
        self.inner.has_receipt(id)
    }
    fn get_receipt(&self, id: &[u8; 32]) -> Result<Option<Vec<u8>>, StorageError> {
        self.called("get_receipt")?;
        self.inner.get_receipt(id)
    }
    fn has_task(&self, id: &[u8; 32]) -> Result<bool, StorageError> {
        self.called("has_task")?;
        self.inner.has_task(id)
    }
    fn get_task(&self, id: &[u8; 32]) -> Result<Option<Vec<u8>>, StorageError> {
        self.called("get_task")?;
        self.inner.get_task(id)
    }
    fn get_tx_location(&self, h: &Hash) -> Result<Option<(u64, u32)>, StorageError> {
        self.called("get_tx_location")?;
        self.inner.get_tx_location(h)
    }
    fn get_stored_block(&self, height: u64) -> Result<Option<StoredBlock>, StorageError> {
        self.called("get_stored_block")?;
        self.inner.get_stored_block(height)
    }
    fn chain_identity(&self) -> Result<Option<ChainIdentity>, StorageError> {
        self.called("chain_identity")?;
        self.inner.chain_identity()
    }
    fn write_batch_with(
        &self,
        ops: Vec<BatchOp>,
        durability: Durability,
    ) -> Result<(), StorageError> {
        self.called("write_batch_with")?;
        self.inner.write_batch_with(ops, durability)
    }
}

/// A node of the dev chain on `inner`, at its genesis or where the store is.
fn node_on<S: Storage>(inner: S) -> NodeBackend<Probe<S>> {
    let node = NodeBackend::new(Probe::new(inner), false);
    node.ensure_genesis(&Genesis::dev()).unwrap();
    node.storage.take_calls();
    node
}

fn rocks(dir: &Scratch) -> NodeBackend<Probe<RocksDbStorage>> {
    node_on(RocksDbStorage::open(&dir.0).unwrap())
}

// ── The node's JSON-RPC over HTTP ───────────────────────────────────────

/// The node's own router, on a loopback port of its own, until dropped.
struct Served {
    url: String,
    client: reqwest::Client,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Served {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve<S: Storage + Send + Sync + 'static>(node: &NodeBackend<S>) -> Served {
    let router = mbongo_network::router(node.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/rpc", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let service = TowerToHyperService::new(router.clone());
            let mut http = http1::Builder::new();
            http.timer(TokioTimer::new());
            tokio::spawn(http.serve_connection(TokioIo::new(stream), service));
        }
    });
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    Served { url, client, task }
}

impl Served {
    /// Posts `request`: the HTTP status and the JSON answer. Both sides are
    /// printed, for a run that shows its output.
    async fn ask(&self, request: &Value) -> (u16, Value) {
        let response = self.client.post(&self.url).json(request).send().await.unwrap();
        let status = response.status().as_u16();
        let body: Value = response.json().await.unwrap();
        println!("--> {request}\n<-- HTTP {status} {body}");
        (status, body)
    }

    async fn locate(&self, hash: &Hash) -> (u16, Value) {
        self.ask(&lookup_of(hash)).await
    }
}

fn lookup_of(hash: &Hash) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 7,
        "method": "get_transaction_location",
        "params": {"hash": hash.to_string()},
    })
}

fn dev_chain_id() -> String {
    format!("0x{}", Genesis::dev().chain_id)
}

fn unknown(hash: &Hash) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 7,
        "result": {
            "status": "UNKNOWN",
            "transaction_hash": hash.to_string(),
            "chain_id": dev_chain_id(),
        },
    })
}

fn included(hash: &Hash, height: u64, position: u32, block_hash: &Hash) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 7,
        "result": {
            "status": "INCLUDED",
            "transaction_hash": hash.to_string(),
            "chain_id": dev_chain_id(),
            "block_height": height,
            "block_hash": block_hash.to_string(),
            "position": position,
        },
    })
}

/// Asserts that `answer` is the failure `reason` and nothing else.
fn assert_reason((status, body): &(u16, Value), reason: &str, case: &str) {
    assert_eq!(*status, 500, "{case}: {body}");
    assert!(body.get("result").is_none(), "{case}: {body}");
    assert_eq!(body["error"]["code"], -32603, "{case}");
    assert_eq!(
        body["error"]["data"],
        json!({"reason": reason}),
        "{case}: {body}"
    );
    // The message names no hash, key or path of the store.
    let message = body["error"]["message"].as_str().unwrap();
    assert!(
        !message.contains("0x") && !message.contains(['/', '\\', '_']),
        "{case}: {message}"
    );
}

// ── Included and unknown (T-R1, T-R2, T-S1) ─────────────────────────────

async fn every_applied_transaction_is_found<S>(inner: S)
where
    S: Diagnostics + Send + Sync + 'static,
{
    let node = node_on(inner);
    let blocks = apply_workload(&node, workload().len());
    let served = serve(&node).await;
    let expected = expected_index(&node);
    let mut places: Vec<(u64, u32)> = expected.values().copied().collect();
    places.sort_unstable();
    assert_eq!(places, WORKLOAD_APPLIED, "every applied transaction, once");
    for (hash, (height, position)) in expected {
        let hash = Hash(hash);
        // The height index's hash, and the hash of the stored bytes.
        let indexed = node.storage.inner.get_stored_block(height).unwrap().unwrap().hash;
        let bytes = node.storage.inner.raw_block(&indexed).unwrap();
        assert_eq!(Hash(*blake3::hash(&bytes).as_bytes()), indexed);
        node.storage.take_calls();
        assert_eq!(
            served.locate(&hash).await,
            (200, included(&hash, height, position, &indexed))
        );
        // Three reads in the order of §4.2, no other call, and no write.
        assert_eq!(node.storage.take_calls(), LOOKUP);
    }
    // Block 5 holds the transfer of 1/0 and the stake of 2/0 again. They took
    // effect at their first places, and those are the answers.
    for (tx, height) in blocks[4].body.transactions[..2].iter().zip([1, 2]) {
        let (_, body) = served.locate(&compute_tx_hash(tx)).await;
        assert_eq!(body["result"]["block_height"], height);
        assert_eq!(body["result"]["position"], 0);
    }
    // A hash the chain does not hold, and one submitted nowhere.
    let absent = signed_transfer(&dev_key(), CAROL, 1, 99);
    for hash in [Hash([0x5E; 32]), compute_tx_hash(&absent), Hash::zero()] {
        node.storage.take_calls();
        assert_eq!(served.locate(&hash).await, (200, unknown(&hash)));
        assert_eq!(node.storage.take_calls(), ["get_tx_location"]);
    }
}

#[tokio::test]
async fn every_applied_transaction_is_found_in_memory() {
    every_applied_transaction_is_found(InMemoryStorage::new()).await;
}

#[tokio::test]
async fn every_applied_transaction_is_found_in_rocksdb() {
    let dir = Scratch::new("lookup-found");
    every_applied_transaction_is_found(RocksDbStorage::open(&dir.0).unwrap()).await;
}

#[tokio::test]
async fn an_empty_chain_knows_no_transaction() {
    // T-S1: every transaction the workload would hold is UNKNOWN at genesis.
    async fn check<S: Storage + Send + Sync + 'static>(node: &NodeBackend<S>) {
        let served = serve(node).await;
        let hashes: Vec<Hash> = workload().iter().flatten().map(compute_tx_hash).collect();
        assert_eq!(hashes.len(), 10);
        for hash in hashes {
            assert_eq!(served.locate(&hash).await, (200, unknown(&hash)));
        }
    }
    check(&node_on(InMemoryStorage::new())).await;
    let dir = Scratch::new("lookup-empty");
    check(&rocks(&dir)).await;
}

#[tokio::test]
async fn a_pending_transaction_is_unknown_until_a_block_holds_it() {
    // Accepted is not included (RFC 0007 §2).
    let node = super::tests::make_backend();
    node.ensure_genesis(&Genesis::dev()).unwrap();
    let served = serve(&node).await;
    let tx = signed_transfer(&dev_key(), CAROL, 1, 0);
    let hash = compute_tx_hash(&tx);
    assert_eq!(node.submit_transaction(tx).await.unwrap(), hash.to_string());
    assert_eq!(served.locate(&hash).await, (200, unknown(&hash)));
    node.produce_block().await.unwrap();
    let block = node.storage.get_block_by_height(1).unwrap().unwrap();
    assert_eq!(
        served.locate(&hash).await,
        (200, included(&hash, 1, 0, &compute_block_hash(&block)))
    );
}

// ── The shared vector (T-R9) ────────────────────────────────────────────

#[tokio::test]
async fn the_node_answers_the_shared_vector() {
    // The block of compute-task-rpc-v3.json, stored as a commit stores it.
    // It is a wire fixture, not a valid block of the dev chain, so it is
    // written directly; the hashes come from its stored form.
    let doc = doc();
    let source: Value = serde_json::from_str(RPC_BLOCK).unwrap();
    let block: Block = serde_json::from_value(source["block"]["object"].clone()).unwrap();
    assert_eq!(block.encode().len(), doc["block"]["encoded_length"]);
    let block_hash = compute_block_hash(&block);
    assert_eq!(block_hash.to_string(), doc["block"]["block_hash"]);
    let node = node_on(InMemoryStorage::new());
    let mut ops = vec![
        BatchOp::PutBlock(block_hash, block.clone()),
        BatchOp::PutBlockHeightIndex(block.header.height, block_hash),
    ];
    for (i, tx) in block.body.transactions.iter().enumerate() {
        ops.push(tx_location_op(compute_tx_hash(tx), block.header.height, i).unwrap());
    }
    assert_eq!(ops.len(), 5);
    node.storage.write_batch(ops).unwrap();
    let served = serve(&node).await;
    let mut exchanges: Vec<&Value> = doc["included"].as_array().unwrap().iter().collect();
    exchanges.push(&doc["unknown"]);
    assert_eq!(exchanges.len(), 4);
    for exchange in exchanges {
        assert_eq!(
            served.ask(&exchange["request"]).await,
            (200, exchange["response"].clone())
        );
    }
}

// ── Requests refused before the store (T-R3, T-R4) ──────────────────────

/// Sends the 22 malformed requests of the vector to `node`. Each is refused
/// with -32602, and none makes a single call to the store.
async fn malformed_requests_read_nothing<S: Storage + Send + Sync + 'static>(
    node: &NodeBackend<Probe<S>>,
) {
    let doc = doc();
    let malformed = doc["malformed_params"].as_array().unwrap();
    assert_eq!(malformed.len(), 22);
    let served = serve(node).await;
    node.storage.take_calls();
    for case in malformed {
        let name = &case["name"];
        let mut request =
            json!({"jsonrpc": "2.0", "id": name, "method": "get_transaction_location"});
        if let Some(params) = case.get("params") {
            request["params"] = params.clone();
        }
        let (status, body) = served.ask(&request).await;
        assert_eq!(status, 400, "{name}: {body}");
        assert_eq!(body["error"]["code"], doc["malformed_code"], "{name}");
        assert_eq!(body["id"], *name);
        assert_eq!(
            node.storage.take_calls(),
            Vec::<&str>::new(),
            "{name}: the store was read"
        );
    }
}

#[tokio::test]
async fn a_malformed_request_reads_nothing_from_the_store() {
    let node = node_on(InMemoryStorage::new());
    let block = commit(&node, vec![signed_transfer(&dev_key(), CAROL, 1, 0)]);
    malformed_requests_read_nothing(&node).await;
    // The same store records the reads of a valid request.
    let served = serve(&node).await;
    let hash = compute_tx_hash(&block.body.transactions[0]);
    assert_eq!(served.locate(&hash).await.0, 200);
    assert_eq!(node.storage.take_calls(), LOOKUP);
}

#[tokio::test]
async fn a_node_bound_to_no_chain_is_not_ready() {
    // Even on a store that holds the location.
    let dir = Scratch::new("lookup-unbound");
    let block = {
        let node = rocks(&dir);
        commit(&node, vec![signed_transfer(&dev_key(), CAROL, 1, 0)])
    };
    let hash = compute_tx_hash(&block.body.transactions[0]);
    let store = Probe::new(RocksDbStorage::open(&dir.0).unwrap());
    let node = NodeBackend::new(store, false);
    let served = serve(&node).await;
    for hash in [hash, Hash([0x5E; 32])] {
        assert_reason(&served.locate(&hash).await, "NOT_READY", "unbound");
    }
    assert_eq!(node.storage.take_calls(), Vec::<&str>::new());
    // A malformed request is malformed there too.
    malformed_requests_read_nothing(&node).await;
    node.ensure_genesis(&Genesis::dev()).unwrap();
    let expected = included(&hash, 1, 0, &compute_block_hash(&block));
    assert_eq!(served.locate(&hash).await, (200, expected));
}

// ── A store that cannot be read (T-R5) ──────────────────────────────────

#[tokio::test]
async fn a_failed_read_is_storage_unavailable() {
    let node = node_on(InMemoryStorage::new());
    let block = commit(&node, vec![signed_transfer(&dev_key(), CAROL, 1, 0)]);
    let hash = compute_tx_hash(&block.body.transactions[0]);
    let served = serve(&node).await;
    for (i, read) in LOOKUP.into_iter().enumerate() {
        *node.storage.fails.lock().unwrap() = Some(read);
        node.storage.take_calls();
        assert_reason(&served.locate(&hash).await, "STORAGE_UNAVAILABLE", read);
        assert_eq!(
            node.storage.take_calls(),
            LOOKUP[..=i],
            "it stops at {read}"
        );
    }
    // An unknown hash whose read fails is not UNKNOWN.
    *node.storage.fails.lock().unwrap() = Some("get_tx_location");
    let answer = served.locate(&Hash([0x5E; 32])).await;
    assert_reason(&answer, "STORAGE_UNAVAILABLE", "an unknown hash");
    *node.storage.fails.lock().unwrap() = None;
    assert_eq!(served.locate(&hash).await.0, 200);
}

// ── Damaged and contradictory stores (T-S9, T-S10, T-R6) ────────────────

/// What a damage works on: a closed node directory after four blocks. The
/// transaction asked for is the second of the three in block 1.
struct Target<'a> {
    db: &'a rocksdb::DB,
    blocks: &'a [Block],
    tx: Hash,
}

const HEIGHT: u64 = 1;
const POSITION: u32 = 1;

impl Target<'_> {
    fn put(&self, family: &str, key: &[u8], value: &[u8]) {
        self.db.put_cf(&self.db.cf_handle(family).unwrap(), key, value).unwrap();
    }

    fn delete(&self, family: &str, key: &[u8]) {
        let family = self.db.cf_handle(family).unwrap();
        assert!(
            self.db.get_cf(&family, key).unwrap().is_some(),
            "it was there"
        );
        self.db.delete_cf(&family, key).unwrap();
    }

    fn locate_at(&self, height: u64, position: u32) {
        let value = [&height.to_be_bytes()[..], &position.to_be_bytes()[..]].concat();
        self.put("tx_locations", &self.tx.0, &value);
    }

    fn block_hash(&self) -> Hash {
        compute_block_hash(&self.blocks[0])
    }

    /// Changes the stored bytes of the block, under the hash it had.
    fn alter(&self, change: impl Fn(&mut Vec<u8>)) {
        let mut bytes = self.blocks[0].encode();
        change(&mut bytes);
        self.put("blocks", &self.block_hash().0, &bytes);
    }

    /// Indexes `bytes` at the height, stored under their own hash: every
    /// check up to the decoding passes.
    fn index(&self, bytes: &[u8]) {
        let hash = *blake3::hash(bytes).as_bytes();
        self.put("blocks", &hash, bytes);
        self.put("height_index", &HEIGHT.to_be_bytes(), &hash);
    }

    /// The first `length` bytes of the block, indexed as if they were it.
    fn cut(&self, length: usize) {
        let bytes = self.blocks[0].encode();
        assert!(length < bytes.len());
        self.index(&bytes[..length]);
    }

    /// Where transaction `i` starts in the block encoding.
    fn start_of(&self, i: usize) -> usize {
        let block = &self.blocks[0];
        let before: usize = block.body.transactions[..i].iter().map(|tx| tx.encode().len()).sum();
        block.header.encode().len() + 1 + before
    }
}

type Damage = fn(&Target);

/// Builds the chain, damages it, opens it again and asks for the
/// transaction. `reads` is how many of [`LOOKUP`] the answer takes.
async fn assert_damage(case: &str, reason: &str, reads: usize, damage: Damage) {
    let dir = Scratch::new("lookup-damage");
    let blocks = {
        let node = rocks(&dir);
        apply_workload(&node, 4)
    };
    assert_eq!(blocks[0].body.transactions.len(), 3);
    let tx = compute_tx_hash(&blocks[0].body.transactions[1]);
    {
        let node = rocks(&dir);
        let served = serve(&node).await;
        let intact = included(&tx, HEIGHT, POSITION, &compute_block_hash(&blocks[0]));
        assert_eq!(served.locate(&tx).await, (200, intact), "{case}: before");
    }
    damage_closed(&dir, &blocks, tx, damage).await;
    let node = rocks(&dir);
    let served = serve(&node).await;
    println!("{case}:");
    assert_reason(&served.locate(&tx).await, reason, case);
    assert_eq!(node.storage.take_calls(), LOOKUP[..reads], "{case}");
    // The node still serves, and a hash it does not hold is still unknown.
    let absent = Hash([0x5E; 32]);
    assert_eq!(
        served.locate(&absent).await,
        (200, unknown(&absent)),
        "{case}"
    );
}

/// Applies `damage` once the directory is free: the connection that asked for
/// the intact answer may hold the store a moment longer than the node.
async fn damage_closed(dir: &Scratch, blocks: &[Block], tx: Hash, damage: Damage) {
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    let names = rocksdb::DB::list_cf(&rocksdb::Options::default(), &dir.0).unwrap();
    while rocksdb::DB::open_cf(&rocksdb::Options::default(), &dir.0, &names).is_err() {
        assert!(Instant::now() < deadline, "the store stays open");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let db = raw_db(&dir.0);
    damage(&Target {
        db: &db,
        blocks,
        tx,
    });
}

#[tokio::test]
async fn a_malformed_stored_value_is_index_corrupt() {
    // T-S9 through the method: a wrong length, or bytes that do not decode.
    let cases: [(&str, usize, Damage); 12] = [
        ("a location of 11 bytes", 1, |t| {
            t.put("tx_locations", &t.tx.0, &[0; 11]);
        }),
        ("a location of 13 bytes", 1, |t| {
            t.put("tx_locations", &t.tx.0, &[0; 13]);
        }),
        ("an empty location", 1, |t| {
            t.put("tx_locations", &t.tx.0, &[]);
        }),
        ("latest_height of 7 bytes", 2, |t| {
            t.put("meta", b"latest_height", &[0; 7]);
        }),
        ("a height index of 31 bytes", 3, |t| {
            t.put("height_index", &HEIGHT.to_be_bytes(), &[0; 31]);
        }),
        ("a height index of 33 bytes", 3, |t| {
            t.put("height_index", &HEIGHT.to_be_bytes(), &[0; 33]);
        }),
        ("an empty block", 3, |t| t.cut(0)),
        ("a block cut in its header", 3, |t| t.cut(100)),
        ("a block cut before its transaction count", 3, |t| {
            t.cut(t.start_of(0) - 1);
        }),
        ("a block cut before the position", 3, |t| {
            t.cut(t.start_of(0) + 10);
        }),
        ("a block cut at the position", 3, |t| {
            t.cut(t.start_of(1) + 10);
        }),
        ("an unknown transaction type at the position", 3, |t| {
            let mut bytes = t.blocks[0].encode();
            bytes[t.start_of(1)] = 0xFF;
            t.index(&bytes);
        }),
    ];
    assert_eq!(cases.len(), 12);
    for (case, reads, damage) in cases {
        assert_damage(case, "INDEX_CORRUPT", reads, damage).await;
    }
}

#[tokio::test]
async fn a_contradictory_store_is_index_inconsistent() {
    // T-S10 through the method. Each case is wrong in one respect only, so
    // that a lookup without that one check would answer INCLUDED.
    let cases: [(&str, usize, Damage); 11] = [
        ("a location above the tip", 2, |t| {
            t.put("meta", b"latest_height", &0u64.to_be_bytes());
        }),
        ("no height index entry", 3, |t| {
            t.delete("height_index", &HEIGHT.to_be_bytes());
        }),
        ("no stored block", 3, |t| {
            t.delete("blocks", &t.block_hash().0);
        }),
        ("a byte after the block", 3, |t| {
            t.alter(|bytes| bytes.push(0));
        }),
        ("an altered byte after the position", 3, |t| {
            t.alter(|bytes| *bytes.last_mut().unwrap() ^= 1);
        }),
        ("an altered byte before the position", 3, |t| {
            t.alter(|bytes| bytes[0] ^= 1);
        }),
        ("a header of another height", 3, |t| {
            let mut block = t.blocks[0].clone();
            block.header.height = HEIGHT + 1;
            t.index(&block.encode());
        }),
        ("a position just after the body", 3, |t| {
            t.locate_at(HEIGHT, 3);
        }),
        ("the largest position", 3, |t| {
            t.locate_at(HEIGHT, u32::MAX);
        }),
        ("the position of another transaction", 3, |t| {
            t.locate_at(HEIGHT, POSITION + 1);
        }),
        ("the location of another block", 3, |t| {
            t.locate_at(HEIGHT + 1, 0);
        }),
    ];
    assert_eq!(cases.len(), 11);
    for (case, reads, damage) in cases {
        assert_damage(case, "INDEX_INCONSISTENT", reads, damage).await;
    }
}

// ── Lookups while blocks are committed (T-R7) ───────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lookups_during_commits_are_exact_or_unknown() {
    // Two clients ask for every transaction of the chain, over and over,
    // while it is committed to RocksDB. An answer is UNKNOWN or the exact
    // place, never an error; once a transaction is found, it stays found. The
    // writer waits for a new answer between blocks, so lookups are spread over
    // the whole chain however the threads are scheduled.
    const BLOCKS: u64 = 20;
    let (blocks, expected) = {
        let builder = node_on(InMemoryStorage::new());
        let dev = dev_key();
        let blocks: Vec<Block> = (0..BLOCKS)
            .map(|b| {
                let txs = (0..3).map(|i| signed_transfer(&dev, CAROL, 1, b * 3 + i)).collect();
                commit(&builder, txs)
            })
            .collect();
        let expected: Vec<(Hash, Value)> = blocks
            .iter()
            .flat_map(|block| {
                let block_hash = compute_block_hash(block);
                block.body.transactions.iter().zip(0u32..).map(move |(tx, i)| {
                    let hash = compute_tx_hash(tx);
                    (hash, included(&hash, block.header.height, i, &block_hash))
                })
            })
            .collect();
        (blocks, Arc::new(expected))
    };
    assert_eq!(expected.len(), 60);
    let dir = Scratch::new("lookup-race");
    let node = rocks(&dir);
    let served = Arc::new(serve(&node).await);
    let answers = Arc::new(AtomicUsize::new(0));
    let done = Arc::new(AtomicBool::new(false));
    let clients: Vec<_> = (0..2)
        .map(|_| {
            let (served, expected) = (Arc::clone(&served), Arc::clone(&expected));
            let (answers, done) = (Arc::clone(&answers), Arc::clone(&done));
            tokio::spawn(async move {
                let mut found = vec![false; expected.len()];
                while !done.load(Ordering::SeqCst) {
                    for (i, (hash, place)) in expected.iter().enumerate() {
                        let request = lookup_of(hash);
                        let response =
                            served.client.post(&served.url).json(&request).send().await.unwrap();
                        assert_eq!(response.status().as_u16(), 200);
                        let body: Value = response.json().await.unwrap();
                        if body == *place {
                            found[i] = true;
                        } else {
                            assert_eq!(body, unknown(hash));
                            assert!(!found[i], "found, then unknown");
                        }
                        answers.fetch_add(1, Ordering::SeqCst);
                    }
                }
            })
        })
        .collect();
    let writer = {
        let (node, answers) = (node.clone(), Arc::clone(&answers));
        tokio::task::spawn_blocking(move || {
            for block in &blocks {
                let before = answers.load(Ordering::SeqCst);
                let deadline = Instant::now() + std::time::Duration::from_secs(60);
                while answers.load(Ordering::SeqCst) == before {
                    assert!(Instant::now() < deadline, "no lookup was answered");
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                node.apply_block(block).unwrap();
            }
        })
    };
    let written = writer.await;
    done.store(true, Ordering::SeqCst);
    for client in clients {
        client.await.unwrap();
    }
    written.unwrap();
    assert!(answers.load(Ordering::SeqCst) >= usize::try_from(BLOCKS).unwrap());
    for (hash, place) in expected.iter() {
        assert_eq!(served.locate(hash).await, (200, place.clone()));
    }
}
