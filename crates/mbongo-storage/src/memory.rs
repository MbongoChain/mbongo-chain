//! In-memory storage backend backed by `HashMap`.
//!
//! Suitable for testing and short-lived node instances.

use std::collections::HashMap;
use std::sync::RwLock;

use parity_scale_codec::{Decode, Encode};

use mbongo_core::{Account, Address, Block, Hash, Transaction};

use crate::storage::{
    check_identity_write, decode_tx_location, encode_tx_location, identity_from, BatchOp,
    ChainIdentity, Durability, Storage, StorageError, CHAIN_ID_KEY, GENESIS_HASH_KEY,
};

/// In-memory storage that keeps all data in a `HashMap<Vec<u8>, Vec<u8>>`.
///
/// Thread-safe via interior `RwLock`.
pub struct InMemoryStorage {
    accounts: RwLock<HashMap<Vec<u8>, Vec<u8>>>,
    blocks: RwLock<HashMap<Vec<u8>, Vec<u8>>>,
    transactions: RwLock<HashMap<Vec<u8>, Vec<u8>>>,
    /// Maps height (big-endian u64 bytes) → block hash (32 bytes).
    height_index: RwLock<HashMap<Vec<u8>, Vec<u8>>>,
    /// Maps tx sequence number (big-endian u64 bytes) → tx hash (32 bytes).
    tx_seq_index: RwLock<HashMap<Vec<u8>, Vec<u8>>>,
    /// Stores metadata values under fixed keys.
    meta: RwLock<HashMap<Vec<u8>, Vec<u8>>>,
    /// Maps task id (32 bytes) → opaque receipt bytes.
    receipts: RwLock<HashMap<Vec<u8>, Vec<u8>>>,
    /// Maps task id (32 bytes) → opaque compute task bytes.
    tasks: RwLock<HashMap<Vec<u8>, Vec<u8>>>,
    /// Maps transaction hash (32 bytes) → location (12 bytes: height `u64`
    /// big-endian, position `u32` big-endian), RFC 0007 §3.
    tx_locations: RwLock<HashMap<Vec<u8>, Vec<u8>>>,
}

impl InMemoryStorage {
    /// Creates a new empty in-memory store.
    #[must_use]
    pub fn new() -> Self {
        Self {
            accounts: RwLock::new(HashMap::new()),
            blocks: RwLock::new(HashMap::new()),
            transactions: RwLock::new(HashMap::new()),
            height_index: RwLock::new(HashMap::new()),
            tx_seq_index: RwLock::new(HashMap::new()),
            meta: RwLock::new(HashMap::new()),
            receipts: RwLock::new(HashMap::new()),
            tasks: RwLock::new(HashMap::new()),
            tx_locations: RwLock::new(HashMap::new()),
        }
    }
}

#[cfg(test)]
impl InMemoryStorage {
    /// Writes `value` under `key`, unchecked, in the map that stands for the
    /// RocksDB column family `family`. Tests only: how a corrupt value is
    /// staged.
    pub(crate) fn put_raw(&self, family: &str, key: &[u8], value: &[u8]) {
        let map = match family {
            "accounts" => &self.accounts,
            "blocks" => &self.blocks,
            "transactions" => &self.transactions,
            "height_index" => &self.height_index,
            "tx_seq_index" => &self.tx_seq_index,
            "meta" => &self.meta,
            "receipts" => &self.receipts,
            "tasks" => &self.tasks,
            "tx_locations" => &self.tx_locations,
            other => panic!("no map {other}"),
        };
        map.write().unwrap().insert(key.to_vec(), value.to_vec());
    }
}

impl Default for InMemoryStorage {
    fn default() -> Self {
        Self::new()
    }
}

impl Storage for InMemoryStorage {
    fn get_account(&self, address: &Address) -> Result<Option<Account>, StorageError> {
        let map = self.accounts.read().map_err(|_| StorageError::Database)?;
        match map.get(&address.0.to_vec()) {
            Some(bytes) => {
                let account =
                    Account::decode(&mut &bytes[..]).map_err(|_| StorageError::Serialization)?;
                Ok(Some(account))
            }
            None => Ok(None),
        }
    }

