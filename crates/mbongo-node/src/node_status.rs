//! What this node can say about itself and about a transaction (S3 PR 4,
//! `docs/architecture/NODE_STATUS_ENDPOINTS.md`).
//!
//! Every answer is about this node, now. Nothing here asks another node, and
//! nothing here is written to storage: the memory below is bounded, and a
//! restart empties it.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use mbongo_api::rest::{ApiError, MempoolStatus, NodeStatus, TransactionStatus};
use mbongo_core::Hash;
use mbongo_network::rpc::{BackendError, SubmitFailure};
use mbongo_storage::Storage;

use super::{compute_block_hash, NodeBackend};
use crate::mempool::{Eviction, EvictionReason};

/// Transactions remembered after they left this node, oldest out first.
pub(crate) const MAX_REMEMBERED: usize = 4096;
/// How much longer than the mempool's own limit one is remembered.
const GRACE: Duration = Duration::from_secs(600);

/// The last thing this node saw happen to a transaction that it does not hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fate {
    /// Left this node's mempool, and was not in a block.
    Evicted(&'static str),
    /// The producer accepted it, at this Unix time.
    Forwarded(u64),
    /// No attempt through this node was accepted. The last one ended so.
    ForwardFailed(SubmitFailure),
}

#[derive(Default)]
struct Record {
    fates: HashMap<Hash, (Fate, Instant)>,
    /// The same hashes, oldest first.
    order: VecDeque<Hash>,
    evictions: BTreeMap<&'static str, u64>,
    forwards: BTreeMap<&'static str, u64>,
    last_forwarded_at: Option<u64>,
    peers: usize,
    peer_height: Option<u64>,
}

/// This node's memory of recent events. Shared by every clone of the backend,
/// and never held across an `.await`.
pub(crate) struct Activity {
    record: Mutex<Record>,
    /// How long a transaction is remembered.
    keep: Duration,
}

impl Activity {
    /// Remembers for the time a transaction may stay pending, and a little
    /// more: after that, the producer cannot still hold it.
    pub(crate) fn new(mempool_ttl: Duration) -> Self {
        Self {
            record: Mutex::default(),
            keep: mempool_ttl.saturating_add(GRACE),
        }
    }

    fn record(&self) -> MutexGuard<'_, Record> {
        // Counts and labels only: what a panic left is still usable.
        self.record.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Transactions that left the mempool. The included ones are in storage.
    pub(crate) fn evicted(&self, evictions: &[Eviction], now: Instant) {
        let mut record = self.record();
        for eviction in evictions {
            let reason = match eviction.reason {
                EvictionReason::Included => continue,
                EvictionReason::StaleNonce => "stale_nonce",
                EvictionReason::Superseded => "superseded",
                EvictionReason::Expired => "expired",
                EvictionReason::Dependent => "dependent",
                EvictionReason::Failed => "failed",
            };
            *record.evictions.entry(reason).or_default() += 1;
            record.remember(eviction.hash, Fate::Evicted(reason), now);
        }
    }

    /// A forward of `hash` begins. If nobody waits for its end, its outcome
    /// stays unknown, so that is what is remembered from now on.
    pub(crate) fn forwarding(&self, hash: Hash, now: Instant) {
        let unknown = Fate::ForwardFailed(SubmitFailure::OutcomeUnknown);
        self.record().remember(hash, unknown, now);
    }

    /// The forward of `hash` ended at `unix_time`.
    pub(crate) fn forwarded<T>(
        &self,
        hash: Hash,
        result: &Result<T, BackendError>,
        unix_time: u64,
        now: Instant,
    ) {
        let mut record = self.record();
        let (outcome, fate) = match result {
            Ok(_) => {
                record.last_forwarded_at = Some(unix_time);
                ("accepted", Fate::Forwarded(unix_time))
            }
            Err(e) => {
                let failure = e.submit_failure();
                (failure.as_str(), Fate::ForwardFailed(failure))
            }
        };
        *record.forwards.entry(outcome).or_default() += 1;
        record.remember(hash, fate, now);
    }

    /// How many peers are connected, and the highest height one of them
    /// reported. A report proves nothing about the chain.
    pub(crate) fn peers(&self, connected: usize, highest_reported: Option<u64>) {
        let mut record = self.record();
        record.peers = connected;
        record.peer_height = highest_reported;
    }

