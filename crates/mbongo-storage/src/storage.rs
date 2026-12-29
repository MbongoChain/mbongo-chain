//! Storage trait and error types for Mbongo Chain persistence.

use mbongo_core::{Account, Address, Block, ChainId, Hash, Transaction};

/// Errors returned by storage operations.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    /// An error occurred in the underlying database engine.
    #[error("Database error")]
    Database,
    /// Serialization or deserialization failed.
    #[error("Serialization error")]
    Serialization,
    /// The on-disk schema is unknown or unsupported (RFC 0002 §5).
    #[error("Schema error: {0}")]
    Schema(String),
}

/// A single atomic operation within a [`Storage::write_batch`] call.
pub enum BatchOp {
    /// Persist an account keyed by address.
    PutAccount(Address, Account),
    /// Persist a block keyed by its hash.
    PutBlock(Hash, Block),
    /// Persist a transaction keyed by its hash.
    PutTransaction(Hash, Transaction),
    /// Store a mapping from block height to block hash and update latest height.
    PutBlockHeightIndex(u64, Hash),
    /// Store a mapping from sequence number to transaction hash.
    PutTxSeqIndex(u64, Hash),
    /// Set the transaction sequence counter to a specific value.
    SetTxSeq(u64),
    /// Set the last transaction sequence number included in a block.
    SetLastIncludedTxSeq(u64),
    /// Persist an anchored receipt keyed by its 32-byte task id.
    /// The value bytes are opaque to the storage layer (RFC 0002 §4).
    PutReceipt([u8; 32], Vec<u8>),
    /// Persist a committed compute task keyed by its 32-byte task id.
    /// The value bytes are opaque to the storage layer (RFC 0005 §4).
    PutTask([u8; 32], Vec<u8>),
    /// Record the chain this store belongs to: its `chain_id` and genesis
    /// hash, both together (RFC 0006, storage schema 4). Written once, in the
    /// genesis batch.
    PutChainIdentity(ChainIdentity),
    /// Record where the transaction with this canonical hash was applied:
    /// the block height and its position in that block's body (RFC 0007 §3,
    /// storage schema 5). Written only in the batch of the block that
    /// applies it; there is no single-key writer for it.
    PutTxLocation(Hash, u64, u32),
}

/// Length of a stored transaction location: `height: u64` big-endian, then
/// `position: u32` big-endian (RFC 0007 §3).
pub(crate) const TX_LOCATION_LEN: usize = 12;

/// The stored value of a transaction location (RFC 0007 §3).
pub(crate) fn encode_tx_location(height: u64, position: u32) -> [u8; TX_LOCATION_LEN] {
    let mut out = [0u8; TX_LOCATION_LEN];
    out[..8].copy_from_slice(&height.to_be_bytes());
    out[8..].copy_from_slice(&position.to_be_bytes());
    out
}

/// Decodes a stored transaction location. A value of any length but
/// [`TX_LOCATION_LEN`] is corrupt: [`StorageError::Serialization`], never a
/// panic and never "absent" (RFC 0007 §4.2).
pub(crate) fn decode_tx_location(bytes: &[u8]) -> Result<(u64, u32), StorageError> {
    let value: &[u8; TX_LOCATION_LEN] =
        bytes.try_into().map_err(|_| StorageError::Serialization)?;
    let (height, position) = value.split_at(8);
    let height: [u8; 8] = height.try_into().map_err(|_| StorageError::Serialization)?;
    let position: [u8; 4] = position.try_into().map_err(|_| StorageError::Serialization)?;
    Ok((u64::from_be_bytes(height), u32::from_be_bytes(position)))
}

/// Decodes a stored big-endian `u64` (`latest_height`, `tx_seq`,
/// `last_included_tx_seq`). Any other length is corrupt:
/// [`StorageError::Serialization`].
pub(crate) fn decode_u64(bytes: &[u8]) -> Result<u64, StorageError> {
    let value: [u8; 8] = bytes.try_into().map_err(|_| StorageError::Serialization)?;
    Ok(u64::from_be_bytes(value))
}