    fn put_account(&self, address: &Address, account: &Account) -> Result<(), StorageError> {
        let mut map = self.accounts.write().map_err(|_| StorageError::Database)?;
        map.insert(address.0.to_vec(), account.encode());
        Ok(())
    }

    fn get_block(&self, hash: &Hash) -> Result<Option<Block>, StorageError> {
        let map = self.blocks.read().map_err(|_| StorageError::Database)?;
        match map.get(&hash.0.to_vec()) {
            Some(bytes) => {
                let block =
                    Block::decode(&mut &bytes[..]).map_err(|_| StorageError::Serialization)?;
                Ok(Some(block))
            }
            None => Ok(None),
        }
    }

    fn put_block(&self, hash: &Hash, block: &Block) -> Result<(), StorageError> {
        let mut map = self.blocks.write().map_err(|_| StorageError::Database)?;
        map.insert(hash.0.to_vec(), block.encode());
        Ok(())
    }

    fn get_transaction(&self, hash: &Hash) -> Result<Option<Transaction>, StorageError> {
        let map = self.transactions.read().map_err(|_| StorageError::Database)?;
        match map.get(&hash.0.to_vec()) {
            Some(bytes) => {
                let tx = Transaction::decode(&mut &bytes[..])
                    .map_err(|_| StorageError::Serialization)?;
                Ok(Some(tx))
            }
            None => Ok(None),
        }
    }

    fn put_transaction(&self, hash: &Hash, tx: &Transaction) -> Result<(), StorageError> {
        let mut map = self.transactions.write().map_err(|_| StorageError::Database)?;
        map.insert(hash.0.to_vec(), tx.encode());
        Ok(())
    }

    fn get_block_by_height(&self, height: u64) -> Result<Option<Block>, StorageError> {
        let idx = self.height_index.read().map_err(|_| StorageError::Database)?;
        let key = height.to_be_bytes().to_vec();
        let hash_bytes = match idx.get(&key) {
            Some(b) => b.clone(),
            None => return Ok(None),
        };
        drop(idx);
        let mut arr = [0u8; 32];
        arr.copy_from_slice(&hash_bytes);
        let hash = Hash(arr);
        self.get_block(&hash)
    }

    fn put_block_height_index(&self, height: u64, hash: Hash) -> Result<(), StorageError> {
        let mut idx = self.height_index.write().map_err(|_| StorageError::Database)?;
        idx.insert(height.to_be_bytes().to_vec(), hash.0.to_vec());
        drop(idx);

        // Update latest height if this height is greater.
        let mut meta = self.meta.write().map_err(|_| StorageError::Database)?;
        let current = meta
            .get(b"latest_height".as_ref())
            .map(|b| {
                let mut arr = [0u8; 8];
                arr.copy_from_slice(b);
                u64::from_be_bytes(arr)
            })
            .unwrap_or(0);
        if height > current {
            meta.insert(b"latest_height".to_vec(), height.to_be_bytes().to_vec());
        }
        Ok(())
    }

    fn get_latest_height(&self) -> Result<u64, StorageError> {
        let meta = self.meta.read().map_err(|_| StorageError::Database)?;
        match meta.get(b"latest_height".as_ref()) {
            Some(b) => {
                let mut arr = [0u8; 8];
                arr.copy_from_slice(b);
                Ok(u64::from_be_bytes(arr))
            }
            None => Ok(0),
        }
    }

    fn next_tx_seq(&self) -> Result<u64, StorageError> {
        let mut meta = self.meta.write().map_err(|_| StorageError::Database)?;
        let current = meta
            .get(b"tx_seq".as_ref())
            .map(|b| {
                let mut arr = [0u8; 8];
                arr.copy_from_slice(b);
                u64::from_be_bytes(arr)
            })
            .unwrap_or(0);
        let next = current + 1;
        meta.insert(b"tx_seq".to_vec(), next.to_be_bytes().to_vec());
        Ok(next)
    }

    fn put_tx_seq_index(&self, seq: u64, hash: &Hash) -> Result<(), StorageError> {
        let mut idx = self.tx_seq_index.write().map_err(|_| StorageError::Database)?;
        idx.insert(seq.to_be_bytes().to_vec(), hash.0.to_vec());
        Ok(())
    }

