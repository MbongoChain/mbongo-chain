//! `get_chain_info` on a real backend (RFC 0006 §7, plan S1-11).
//!
//! What these tests hold the node to:
//! - it serves the chain identity stored with its genesis (storage schema 4):
//!   the full 32-byte `chain_id`, the hash of block 0 and the authority, as
//!   the shared vector pins them, for the dev genesis and for another one;
//! - it serves that identity only when it is the whole identity of the chain
//!   the backend is bound to. Nothing bound, nothing stored, a stored identity
//!   that differs in any byte, or a storage failure, is an error, never a
//!   default network.
//!
//! The JSON is checked through `ChainInfo::to_json`, which is what the router
//! sends; `jsonrpc_tests.rs` checks the router around it.

use super::*;
use mbongo_core::genesis::DEV_GENESIS_FILE;
use mbongo_storage::{InMemoryStorage, RocksDbStorage, StoredBlock};
use serde_json::Value;
use std::sync::Mutex;

const CHAIN_INFO: &str = include_str!("../../../test-vectors/rpc/chain-info-rpc-v1.json");
const BLOCK_SIGNATURE: &str = include_str!("../../../test-vectors/block/block-signature-v1.json");

fn doc() -> Value {
    let doc: Value = serde_json::from_str(CHAIN_INFO).unwrap();
    assert_eq!(doc["fixture_version"], 1, "unsupported fixture version");
    doc
}

fn unhex32(s: &str) -> [u8; 32] {
    let s = s.strip_prefix("0x").unwrap_or(s);
    hex::decode(s).unwrap().try_into().unwrap()
}

/// The genesis of `name` in the vector, parsed from its exact bytes.
fn genesis_of(name: &str) -> Genesis {
    let file = doc()["chains"][name]["genesis_file"].as_str().unwrap().to_owned();
    Genesis::from_file_bytes(file.as_bytes()).unwrap()
}

/// What `chain_identity()` answers, as a test sets it.
#[derive(Clone, Copy)]
enum Answer {
    /// What the store holds.
    Stored,
    /// No identity at all.
    Nothing,
    /// This identity, whatever the store holds.
    This(ChainIdentity),
    /// A storage failure.
    Fails,
}

/// An in-memory store whose `chain_identity()` a test can replace.
struct Identity {
    inner: InMemoryStorage,
    answer: Mutex<Answer>,
}

impl Identity {
    fn new() -> Self {
        Self {
            inner: InMemoryStorage::new(),
            answer: Mutex::new(Answer::Stored),
        }
    }
}

impl Storage for Identity {
    fn get_account(&self, a: &Address) -> Result<Option<Account>, StorageError> {
        self.inner.get_account(a)
    }
    fn put_account(&self, a: &Address, account: &Account) -> Result<(), StorageError> {
        self.inner.put_account(a, account)
    }
    fn get_block(&self, h: &Hash) -> Result<Option<Block>, StorageError> {
        self.inner.get_block(h)
    }
    fn put_block(&self, h: &Hash, b: &Block) -> Result<(), StorageError> {
        self.inner.put_block(h, b)
    }
    fn get_transaction(&self, h: &Hash) -> Result<Option<Transaction>, StorageError> {
        self.inner.get_transaction(h)
    }
    fn put_transaction(&self, h: &Hash, tx: &Transaction) -> Result<(), StorageError> {
        self.inner.put_transaction(h, tx)
    }
    fn get_block_by_height(&self, height: u64) -> Result<Option<Block>, StorageError> {
        self.inner.get_block_by_height(height)
    }
    fn put_block_height_index(&self, height: u64, h: Hash) -> Result<(), StorageError> {
        self.inner.put_block_height_index(height, h)
    }
    fn get_latest_height(&self) -> Result<u64, StorageError> {
        self.inner.get_latest_height()
    }
    fn next_tx_seq(&self) -> Result<u64, StorageError> {
        self.inner.next_tx_seq()
    }
    fn put_tx_seq_index(&self, seq: u64, h: &Hash) -> Result<(), StorageError> {
        self.inner.put_tx_seq_index(seq, h)
    }
    fn get_tx_hash_by_seq(&self, seq: u64) -> Result<Option<Hash>, StorageError> {
        self.inner.get_tx_hash_by_seq(seq)
    }
    fn get_last_included_tx_seq(&self) -> Result<u64, StorageError> {
        self.inner.get_last_included_tx_seq()
    }
    fn set_last_included_tx_seq(&self, seq: u64) -> Result<(), StorageError> {
        self.inner.set_last_included_tx_seq(seq)
    }
    fn has_receipt(&self, id: &[u8; 32]) -> Result<bool, StorageError> {
        self.inner.has_receipt(id)
    }
    fn get_receipt(&self, id: &[u8; 32]) -> Result<Option<Vec<u8>>, StorageError> {
        self.inner.get_receipt(id)
    }
    fn has_task(&self, id: &[u8; 32]) -> Result<bool, StorageError> {
        self.inner.has_task(id)
    }
    fn get_task(&self, id: &[u8; 32]) -> Result<Option<Vec<u8>>, StorageError> {
        self.inner.get_task(id)
    }
    fn get_tx_location(&self, h: &Hash) -> Result<Option<(u64, u32)>, StorageError> {
        self.inner.get_tx_location(h)
    }
    fn get_stored_block(&self, height: u64) -> Result<Option<StoredBlock>, StorageError> {
        self.inner.get_stored_block(height)
    }
    fn chain_identity(&self) -> Result<Option<ChainIdentity>, StorageError> {
        match *self.answer.lock().unwrap() {
            Answer::Stored => self.inner.chain_identity(),
            Answer::Nothing => Ok(None),
            Answer::This(identity) => Ok(Some(identity)),
            Answer::Fails => Err(StorageError::Database),
        }
    }
    fn write_batch_with(
        &self,
        ops: Vec<BatchOp>,
        durability: Durability,
    ) -> Result<(), StorageError> {
        self.inner.write_batch_with(ops, durability)
    }
}