/// Decodes a stored 32-byte hash (a `height_index` or `tx_seq_index`
/// value). Any other length is corrupt: [`StorageError::Serialization`].
pub(crate) fn decode_hash(bytes: &[u8]) -> Result<Hash, StorageError> {
    let value: [u8; 32] = bytes.try_into().map_err(|_| StorageError::Serialization)?;
    Ok(Hash(value))
}

/// A stored `u64` counter: absent is 0 (no block after the genesis, or no
/// transaction yet), present and 8 bytes is its value, anything else is
/// [`StorageError::Serialization`]. Absence and corruption never give the
/// same answer (RFC 0007 review finding R-1).
pub(crate) fn u64_or_zero(bytes: Option<&[u8]>) -> Result<u64, StorageError> {
    bytes.map_or(Ok(0), decode_u64)
}

/// The block indexed at one height, as stored and undecoded (RFC 0007 §4.2,
/// steps 4 and 5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredBlock {
    /// The hash stored in the height index. It is never computed from
    /// `bytes`: a caller compares the two.
    pub hash: Hash,
    /// The bytes stored under `hash`, or `None` if no block is stored there.
    pub bytes: Option<Vec<u8>>,
}

/// The chain a store belongs to (RFC 0006, storage schema 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChainIdentity {
    /// `BLAKE3("mbongo:chain-id:v1" || genesis file bytes)`.
    pub chain_id: ChainId,
    /// The hash of block 0, the genesis block that the genesis file derives.
    pub genesis_hash: Hash,
}

/// `meta` key of the chain id: 32 raw bytes (storage schema 4).
pub(crate) const CHAIN_ID_KEY: &[u8] = b"chain_id";
/// `meta` key of the genesis hash: 32 raw bytes (storage schema 4).
pub(crate) const GENESIS_HASH_KEY: &[u8] = b"genesis_hash";

/// The identity stored under [`CHAIN_ID_KEY`] and [`GENESIS_HASH_KEY`]: both
/// absent is none; both present with 32 bytes each is one; anything else is
/// refused.
pub(crate) fn identity_from(
    chain_id: Option<&[u8]>,
    genesis_hash: Option<&[u8]>,
) -> Result<Option<ChainIdentity>, StorageError> {
    match (chain_id, genesis_hash) {
        (None, None) => Ok(None),
        (Some(id), Some(hash)) => {
            let (Ok(id), Ok(hash)) = (<[u8; 32]>::try_from(id), <[u8; 32]>::try_from(hash)) else {
                return Err(StorageError::Schema(
                    "the stored chain identity is malformed: a value is not 32 bytes".to_string(),
                ));
            };
            Ok(Some(ChainIdentity {
                chain_id: ChainId(id),
                genesis_hash: Hash(hash),
            }))
        }
        _ => Err(StorageError::Schema(
            "the stored chain identity is partial: only one of chain_id and genesis_hash"
                .to_string(),
        )),
    }
}

/// Refuses a [`BatchOp::PutChainIdentity`] of `new` when `stored` is another
/// identity.
pub(crate) fn check_identity_write(
    stored: Option<ChainIdentity>,
    new: &ChainIdentity,
) -> Result<(), StorageError> {
    match stored {
        Some(stored) if stored != *new => Err(StorageError::Schema(format!(
            "this store belongs to chain {} (genesis {}); refusing to record chain {}",
            stored.chain_id,
            hex_of(&stored.genesis_hash),
            new.chain_id
        ))),
        _ => Ok(()),
    }
}

pub(crate) fn hex_of(hash: &Hash) -> String {
    use std::fmt::Write;
    hash.0.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// How durable a [`Storage::write_batch_with`] must be when it returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Durability {
    /// Written to the database; it may still be lost on a crash of the
    /// machine (in RocksDB, the write-ahead log is not synced). A crash of
    /// the process alone loses nothing.
    Buffered,
    /// On stable storage before the call returns (in RocksDB,
    /// `WriteOptions::set_sync(true)`). For writes that must not be lost once
    /// anyone has seen their effect: the genesis, and a block the authority
    /// produced, before it is broadcast (RFC 0006 §3).
    Synced,
}