    fn get_tx_hash_by_seq(&self, seq: u64) -> Result<Option<Hash>, StorageError> {
        let idx = self.tx_seq_index.read().map_err(|_| StorageError::Database)?;
        match idx.get(&seq.to_be_bytes().to_vec()) {
            Some(b) => {
                let mut arr = [0u8; 32];
                arr.copy_from_slice(b);
                Ok(Some(Hash(arr)))
            }
            None => Ok(None),
        }
    }

    fn get_last_included_tx_seq(&self) -> Result<u64, StorageError> {
        let meta = self.meta.read().map_err(|_| StorageError::Database)?;
        match meta.get(b"last_included_tx_seq".as_ref()) {
            Some(b) => {
                let mut arr = [0u8; 8];
                arr.copy_from_slice(b);
                Ok(u64::from_be_bytes(arr))
            }
            None => Ok(0),
        }
    }

    fn set_last_included_tx_seq(&self, seq: u64) -> Result<(), StorageError> {
        let mut meta = self.meta.write().map_err(|_| StorageError::Database)?;
        meta.insert(b"last_included_tx_seq".to_vec(), seq.to_be_bytes().to_vec());
        Ok(())
    }

    fn has_receipt(&self, task_id: &[u8; 32]) -> Result<bool, StorageError> {
        let map = self.receipts.read().map_err(|_| StorageError::Database)?;
        Ok(map.contains_key(task_id.as_slice()))
    }

    fn get_receipt(&self, task_id: &[u8; 32]) -> Result<Option<Vec<u8>>, StorageError> {
        let map = self.receipts.read().map_err(|_| StorageError::Database)?;
        Ok(map.get(task_id.as_slice()).cloned())
    }

    fn has_task(&self, task_id: &[u8; 32]) -> Result<bool, StorageError> {
        let map = self.tasks.read().map_err(|_| StorageError::Database)?;
        Ok(map.contains_key(task_id.as_slice()))
    }

    fn get_task(&self, task_id: &[u8; 32]) -> Result<Option<Vec<u8>>, StorageError> {
        let map = self.tasks.read().map_err(|_| StorageError::Database)?;
        Ok(map.get(task_id.as_slice()).cloned())
    }

    fn get_tx_location(&self, hash: &Hash) -> Result<Option<(u64, u32)>, StorageError> {
        let map = self.tx_locations.read().map_err(|_| StorageError::Database)?;
        map.get(hash.0.as_slice())
            .map(Vec::as_slice)
            .map(decode_tx_location)
            .transpose()
    }

    fn chain_identity(&self) -> Result<Option<ChainIdentity>, StorageError> {
        let meta = self.meta.read().map_err(|_| StorageError::Database)?;
        identity_from(
            meta.get(CHAIN_ID_KEY).map(Vec::as_slice),
            meta.get(GENESIS_HASH_KEY).map(Vec::as_slice),
        )
    }