    fn fate_of(&self, hash: &Hash, now: Instant) -> Option<Fate> {
        let record = self.record();
        let (fate, at) = record.fates.get(hash)?;
        (now.saturating_duration_since(*at) <= self.keep).then_some(*fate)
    }
}

impl Record {
    fn remember(&mut self, hash: Hash, fate: Fate, now: Instant) {
        if let Some((known, at)) = self.fates.get_mut(&hash) {
            // The producer had it: a later failure does not undo that.
            let failed = matches!(fate, Fate::ForwardFailed(_));
            if !(failed && matches!(known, Fate::Forwarded(_))) {
                (*known, *at) = (fate, now);
            }
            return;
        }
        if self.order.len() >= MAX_REMEMBERED {
            if let Some(oldest) = self.order.pop_front() {
                self.fates.remove(&oldest);
            }
        }
        self.fates.insert(hash, (fate, now));
        self.order.push_back(hash);
    }
}

fn by_name(counts: &BTreeMap<&'static str, u64>) -> BTreeMap<String, u64> {
    counts.iter().map(|(name, n)| ((*name).to_string(), *n)).collect()
}

impl<S: Storage> NodeBackend<S> {
    /// See [`mbongo_api::rest::ApiBackend::node_status`].
    pub(super) async fn status_now(&self) -> Result<NodeStatus, ApiError> {
        // The cause goes to the log. The caller may be anyone.
        let unreadable = |e: String| {
            log::warn!("status: cannot read the chain tip: {e}");
            ApiError::Internal("storage error".to_string())
        };
        let height = self.storage.get_latest_height().map_err(|e| unreadable(e.to_string()))?;
        let head = self
            .storage
            .get_block_by_height(height)
            .map_err(|e| unreadable(e.to_string()))?
            .ok_or_else(|| unreadable(format!("no block at height {height}")))?;
        let mempool = {
            let pool = self.mempool.read().await;
            MempoolStatus {
                pending: pool.len() as u64,
                max_pending: pool.max_pending() as u64,
            }
        };
        let record = self.activity.record();
        let not_ready = if self.is_producer {
            self.gate.blocked_by(tokio::time::Instant::now())
        } else {
            (record.peers == 0).then_some("no_peers")
        };
        Ok(NodeStatus {
            role: if self.is_producer {
                "producer"
            } else {
                "follower"
            }
            .to_string(),
            ready: not_ready.is_none(),
            not_ready: not_ready.into_iter().map(str::to_string).collect(),
            accepts_transactions: self.is_producer || self.forwarder.is_some(),
            height,
            head_hash: compute_block_hash(&head).to_string(),
            peers: record.peers as u64,
            unverified_peer_height: record.peer_height,
            mempool,
            evictions: by_name(&record.evictions),
            forwards: by_name(&record.forwards),
            last_forwarded_at: record.last_forwarded_at,
        })
    }

    /// See [`mbongo_api::rest::ApiBackend::transaction_status`].
    pub(super) async fn transaction_status_now(
        &self,
        hash: &Hash,
    ) -> Result<TransactionStatus, ApiError> {
        // The mempool first. A commit writes the block before it clears the
        // pool, so a transaction that has left the pool for a block is in
        // storage by the time storage is read.
        let pending = self.mempool.read().await.contains_hash(hash);
        let included = self
            .storage
            .get_transaction(hash)
            .map_err(|e| {
                log::warn!("status: cannot read transaction {hash}: {e}");
                ApiError::Internal("storage error".to_string())
            })?
            .is_some();
        let mut answer = TransactionStatus {
            hash: hash.to_string(),
            status: "unknown".to_string(),
            reason: None,
            forwarded_at: None,
        };
        if included {
            answer.status = "included".to_string();
        } else if pending {
            answer.status = "pending".to_string();
        } else if let Some(fate) = self.activity.fate_of(hash, Instant::now()) {
            let (status, reason) = match fate {
                Fate::Evicted(reason) => ("evicted", Some(reason)),
                Fate::Forwarded(at) => {
                    answer.forwarded_at = Some(at);
                    ("forwarded", None)
                }
                Fate::ForwardFailed(failure) => ("forward_failed", Some(failure.as_str())),
            };
            answer.status = status.to_string();
            answer.reason = reason.map(str::to_string);
        }
        Ok(answer)
    }
}

#[cfg(test)]
#[path = "node_status_tests.rs"]
mod tests;