/// Domain-oriented storage interface for Mbongo Chain state.
///
/// All implementations must serialize values before persisting and
/// deserialize them on retrieval. Keys are derived from the domain
/// identifiers ([`Address`] for accounts, [`Hash`] for blocks and
/// transactions).
pub trait Storage {
    /// Retrieve an account by address.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError`] on database or deserialization failure.
    fn get_account(&self, address: &Address) -> Result<Option<Account>, StorageError>;

    /// Persist an account keyed by address.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError`] on database or serialization failure.
    fn put_account(&self, address: &Address, account: &Account) -> Result<(), StorageError>;

    /// Retrieve a block by its hash.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError`] on database or deserialization failure.
    fn get_block(&self, hash: &Hash) -> Result<Option<Block>, StorageError>;

    /// Persist a block keyed by its hash.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError`] on database or serialization failure.
    fn put_block(&self, hash: &Hash, block: &Block) -> Result<(), StorageError>;

    /// Retrieve a transaction by its hash.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError`] on database or deserialization failure.
    fn get_transaction(&self, hash: &Hash) -> Result<Option<Transaction>, StorageError>;

    /// Persist a transaction keyed by its hash.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError`] on database or serialization failure.
    fn put_transaction(&self, hash: &Hash, tx: &Transaction) -> Result<(), StorageError>;

    /// Retrieve a block by its height via the height→hash index.
    ///
    /// # Errors
    ///
    /// [`StorageError::Serialization`] if the indexed value is not a 32-byte
    /// hash, or the block does not decode; [`StorageError::Database`] on
    /// database failure.
    fn get_block_by_height(&self, height: u64) -> Result<Option<Block>, StorageError>;

    /// Store a mapping from block height to block hash.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError`] on database or serialization failure.
    fn put_block_height_index(&self, height: u64, hash: Hash) -> Result<(), StorageError>;

    /// Return the latest persisted block height, or 0 if no blocks exist.
    ///
    /// Absent is 0: the state before any block after the genesis is indexed
    /// (the genesis is height 0). A stored value that is not 8 bytes is
    /// corrupt.
    ///
    /// # Errors
    ///
    /// [`StorageError::Serialization`] for a malformed stored value;
    /// [`StorageError::Database`] on database failure.
    fn get_latest_height(&self) -> Result<u64, StorageError>;

    /// Atomically increment the transaction sequence counter and return the new value.
    ///
    /// The first call returns 1.
    ///
    /// # Errors
    ///
    /// [`StorageError::Serialization`] if the stored counter is not 8 bytes;
    /// [`StorageError::Database`] on database failure.
    fn next_tx_seq(&self) -> Result<u64, StorageError>;

    /// Store a mapping from sequence number to transaction hash.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError`] on database failure.
    fn put_tx_seq_index(&self, seq: u64, hash: &Hash) -> Result<(), StorageError>;

    /// Retrieve a transaction hash by its sequence number.
    ///
    /// # Errors
    ///
    /// [`StorageError::Serialization`] if the stored value is not a 32-byte
    /// hash; [`StorageError::Database`] on database failure.
    fn get_tx_hash_by_seq(&self, seq: u64) -> Result<Option<Hash>, StorageError>;

    /// Return the last transaction sequence number included in a block, or 0 if none.
    ///
    /// # Errors
    ///
    /// [`StorageError::Serialization`] if the stored value is not 8 bytes;
    /// [`StorageError::Database`] on database failure.
    fn get_last_included_tx_seq(&self) -> Result<u64, StorageError>;

    /// Set the last transaction sequence number included in a block.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError`] on database failure.
    fn set_last_included_tx_seq(&self, seq: u64) -> Result<(), StorageError>;

    /// Return whether a receipt with the given task id has been anchored.
    ///
    /// The storage layer never decodes or validates receipt bytes; this is
    /// a pure key-existence check (RFC 0002 §4–5).
    ///
    /// # Errors
    ///
    /// Returns [`StorageError`] on database failure.
    fn has_receipt(&self, task_id: &[u8; 32]) -> Result<bool, StorageError>;