    /// Nothing here outlives the process, so both durabilities are the same.
    fn write_batch_with(
        &self,
        ops: Vec<BatchOp>,
        _durability: Durability,
    ) -> Result<(), StorageError> {
        // Acquire all locks up front to guarantee atomicity.
        let mut accounts = self.accounts.write().map_err(|_| StorageError::Database)?;
        let mut blocks = self.blocks.write().map_err(|_| StorageError::Database)?;
        let mut transactions = self.transactions.write().map_err(|_| StorageError::Database)?;
        let mut height_index = self.height_index.write().map_err(|_| StorageError::Database)?;
        let mut tx_seq_index = self.tx_seq_index.write().map_err(|_| StorageError::Database)?;
        let mut meta = self.meta.write().map_err(|_| StorageError::Database)?;
        let mut receipts = self.receipts.write().map_err(|_| StorageError::Database)?;
        let mut tasks = self.tasks.write().map_err(|_| StorageError::Database)?;
        let mut tx_locations = self.tx_locations.write().map_err(|_| StorageError::Database)?;

        // An identity is checked against the stored one before anything is
        // written, so a refused batch writes nothing.
        let stored = identity_from(
            meta.get(CHAIN_ID_KEY).map(Vec::as_slice),
            meta.get(GENESIS_HASH_KEY).map(Vec::as_slice),
        )?;
        for op in &ops {
            if let BatchOp::PutChainIdentity(new) = op {
                check_identity_write(stored, new)?;
            }
        }

        let mut max_height: Option<u64> = None;

        for op in ops {
            match op {
                BatchOp::PutAccount(address, account) => {
                    accounts.insert(address.0.to_vec(), account.encode());
                }
                BatchOp::PutBlock(hash, block) => {
                    blocks.insert(hash.0.to_vec(), block.encode());
                }
                BatchOp::PutTransaction(hash, tx) => {
                    transactions.insert(hash.0.to_vec(), tx.encode());
                }
                BatchOp::PutBlockHeightIndex(height, hash) => {
                    height_index.insert(height.to_be_bytes().to_vec(), hash.0.to_vec());
                    max_height = Some(match max_height {
                        Some(h) if h >= height => h,
                        _ => height,
                    });
                }
                BatchOp::PutTxSeqIndex(seq, hash) => {
                    tx_seq_index.insert(seq.to_be_bytes().to_vec(), hash.0.to_vec());
                }
                BatchOp::SetTxSeq(seq) => {
                    meta.insert(b"tx_seq".to_vec(), seq.to_be_bytes().to_vec());
                }
                BatchOp::SetLastIncludedTxSeq(seq) => {
                    meta.insert(b"last_included_tx_seq".to_vec(), seq.to_be_bytes().to_vec());
                }
                BatchOp::PutReceipt(task_id, bytes) => {
                    receipts.insert(task_id.to_vec(), bytes);
                }
                BatchOp::PutTask(task_id, bytes) => {
                    tasks.insert(task_id.to_vec(), bytes);
                }
                BatchOp::PutChainIdentity(identity) => {
                    meta.insert(CHAIN_ID_KEY.to_vec(), identity.chain_id.0.to_vec());
                    meta.insert(GENESIS_HASH_KEY.to_vec(), identity.genesis_hash.0.to_vec());
                }
                BatchOp::PutTxLocation(hash, height, position) => {
                    tx_locations.insert(
                        hash.0.to_vec(),
                        encode_tx_location(height, position).to_vec(),
                    );
                }
            }
        }

        // Update latest_height if any height index entries were written.
        if let Some(height) = max_height {
            let current = meta
                .get(b"latest_height".as_ref())
                .map(|b| {
                    let mut arr = [0u8; 8];
                    arr.copy_from_slice(b);
                    u64::from_be_bytes(arr)
                })
                .unwrap_or(0);
            if height > current {
                meta.insert(b"latest_height".to_vec(), height.to_be_bytes().to_vec());
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A failing batch must write nothing. write_batch acquires all locks
    /// up front; poisoning the accounts lock makes acquisition fail before
    /// any map is mutated, so the receipt op must not be applied.
    #[test]
    fn write_batch_failure_writes_no_receipt() {
        let store = InMemoryStorage::new();
        let task_id = [0x5Au8; 32];

        // Poison the accounts lock from another thread.
        std::thread::scope(|s| {
            let handle = s.spawn(|| {
                let _guard = store.accounts.write().unwrap();
                panic!("poison accounts lock");
            });
            assert!(handle.join().is_err());
        });

        let tx_hash = Hash([0x5Bu8; 32]);
        let result = store.write_batch(vec![
            BatchOp::PutReceipt(task_id, vec![1, 2, 3]),
            BatchOp::PutTask(task_id, vec![4, 5, 6]),
            BatchOp::PutTxLocation(tx_hash, 1, 0),
        ]);
        assert!(result.is_err(), "batch must fail with a poisoned lock");
        assert_eq!(store.get_tx_location(&tx_hash).unwrap(), None);

        // The receipts and tasks maps are untouched: the failed batch
        // wrote nothing.
        assert!(!store.has_receipt(&task_id).unwrap());
        assert!(store.get_receipt(&task_id).unwrap().is_none());
        assert!(!store.has_task(&task_id).unwrap());
        assert!(store.get_task(&task_id).unwrap().is_none());
    }
}