/// A node on `genesis`, bound to it, with its identity stored.
fn node_on(genesis: &Genesis) -> NodeBackend<Identity> {
    let backend = NodeBackend::new(Identity::new(), false);
    backend.ensure_genesis(genesis).unwrap();
    backend
}

fn answer(backend: &NodeBackend<Identity>, answer: Answer) {
    *backend.storage.answer.lock().unwrap() = answer;
}

/// The error message of a `get_chain_info` that must fail.
async fn refused<S: Storage + Send + Sync + 'static>(backend: &NodeBackend<S>) -> String {
    match RpcBackend::get_chain_info(backend).await {
        Ok(info) => panic!("served {info:?}"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn the_vector_agrees_with_the_block_signature_vector() {
    // This file copies its values from block-signature-v1.json; check the
    // copy, so that the two cannot drift apart.
    let doc = doc();
    let blocks: Value = serde_json::from_str(BLOCK_SIGNATURE).unwrap();
    let chains = doc["chains"].as_object().unwrap();
    assert_eq!(chains.len(), 2, "expected the dev and other chains");
    for (name, chain) in chains {
        let source = &blocks["chains"][name];
        let result = &chain["result"];
        assert_eq!(chain["genesis_file"], source["genesis_file"], "{name}");
        assert_eq!(
            result["chain_id"],
            format!("0x{}", source["chain_id"].as_str().unwrap())
        );
        assert_eq!(
            result["genesis_hash"],
            format!("0x{}", source["genesis_block_hash"].as_str().unwrap())
        );
        assert_eq!(
            result["authorities"],
            serde_json::json!([format!("0x{}", source["authority"].as_str().unwrap())])
        );
    }
    assert_eq!(
        doc["chains"]["dev"]["genesis_file"].as_str().unwrap().as_bytes(),
        DEV_GENESIS_FILE,
        "the dev entry is the committed dev genesis"
    );
}

#[tokio::test]
async fn a_node_serves_the_pinned_result_for_each_genesis() {
    let doc = doc();
    for name in ["dev", "other"] {
        let genesis = genesis_of(name);
        let backend = node_on(&genesis);
        let info = RpcBackend::get_chain_info(&backend).await.unwrap();
        let served = info.to_json();
        assert_eq!(served, doc["chains"][name]["result"], "{name}");
        assert_eq!(
            served.as_object().unwrap().len(),
            3,
            "{name}: exactly three keys"
        );
        assert_eq!(info.authorities, vec![genesis.authority()], "{name}");
    }
    // The dev entry is what --dev runs.
    let dev = node_on(&Genesis::dev());
    assert_eq!(
        RpcBackend::get_chain_info(&dev).await.unwrap().to_json(),
        doc["chains"]["dev"]["result"]
    );
}

#[tokio::test]
async fn the_chain_id_is_the_full_identifier_in_lowercase_hex() {
    for name in ["dev", "other"] {
        let genesis = genesis_of(name);
        let backend = node_on(&genesis);
        let info = RpcBackend::get_chain_info(&backend).await.unwrap();
        let file = doc()["chains"][name]["genesis_file"].as_str().unwrap().to_owned();
        // The identifier of the exact file bytes, all 32 of them.
        assert_eq!(
            info.chain_id,
            mbongo_core::chain_id(file.as_bytes()),
            "{name}"
        );
        let served = info.to_json()["chain_id"].as_str().unwrap().to_owned();
        assert_eq!(served.len(), 66, "{name}: 0x and 64 hex characters");
        assert_eq!(served, format!("0x{}", hex::encode(genesis.chain_id.0)));
        assert!(
            served[2..].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "{name}: lowercase hex"
        );
        assert_eq!(unhex32(&served), genesis.chain_id.0, "{name}");
    }
}

#[tokio::test]
async fn the_genesis_hash_is_the_hash_of_the_stored_block_0() {
    for name in ["dev", "other"] {
        let backend = node_on(&genesis_of(name));
        let info = RpcBackend::get_chain_info(&backend).await.unwrap();
        let block_0 = backend.storage.get_block_by_height(0).unwrap().unwrap();
        assert_eq!(info.genesis_hash, compute_block_hash(&block_0), "{name}");
        let stored = backend.storage.chain_identity().unwrap().unwrap();
        assert_eq!(info.genesis_hash, stored.genesis_hash, "{name}");
        assert_eq!(info.chain_id, stored.chain_id, "{name}");
    }
}

#[tokio::test]
async fn a_reopened_store_serves_the_identity_it_persisted() {
    let genesis = genesis_of("other");
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("mbongo-chain-info-{}-{unique}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    {
        let backend = NodeBackend::new(RocksDbStorage::open(&dir).unwrap(), false);
        backend.ensure_genesis(&genesis).unwrap();
    }
    let reopened = NodeBackend::new(RocksDbStorage::open(&dir).unwrap(), false);
    // Opened, not yet bound: nothing is served.
    assert!(refused(&reopened).await.contains("chain identity unavailable"));
    reopened.ensure_genesis(&genesis).unwrap();
    assert_eq!(
        RpcBackend::get_chain_info(&reopened).await.unwrap().to_json(),
        doc()["chains"]["other"]["result"]
    );
    drop(reopened);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_node_bound_to_no_chain_serves_nothing() {
    // Before the genesis: no bound chain, no stored identity.
    let backend = NodeBackend::new(Identity::new(), false);
    let err = refused(&backend).await;
    assert!(
        err.contains("chain identity unavailable: no genesis is bound"),
        "{err}"
    );

    // A store that holds the dev identity does not make an unbound node
    // serve it: the bound chain is required, and dev is never a default.
    answer(&backend, Answer::This(chain_identity(&Genesis::dev())));
    let err = refused(&backend).await;
    assert!(err.contains("no genesis is bound"), "{err}");
}

#[tokio::test]
async fn a_store_without_an_identity_serves_nothing() {
    let backend = node_on(&genesis_of("other"));
    answer(&backend, Answer::Nothing);
    let err = refused(&backend).await;
    assert!(
        err.contains("chain identity unavailable: the store records none"),
        "{err}"
    );
}

#[tokio::test]
async fn a_stored_identity_that_differs_from_the_bound_chain_serves_nothing() {
    let doc = doc();
    let dev = Genesis::dev();
    let bound = chain_identity(&dev);
    let twin = unhex32(doc["prefix_twin"]["chain_id"].as_str().unwrap());
    // The twin shares the 8 bytes the P2P identifiers carry, and no more.
    assert_eq!(twin[..8], bound.chain_id.0[..8]);
    assert_ne!(twin, bound.chain_id.0);
    let mut last_byte = bound.chain_id.0;
    last_byte[31] ^= 1;
    let mut hash_bit = bound.genesis_hash.0;
    hash_bit[0] ^= 0x80;
    let other = chain_identity(&genesis_of("other"));
    let cases = [
        (
            "chain_id equal in its P2P prefix",
            ChainIdentity {
                chain_id: ChainId(twin),
                ..bound
            },
        ),
        (
            "chain_id differing in its last byte",
            ChainIdentity {
                chain_id: ChainId(last_byte),
                ..bound
            },
        ),
        (
            "genesis_hash differing in one bit",
            ChainIdentity {
                genesis_hash: Hash(hash_bit),
                ..bound
            },
        ),
        ("another chain entirely", other),
    ];
    assert_eq!(cases.len(), 4);
    let backend = node_on(&dev);
    for (name, stored) in cases {
        assert_ne!(stored, bound, "{name}");
        answer(&backend, Answer::This(stored));
        let err = refused(&backend).await;
        assert!(err.contains("chain identity inconsistent"), "{name}: {err}");
    }
    // And with the stored identity back, the bound chain is served again.
    answer(&backend, Answer::Stored);
    assert_eq!(
        RpcBackend::get_chain_info(&backend).await.unwrap().to_json(),
        doc["chains"]["dev"]["result"]
    );
}

#[tokio::test]
async fn a_storage_failure_serves_nothing() {
    let backend = node_on(&genesis_of("other"));
    answer(&backend, Answer::Fails);
    let err = refused(&backend).await;
    assert!(err.contains("storage error"), "{err}");
    assert!(!err.contains("0x"), "no identity in the error: {err}");
}
