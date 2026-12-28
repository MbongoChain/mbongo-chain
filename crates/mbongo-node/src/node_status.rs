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

/// What this node saw happen to a transaction that it does not hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fate {
    /// Left this node's mempool, and was not in a block.
    Evicted(&'static str),
    /// Sent to the producer, once or more.
    Sent(Attempts),
}

/// Every attempt to forward one transaction, taken together. What one attempt
/// proves about itself says nothing about the others, so a failure never
/// erases an earlier doubt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Attempts {
    /// When the producer last said that it has it, as a Unix time.
    accepted_at: Option<u64>,
    /// Attempts with no end yet.
    running: u32,
    /// An attempt ended with no way to know what the producer did.
    doubt: bool,
    /// How the last attempt that the producer did not accept ended.
    failure: Option<SubmitFailure>,
}

/// What [`Activity`] answers about a transaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Known {
    Evicted(&'static str),
    Forwarded(u64),
    /// The producer may or may not have it.
    OutcomeUnknown,
    /// No attempt reached its admission, or it refused.
    ForwardFailed(SubmitFailure),
}

impl Attempts {
    fn known(&self) -> Option<Known> {
        match (self.accepted_at, self.failure) {
            (Some(at), _) => Some(Known::Forwarded(at)),
            _ if self.doubt || self.running > 0 => Some(Known::OutcomeUnknown),
            (None, Some(failure)) => Some(Known::ForwardFailed(failure)),
            (None, None) => None,
        }
    }
}

#[derive(Default)]
struct Record {
    /// How long a transaction is remembered.
    keep: Duration,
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
    /// The height and hash of the last tip that was asked for.
    tip: Mutex<Option<(u64, Hash)>>,
}

impl Activity {
    /// Remembers for the time a transaction may stay pending, and a little
    /// more: after that, the producer cannot still hold it.
    pub(crate) fn new(mempool_ttl: Duration) -> Self {
        Self {
            record: Mutex::new(Record {
                keep: mempool_ttl.saturating_add(GRACE),
                ..Record::default()
            }),
            tip: Mutex::default(),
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

    /// A forward of `hash` begins. Until [`Attempt::ended`], its outcome is
    /// unknown, and it stays so if the attempt is dropped without an end: the
    /// client went away, and nobody read the producer's answer.
    pub(crate) fn forwarding(&self, hash: Hash, now: Instant) -> Attempt<'_> {
        self.record().attempts(hash, now, |a| a.running = a.running.saturating_add(1));
        Attempt {
            activity: self,
            hash,
            ended: false,
        }
    }

    /// How many peers are connected, and the highest height one of them
    /// reported. A report proves nothing about the chain.
    pub(crate) fn peers(&self, connected: usize, highest_reported: Option<u64>) {
        let mut record = self.record();
        record.peers = connected;
        record.peer_height = highest_reported;
    }

    fn known(&self, hash: &Hash, now: Instant) -> Option<Known> {
        let record = self.record();
        let (fate, at) = record.fates.get(hash)?;
        if now.saturating_duration_since(*at) > record.keep {
            return None;
        }
        match fate {
            Fate::Evicted(reason) => Some(Known::Evicted(reason)),
            Fate::Sent(attempts) => attempts.known(),
        }
    }
}

/// One forward that has begun.
pub(crate) struct Attempt<'a> {
    activity: &'a Activity,
    hash: Hash,
    ended: bool,
}

impl Attempt<'_> {
    /// The forward ended with `result`, at `unix_time`.
    pub(crate) fn ended<T>(
        mut self,
        result: &Result<T, BackendError>,
        unix_time: u64,
        now: Instant,
    ) {
        self.ended = true;
        let failure = result.as_ref().err().map(BackendError::submit_failure);
        // The producer holds it in a block, and says so by refusing it again.
        let accepted = matches!(failure, None | Some(SubmitFailure::AlreadyIncluded));
        let doubt = matches!(
            failure,
            Some(SubmitFailure::OutcomeUnknown | SubmitFailure::BadResponse)
        );
        let mut record = self.activity.record();
        let outcome = failure.map_or("accepted", SubmitFailure::as_str);
        *record.forwards.entry(outcome).or_default() += 1;
        if accepted {
            record.last_forwarded_at = Some(unix_time);
        }
        record.attempts(self.hash, now, |a| {
            a.running = a.running.saturating_sub(1);
            a.doubt |= doubt;
            if accepted {
                a.accepted_at = Some(unix_time);
            } else {
                a.failure = failure;
            }
        });
    }
}

impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        if !self.ended {
            let mut record = self.activity.record();
            record.attempts(self.hash, Instant::now(), |a| {
                a.running = a.running.saturating_sub(1);
                a.doubt = true;
            });
        }
    }
}

impl Record {
    fn remember(&mut self, hash: Hash, fate: Fate, now: Instant) {
        if let Some(known) = self.fates.get_mut(&hash) {
            *known = (fate, now);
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

    /// Changes what is remembered of the attempts to forward `hash`.
    fn attempts(&mut self, hash: Hash, now: Instant, change: impl FnOnce(&mut Attempts)) {
        let (mut attempts, at) = match self.fates.get(&hash) {
            // Too old to be told, so too old to stand in the way of what is new.
            Some((Fate::Sent(old), at)) if now.saturating_duration_since(*at) > self.keep => {
                let running = old.running;
                let nothing = Attempts::default();
                (Attempts { running, ..nothing }, now)
            }
            Some((Fate::Sent(attempts), at)) => (*attempts, *at),
            _ => (Attempts::default(), now),
        };
        let before = attempts.accepted_at;
        change(&mut attempts);
        // Once accepted, a failure does not make the memory last longer.
        let renewed = before.is_none() || attempts.accepted_at != before;
        let at = if renewed { now } else { at };
        self.remember(hash, Fate::Sent(attempts), at);
    }
}

fn by_name(counts: &BTreeMap<&'static str, u64>) -> BTreeMap<String, u64> {
    counts.iter().map(|(name, n)| ((*name).to_string(), *n)).collect()
}

impl<S: Storage> NodeBackend<S> {
    /// The height and hash of the last committed block.
    ///
    /// Storage keeps no hash that can be read without the block, and a block can
    /// be megabytes. So it is read once for each height, however many callers
    /// there are: the lock is held meanwhile, and a committed block never
    /// changes.
    fn tip(&self) -> Result<(u64, Hash), ApiError> {
        // The cause goes to the log. The caller may be anyone.
        let unreadable = |e: String| {
            log::warn!("status: cannot read the chain tip: {e}");
            ApiError::Internal("storage error".to_string())
        };
        let mut known = self.activity.tip.lock().unwrap_or_else(PoisonError::into_inner);
        let height = self.storage.get_latest_height().map_err(|e| unreadable(e.to_string()))?;
        if let Some(tip) = known.filter(|(at, _)| *at == height) {
            return Ok(tip);
        }
        let head = self
            .storage
            .get_block_by_height(height)
            .map_err(|e| unreadable(e.to_string()))?
            .ok_or_else(|| unreadable(format!("no block at height {height}")))?;
        let tip = (height, compute_block_hash(&head));
        *known = Some(tip);
        Ok(tip)
    }

    /// See [`mbongo_api::rest::ApiBackend::node_status`].
    pub(super) async fn status_now(&self) -> Result<NodeStatus, ApiError> {
        let (height, head_hash) = self.tip()?;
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
            head_hash: head_hash.to_string(),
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
        } else if let Some(known) = self.activity.known(hash, Instant::now()) {
            let (status, reason) = match known {
                Known::Evicted(reason) => ("evicted", Some(reason)),
                Known::Forwarded(at) => {
                    answer.forwarded_at = Some(at);
                    ("forwarded", None)
                }
                Known::OutcomeUnknown => ("outcome_unknown", None),
                Known::ForwardFailed(failure) => ("forward_failed", Some(failure.as_str())),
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