    /// Retrieve the opaque receipt bytes stored under the given task id.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError`] on database failure.
    fn get_receipt(&self, task_id: &[u8; 32]) -> Result<Option<Vec<u8>>, StorageError>;

    /// Return whether a compute task with the given task id has been
    /// committed.
    ///
    /// The storage layer never decodes or validates task bytes; this is a
    /// pure key-existence check (RFC 0005 §4).
    ///
    /// # Errors
    ///
    /// Returns [`StorageError`] on database failure.
    fn has_task(&self, task_id: &[u8; 32]) -> Result<bool, StorageError>;

    /// Retrieve the opaque task bytes stored under the given task id.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError`] on database failure.
    fn get_task(&self, task_id: &[u8; 32]) -> Result<Option<Vec<u8>>, StorageError>;

    /// Where the transaction with canonical hash `hash` was applied:
    /// `(block height, position in the block body)`, or `None` if this store
    /// holds no location for it (RFC 0007 §3, storage schema 5).
    ///
    /// The value is only what was stored. It is not checked against the
    /// block it names; a caller that returns it to anyone verifies it first
    /// (RFC 0007 §4.2).
    ///
    /// # Errors
    ///
    /// [`StorageError::Serialization`] if the stored value is not exactly 12
    /// bytes: a malformed location is never `None`.
    /// [`StorageError::Database`] on database failure.
    fn get_tx_location(&self, hash: &Hash) -> Result<Option<(u64, u32)>, StorageError>;

    /// The hash the height index holds for `height`, with the bytes stored
    /// for that block, or `None` if the index has no entry (RFC 0007 §4.2,
    /// steps 4 and 5).
    ///
    /// Nothing is decoded or checked: not that the bytes hash to that hash,
    /// nor that they are a block of that height. A missing block is not a
    /// missing index entry: it is a [`StoredBlock`] without bytes.
    ///
    /// # Errors
    ///
    /// [`StorageError::Serialization`] if the indexed value is not a 32-byte
    /// hash; [`StorageError::Database`] on database failure.
    fn get_stored_block(&self, height: u64) -> Result<Option<StoredBlock>, StorageError>;

    /// Apply a list of operations atomically, [`Durability::Buffered`].
    ///
    /// All operations succeed or all fail — no partial state is visible.
    /// In RocksDB this uses a `WriteBatch`; in-memory implementations
    /// acquire all locks and apply sequentially.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError`] on database or serialization failure.
    fn write_batch(&self, ops: Vec<BatchOp>) -> Result<(), StorageError> {
        self.write_batch_with(ops, Durability::Buffered)
    }

    /// Apply a list of operations atomically, as durable as `durability`
    /// asks: with [`Durability::Synced`] the batch is on stable storage when
    /// this returns `Ok`. Atomicity is the same for both.
    ///
    /// A [`BatchOp::PutChainIdentity`] is refused, and the whole batch with
    /// it, if the store already holds a different identity.
    ///
    /// A batch holding a [`BatchOp::PutBlockHeightIndex`] reads
    /// `latest_height` and raises it, never lowers it. That read and the
    /// write are not one atomic step, so two such batches written at once
    /// could interleave them: a caller that commits blocks writes them one at
    /// a time (the node's single writer; RFC 0007 review finding R-3). A
    /// malformed stored `latest_height` fails the batch, which then writes
    /// nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError`] on database or serialization failure; on a
    /// failure nothing of the batch is written.
    fn write_batch_with(
        &self,
        ops: Vec<BatchOp>,
        durability: Durability,
    ) -> Result<(), StorageError>;

    /// The chain this store belongs to (RFC 0006, storage schema 4), `None`
    /// before its genesis is written.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Schema`] if only part of an identity is
    /// stored, or a value has the wrong length; [`StorageError::Database`] on
    /// database failure.
    fn chain_identity(&self) -> Result<Option<ChainIdentity>, StorageError>;
}
