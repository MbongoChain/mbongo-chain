# RFC 0007 — Transaction Location Index and Read-only Lookup

**Status:** Released — sole-maintainer
**Governance mode:** SINGLE_MAINTAINER
**Accepted:** 2026-12-08; amendment 0007-A1, 2026-12-28 (#304)
**Implemented:** 2026-12-29 — index and storage schema 5 #303, `get_transaction_location` #371, SDK and Explorer #372
**Released:** 2027-01-01 — [PROTOCOL_LOCK_v0.5.md](../specs/PROTOCOL_LOCK_v0.5.md) (FROZEN); git tag `v0.5-devnet-stable` on `53e5c499`
**Accepted by:** @gkalombo21 (author)
**Independent Core Maintainer review:** unavailable — `E(R) = 0` at acceptance
**READY_FOR_REVIEW:** 2026-11-30T21:03:41Z (PR #302); cooling period completed 2026-12-07T21:03:41Z
**Author:** Gilbert Kalombo
**Created:** 2026-11-30
**Revised:** 2026-11-30 (adversarial review findings F-01 to F-11; see *Review record*)
**Tracking:** EXP-4B (no issue)
**Protocol version:** v0.5 → v0.5. No consensus, encoding, hashing, signing or P2P change.
Storage schema 4 → 5. One additive read-only RPC method, in the RPC version the gate of
§5.1 selects.
**Locked surfaces affected:** storage schema and `Storage` trait semantics
([`PROTOCOL_LOCK_v0.4.md`](../specs/PROTOCOL_LOCK_v0.4.md) §6, as carried to schema 4 by
[RFC 0006](0006-chain-identity-authenticated-blocks.md); [`CONTRIBUTION_TIERS.md`](../CONTRIBUTION_TIERS.md)
Tier 0 "key schemas"); the public RPC method set (Lock §8, [`rpc_v0.3.md`](../specs/rpc_v0.3.md) §9.1,
RFC 0006 §7)

> Nothing here authorizes implementation. The review status is on the pull request.
> Every reference to code is to `dev` at `7ce52bf2`, and describes what the code does
> today, not what this RFC proposes.

---

## Motivation

A canonical transaction hash, `BLAKE3(SCALE(Transaction))` with the signature
(`crates/mbongo-node/src/backend.rs:1375-1381`), is what `submit_transaction` returns and
what the SDK and the Explorer now compute. Nothing can resolve it to where the transaction
sits in the chain:

| Gap | Today | Consequence |
|---|---|---|
| Location | The `transactions` column family maps a hash to the transaction body only (`crates/mbongo-storage/src/rocksdb.rs:498-513`). No height, position or block hash is stored anywhere | A hash cannot be turned into a block reference without reading blocks one by one |
| RPC | No JSON-RPC method takes a transaction hash (`crates/mbongo-network/src/server.rs:123-233`) | A client must scan `get_block_by_height`, unbounded |
| REST | `GET /transactions/:hash` returns `block_hash` and `block_height` as `None`, always (`backend.rs:2032-2049`) | Its inclusion fields promise what it cannot deliver |

If we do nothing, transaction lookup stays positional: a user who holds only the hash
returned at submission cannot find the transaction.

---

## Scope

- [ ] Block/transaction SCALE encoding
- [ ] Hashing rules
- [ ] `apply_block` validity rules
- [x] Atomic `write_batch` requirement — relied on, unchanged; one new operation joins the block's batch
- [x] Storage trait semantics — one new batch operation, two new reads, schema 5. The reads
  are `get_tx_location` (EXP-4B1, §3) and the raw stored-block read (EXP-4B2, §4.2 steps 4
  and 5)
  *(Amendment 0007-A1)*
- [ ] P2P wire formats
- [ ] Protocol negotiation strings
- [x] RPC method names, params, or return types — one new read-only method, in a versioned RPC contract (§5.1)
- [ ] Frame encoding

The REST API, the SDK and the Explorer are not changed by this RFC. Their later
integration is described under Rollout as separately authorized work.

---

## Non-Goals

- Execution results, success or failure of a transaction. Inclusion is not success.
- Finality, confirmations or irreversibility. The protocol defines none (RFC 0006 Non-Goals).
- Fork choice, reorganization or block replacement. See §9.
- Enumerating every occurrence of a transaction hash in the chain.
- Pending (mempool) status. The mempool is node-local and in memory only
  (`crates/mbongo-node/src/mempool.rs:189-190`).
- Search by address, nonce, task id or any other key.
- Any change to `GET /transactions/:hash` or the rest of the REST API.
- Any write capability.
- A consensus limit on block size or transaction count (§1.10).

---

## Design

### 1. Existing behaviour this design depends on

Each statement below was checked against the code at `7ce52bf2`.

**1.1 Submission is not inclusion.** `submit_transaction` (`backend.rs:1446-1737`) mutates
no storage ("nothing here mutates storage", `:1453-1456`). It computes the hash at `:1490`,
before the signature check at `:1516`. It returns the hash:
- when the transaction is admitted to the in-memory mempool (`:1718-1735`);
- when it is already pending (`:1535-1542`);
- for a `Transfer` or `Stake`, when it is already stored (`:1497-1510`).

A returned hash is therefore not evidence of inclusion.

**1.2 One commit function.** Every non-test path that commits a block reaches
`apply_locked` (`backend.rs:595-699`):

| Path | Call | Durability |
|---|---|---|
| Local production | `produce_block` → `apply_locked` (`:1886`) | synced |
| Block pushed by a peer | `main.rs:545` → `receive_block` (`backend.rs:553-583`) → `apply_locked` (`:570`) | synced on the authority, buffered on a follower (`:354-360`) |
| P2P synchronization and catch-up after restart | `main.rs:641` → `receive_block` → `apply_locked` | as above |
| Tests and `replay_harness` | `apply_block` (`backend.rs:540-543`) → `apply_locked`; the harness compiles `backend.rs` itself (`crates/mbongo-node/src/bin/replay_harness.rs:43`, `:106`) | as above |
| Genesis | `ensure_genesis` (`backend.rs:461-508`) writes block 0 once, in its own batch. Block 0 has no transactions (`:1389-1403`) | synced |

The remaining direct storage writes in `backend.rs` are test fixtures inside
`#[cfg(test)]` (`:2344`, `:2365`, `:2913`). `sync_service.rs` only reads. Production also
executes candidates on a *selection* view (`:1832-1846`), whose operations are never
written. The block it builds is then re-executed and committed by `apply_locked`.

**1.3 Execution and storage.** `apply_locked` executes every transaction of the block, in
body order, on a `BlockView` (`:668-672`). Any failure rejects the whole block. It then
builds one list of batch operations (`:684-691`) and writes it with one
`write_batch_with` (`:694-696`).

An applied transaction contributes `PutTransaction(hash, tx)` and
`PutTxSeqIndex(seq, hash)` (`BlockView::commit`, `:1174-1199`). The sequence counter is
read once from `last_included_tx_seq`, which is `0` when absent (`rocksdb.rs:604-618`). It
is incremented **before** use (`backend.rs:1181`), so the first applied transaction has
sequence **1**, and sequences are consecutive across blocks.

**1.4 Skipped re-inclusion.** Before applying a transaction, execution looks for a stored
copy of its hash (`:976-997`):

| Stored copy of a… | Outcome |
|---|---|
| `Transfer` or `Stake` | `Executed::Skipped`: the block stays valid, and the transaction changes nothing and writes nothing (`:852-855`, `:996`). Pinned by `a_transaction_included_again_changes_nothing` (`:4146-4157`) |
| `ComputeTask` | the block is rejected (`TaskAlreadyRegistered`, `:995`) |
| `AnchorReceipt` | the block is rejected (`TaskIdAlreadyAnchored`, `:994`) |

The look-up is against storage, never the current view (`:986-987`). A byte-identical
second copy within one block is refused by the nonce rule:
- `InvalidNonce(1)`, `the_same_transfer_within_one_account_twice_in_a_block_is_refused`,
  `:4174-4185`;
- nonce checks on every path at `:1012`, `:1058`, `:1140`.

**1.5 Append-only storage.**
- Blocks are applied only at `tip + 1` (`:608-614`); a block at or below the tip is
  `Held` and ignored (`:560-562`).
- `BatchOp` has no delete operation (`crates/mbongo-storage/src/storage.rs:20-45`), and
  neither store removes a key.
- `latest_height` only grows (`rocksdb.rs:729-743`).
- `height_index[h]` is written only by `apply_locked` for `h = tip + 1` and by
  `ensure_genesis` for `h = 0` when no block 0 exists (`backend.rs:468-469`, `:497-499`).
- The trait also exposes single-key `put_*` writers, but only test fixtures call them.
- There is no fork choice (RFC 0006 Non-Goals, and its "one block per height" rule).

**1.6 Atomicity and durability.** Three different properties apply here:

| Property | RocksDB store | Memory store |
|---|---|---|
| Atomic commit | one `WriteBatchWithTransaction` per commit (`rocksdb.rs:659-748`) | every write lock taken before any operation is applied (`crates/mbongo-storage/src/memory.rs:241-254`) |
| Visibility of a committed batch to concurrent readers | all or nothing, by RocksDB's documented write-batch semantics with the options in use (`Options::default()`, `WriteOptions::default()`; `rocksdb.rs:162`, `:181`, `:753-756`). **Not tested in this repository** | all or nothing: every map holds the batch before any lock is released |
| Durability | **synced** writes survive a machine crash. **Buffered** writes survive a process crash, because the write-ahead log is written before the call returns, but **may be lost on a machine crash** (`storage.rs:115-130`). A batch is one write-ahead-log record, and RocksDB's recovery drops an incomplete record whole (RocksDB behaviour, **not tested in this repository**) | none; nothing outlives the process (`memory.rs:240`) |

Producers write synced; followers write peer blocks buffered (`backend.rs:354-360`).

**1.7 No read snapshot.** The `Storage` trait has no snapshot or read-transaction API
(`storage.rs:133-308`). Lookups would read key by key.

**1.8 Chain identity.** A store records one chain identity and refuses to open under
another (`rocksdb.rs:22-45`; `rocksdb_identity_is_checked_on_reopen`,
`crates/mbongo-storage/src/lib.rs:872`).

**1.9 Schema handling.**
- The schema is 4 (`rocksdb.rs:82-87`), with exactly nine column families (`:89-98`).
  Nothing is migrated.
- The open path classifies a directory read-only before writing (`inspect`, `:299-352`):
  - an unknown column family is refused first (`:320-324`);
  - a stamp below or above the current version is refused (`:341-348`);
  - an unstamped directory is accepted as an interrupted creation only when it has the
    full current layout and nothing else (`:335`); otherwise it is refused with the
    message for schema 1 (`:336-340`).

**1.10 Block size and transaction-count limits.** No validation rule bounds the number of
transactions in a block or a block's size. `MAX_TX_PER_BLOCK` (`backend.rs:32`) is used
only by production (`:1823`), and `apply_locked` checks neither (`:595-699`). Each
transaction is bounded by consensus payload rules:
- receipt metadata at most 4096 bytes (`:53`, `:1061`);
- `execution_spec` at most `MAX_EXECUTION_SPEC_BYTES` (`:165`).

| Path | Bound on a committed block | Class |
|---|---|---|
| Local production | ≤ 1000 transactions (`:1823`); ≤ about 4.5 MB encoded (1000 × the largest transaction, an `AnchorReceipt` of about 4.45 KB, estimate) | **Enforced** (producer policy) |
| Peer push (`BlockNotifyCodec`) and sync (`SyncCodec`) | the encoded frame ≤ 16 MiB (`crates/mbongo-network/src/p2p_protocol.rs:175`, `:412`), so ≤ about 108,000 minimal (154-byte) transactions | **Inherited from transport** |
| Direct `apply_block` callers (tests) | none | **Not enforced** |
| `replay_harness` | whatever blocks it is given (it replays a producer's blocks) | **Not enforced** |
| Consensus (any path) | none | **Not enforced** |

**No finite upper bound common to every path is enforced.** On a node that commits blocks
only through production and P2P, a stored block is at most one 16 MiB frame. That holds
only while those are the only paths, and is a property of the transport, not of block
validity.

### 2. Identifiers and states

Four facts, which this RFC keeps apart:

| Fact | Meaning | Source |
|---|---|---|
| **Accepted** | `submit_transaction` returned the hash | node-local; not persisted |
| **Included** | the transaction appears in a block of this node's chain | blocks |
| **Applied** | the occurrence at which the transaction took effect; exactly one per hash, or none | `Executed::Applied` |
| **Skipped occurrence** | a later occurrence of an applied `Transfer` or `Stake`, with no effect | `Executed::Skipped` |

**Theorem (first inclusion is the applied inclusion).** For every hash with at least one
occurrence in a chain committed by this code through `apply_locked`, the earliest
occurrence in chain order (height, then position) is the applied one.

*Proof.* A `Skipped` outcome requires a stored copy of the hash (§1.4). A copy is stored
only by `PutTransaction`, only for an applied transaction (§1.3), in an earlier block's
batch, because the look-up never sees the current view. An earlier occurrence in the same
block is impossible: it would have to be applied in this block, and the second copy is then
refused by the nonce rule. So any skipped occurrence has an applied occurrence before it.
`ComputeTask` and `AnchorReceipt` occurrences after the first make the block invalid, so they
never appear in a committed chain. ∎

The theorem does not cover stores written by test fixtures, or by a future fork choice
(§9).

### 3. The index

A new column family, `tx_locations`:

| | Bytes | Encoding |
|---|---|---|
| Key | 32 | the canonical transaction hash, raw |
| Value | 12 | `height: u64` big-endian ‖ `position: u32` big-endian |

- **Fixed width.** A value of any other length is corrupt (§4.2). Big-endian matches the
  existing `height_index` and `tx_seq_index` keys (`rocksdb.rs:517`, `:588`).
- **Position as `u32`.** No consensus rule bounds positions (§1.10). A block that fits one
  16 MiB frame holds at most about 108,000 transactions, far below `2^32`, which also
  matches the Explorer's position bound.
  - **Implementation requirement:** if a position does not fit in `u32`, building the
    batch fails and the block is not committed. This guard is node-local, not a validity
    rule, and is unreachable for any block below about 661 GB.
- **No version field.** The schema stamp (5) versions the whole layout.
- **Storage operations:**
  - `BatchOp::PutTxLocation(Hash, u64, u32)`;
  - `Storage::get_tx_location(&Hash) -> Result<Option<(u64, u32)>, StorageError>`;
  - the raw stored-block read of §4.2 steps 4 and 5, added by EXP-4B2. Its signature is an
    EXP-4B2 design decision *(Amendment 0007-A1)*;
  - no single-key writer for `tx_locations` is added.

  Both stores implement them identically.

**Write rule (normative).** For each transaction at body position `i` whose execution in
`apply_locked` is `Applied`, the block's batch gains
`PutTxLocation(hash, block.header.height, i)`.
- The rule is emitted from `apply_locked`'s execution result. Production's selection view
  (§1.2) does not emit it.
- A `Skipped` transaction gains nothing. Its applied location is already stored and is
  never overwritten.
- No other code path writes `tx_locations`.
- Because every commit path reaches `apply_locked` (§1.2), production, push, sync, catch-up
  and replay derive identical entries from identical blocks.

**Atomicity (normative).** The block's one batch holds, together:
- `PutBlock`;
- `PutBlockHeightIndex`;
- `PutTransaction`, `PutTxSeqIndex` and `PutTxLocation` for each applied transaction;
- tasks, receipts, accounts and counters.

A committed block is never visible without its locations, nor a location without its
block. There is no separate or best-effort index write.

**Invariants (normative).** Let `N = last_included_tx_seq`. Sequences run `1..=N`
(§1.3).

| | Invariant | Why it holds | Detects |
|---|---|---|---|
| **L1 — count** | `tx_locations` holds exactly `N` entries | one sequence number and one location per applied transaction, in the same batch (`backend.rs:1181-1183`, `:1232-1233`) | missing or extra entries |
| **L2 — coverage** | for every `s` in `1..=N`, the hash `tx_seq_index[s]` is a key of `tx_locations` | the same batch writes both for each applied transaction | an applied transaction without a location |
| **L3 — write once** | every key of `tx_locations`, `height_index` and `blocks` is written at most once and never deleted | §1.5 and the write rule; a lost buffered batch was never committed durably | overwrites and deletions |
| **L4 — location correctness** | for every entry `(hash → height, position)`: `height_index[height]` is some `B`; `blocks[B]` decodes to a block whose `header.height = height`; the hash of its stored bytes is `B`; `position` is within its body; and the hash of the transaction there is `hash` | the write rule records the committing block's height and the body index | wrong height, wrong position, wrong block |
| **L5 — order** | for `s = 1..N` in order, `tx_locations[tx_seq_index[s]]` is strictly increasing in lexicographic `(height, position)` | sequences are assigned in body order (`:669-672`, `:1181`) and blocks in height order (`:608-614`) | locations swapped between transactions; positions that L4 alone accepts but misorder |

Together, L1, L2, L4 and L5 make sequences and locations a one-to-one map in chain order.

| Situation | L1–L5 |
|---|---|
| Genesis | `N = 0`, no entries |
| Normal block | the batch extends both counters and both indexes together |
| Skipped duplicate | no sequence and no entry; the applied entry is unchanged |
| Producer and follower | the same function, the same entries (§1.2) |
| Restart | persisted (RocksDB) |
| Failed batch | nothing visible |
| Buffered batch lost in a machine crash | the whole batch is gone, so all five still hold on the recovered store |

### 4. Lookup and consistency

#### 4.1 What a result means

`INCLUDED` means: **at the lookup's linearization point, this node's store held a
location for the hash, and the location verified against the block it names (§4.2).** It
does not mean, and clients must not infer:
- **durable inclusion:** a follower's buffered batch can be lost in a machine crash
  (§1.6), so a later lookup on the same node may return `UNKNOWN` until the block is
  received again;
- **agreement between nodes;**
- **protocol finality;**
- **permanence after operator recovery**, such as a new data directory or a restored
  backup.

A process restart alone loses no committed batch (§1.6).

`UNKNOWN` means that, at the linearization point, this node's store held no location for
the hash.

**Client requirement (normative).** A client re-verifies a returned location against the
chain before acting on it. It reads the block at `block_height`, establishes its hash, and
checks the transaction hash at `position`. This is what the Explorer integration plans
(Rollout, EXP-4B3).

#### 4.2 Algorithm (node side)

Input: `hash`, already validated (§5.2). Every storage read below must decode
corruption-safely: a stored value of the wrong length or encoding is an error, never a
panic, and never `None`.

1. If no chain is bound, return `NOT_READY`.
2. Read `L = get_tx_location(hash)`. This read is the **linearization point**.
   - Absent → `UNKNOWN`.
   - A value that is not 12 bytes → `INDEX_CORRUPT`.
3. Read `latest_height`.
   - Malformed (not 8 bytes) → `INDEX_CORRUPT`.
   - `L.height > latest_height` → `INDEX_INCONSISTENT`.
4. Read `height_index[L.height]`.
   - Absent → `INDEX_INCONSISTENT`.
   - Not 32 bytes → `INDEX_CORRUPT`.
5. Read the stored bytes of `blocks[B]`.
   - Absent → `INDEX_INCONSISTENT`.
   - `BLAKE3(stored bytes) ≠ B` → `INDEX_INCONSISTENT`.
6. Decode the block header.
   - Undecodable → `INDEX_CORRUPT`.
   - `header.height ≠ L.height` → `INDEX_INCONSISTENT`.
7. Decode the body up to `L.position`.
   - Undecodable → `INDEX_CORRUPT`.
   - `L.position` beyond the body → `INDEX_INCONSISTENT`.
8. If `compute_tx_hash(tx at L.position) ≠ hash` → `INDEX_INCONSISTENT`.
9. Return `INCLUDED` with `L.height`, `L.position`, `B` and the bound `chain_id`.

A storage read that fails, as opposed to returning a malformed value, gives
`STORAGE_UNAVAILABLE`. A malformed persisted value is never `UNKNOWN`.

**Corruption-safe decoding is an implementation prerequisite.** The current RocksDB
readers decode the height index and the metadata integers with `copy_from_slice`, which
**panics** on a value of the wrong length (`rocksdb.rs:523`, `542`, `559`, `597`, `613`).
The lookup must not use them as they are, and none of the cases of steps 2 to 7 may panic.
*(Amendment 0007-A1.)* The work is split:
- **EXP-4B1** adds length-checked reads for the stored values of steps 2 to 4 (the
  location, `latest_height` and the height index), and for the other metadata the commit
  path reads.
- **EXP-4B2** adds the corruption-safe reads of steps 5 to 7: the stored block bytes, the
  header, and the body up to `L.position`. Its raw stored-block read also supplies `B` for
  step 4 (*New read*, below).

**Read outcomes (normative).** *(Amendment 0007-A1.)* This binds each read EXP-4B1 hardens,
and every `Storage` read the lookup uses.
- **A read that can return an absent record** (a location, a height-index or sequence-index
  entry, a block) keeps four outcomes distinct: a missing record, a valid record, a malformed
  record and a failed read.
- **A counter read** (`latest_height`, `tx_seq`, `last_included_tx_seq`) returns a number, and
  a missing counter is 0 (review finding R-1). It keeps three outcomes distinct: a valid
  value, a malformed value and a failed read. A missing counter and a stored 0 are the same
  answer.
- In both, a malformed value and a failed read are distinct errors. Neither is ever returned
  as `None`, as an absent value, or as the 0 of a missing counter, and neither ever becomes
  `UNKNOWN`.

The lookup maps them to `INDEX_CORRUPT` and `STORAGE_UNAVAILABLE` (§5.4). That mapping is
EXP-4B2's.

**Exposure (normative).** *(Amendment 0007-A1.)* No production-facing interface returns a
location read from `tx_locations`, or data derived from one, except as the result of
steps 1 to 9 with every check of steps 2 to 8 applied.
- This covers the method of §5, REST, the SDK, the Explorer, and any other interface
  reachable from outside the node process.
- A location that fails a check is never returned; the error of §4.2 and §5.4 is.
- Until EXP-4B2 implements steps 1 to 9, `get_tx_location` has no production-facing
  caller. Tests, and development tools that serve nothing, may call it.
- Interfaces that do not read `tx_locations`, such as block reads and transaction
  submission, are not restricted by this rule.

**Step 5 is kept (block integrity).** Steps 6 to 8 alone would accept a stored block whose
bytes were altered away from position `L.position` and still decode. Step 5 binds the
returned `block_hash` to the exact stored bytes.
- **Cost:** one BLAKE3 pass over the stored value. Blocks are stored as `block.encode()`
  (`rocksdb.rs:693-695`), and the block hash is `BLAKE3(block.encode())`
  (`backend.rs:1415-1421`), so `BLAKE3(stored bytes)` is the block hash.
- **No re-encoding:** the block is never re-encoded or fully decoded, because step 7 stops
  at `L.position`.
- **New read:** this needs a read of the raw stored bytes, which `Storage` does not expose
  today. EXP-4B2 adds it, with the lookup. *(Amendment 0007-A1.)* EXP-4B1 adds no
  production read of stored block bytes. Its tests may read them only through test-only
  diagnostics that are not part of `Storage`.
- **The new read supplies `B` (normative).** *(Amendment 0007-A1.)* No `Storage` read returns
  the hash stored in the height index: `get_block_by_height` uses it, and returns only the
  decoded block. So, for `L.height`, the raw stored-block read of EXP-4B2 yields both the hash
  stored at `height_index[L.height]`, which is the `B` of step 4, and the stored bytes of
  `blocks[B]`.
  - `B` is the stored hash. It is never computed from the block: step 5 would then compare a
    hash with itself.
  - The outcomes of steps 4 and 5 are unchanged. A missing index entry or a missing block is
    a missing record, and an index value that is not 32 bytes is a malformed record (*Read
    outcomes*).

#### 4.3 Consistency without a snapshot

The reads in steps 2 to 7 are separate calls, and storage has no snapshot API (§1.7). They
are consistent **under three conditions**:
1. **Atomic visibility** (§1.6). For RocksDB this depends on its write-batch semantics with
   the current options. **Normative:** enabling any option that relaxes batch atomicity or
   ordering requires a renewed consistency review of this design, before it is enabled
   (`unordered_write` is one example).
2. **Monotonic reads within a process.** Each later call sees a state at least as recent as
   the earlier one.
3. **L3.**

If step 2 sees `L`, the batch that wrote `L` is visible. That batch also wrote
`height_index[L.height]` and the block, and neither changes afterwards. So steps 3 to 8 read
the same block the location was written with, or find corruption.

This is the smallest correct mechanism under the code as it is. **Any change that makes a
key of `tx_locations`, `height_index` or `blocks` mutable must, in the same RFC, move this
lookup to a consistent snapshot**, for example a RocksDB snapshot behind a new `Storage`
read API (§9).

**Concurrency and failure cases:**

| Case | Behaviour |
|---|---|
| A block is appended during a lookup | The lookup sees the location or not. Either answer was true at step 2. It never takes the writer, so it never delays a commit |
| Simultaneous lookups | Independent reads. No shared mutable state |
| Process restart during a lookup | The request fails at the transport. Nothing was written. Committed batches survive |
| Machine crash on a follower | Unsynced batches may be lost whole. Earlier `INCLUDED` answers for them may become `UNKNOWN` until the blocks are received again (§4.1) |
| Machine crash on the authority | Its own blocks were synced before broadcast, so nothing it answered is lost |
| Schema migration (M2 only) | Runs during open, before the RPC server starts. A partial index is never served |
| Corruption | `INDEX_CORRUPT` or `INDEX_INCONSISTENT` (§4.2). Never `INCLUDED`, never `UNKNOWN`, never a panic |
| Operator reset (new data directory) | A new store. Its index is built from its own blocks (§6) |
| Future fork choice | Requirements in §9 |

### 5. RPC: `get_transaction_location`

#### 5.1 Version

The method is added to the public method set in a **versioned** RPC contract, never by
editing a frozen one (`rpc_v0.3.md` §9.1, PROTOCOL_LOCK_v0.4 §8). RFC 0006 §7 names
`rpc_v0.4`, but **`docs/specs/rpc_v0.4.md` does not exist yet**. RFC 0006 writes it at
release (its Rollout, step 4). So the version depends on order:

| When EXP-4B2's specification is written | Version |
|---|---|
| Before `rpc_v0.4.md` is finalized | Specified **in `rpc_v0.4`** together with RFC 0006's changes, subject to the approvals that contract requires |
| After `rpc_v0.4` is finalized and frozen | A separately versioned additive successor, **provisionally `rpc_v0.4.1`**, as `RFC_PROCESS.md` ("Non-breaking additive change") permits |

**Gate.** The owner selects the version at the EXP-4B2 authorization, recording which row
applies on the evidence of that date (Q1).
- This RFC creates neither specification.
- Neither `rpc_v0.4.1` nor a method in `rpc_v0.4` exists until that gate.

**Why an RFC is still needed.** Read together:
- `CONTRIBUTION_TIERS.md` ("New non-conflicting endpoints (requires spec addendum)", in a
  row still labelled "RPC v0.1");
- `RFC_PROCESS.md` (an additive method is a minor version or a new spec file);
- `rpc_v0.3.md` §9.1 (a new method set needs a new RPC version).

They agree that a method addition is versioned and specified. This RFC is required anyway,
because its storage half changes a Tier 0 key schema.

**Discovery.** There is no capability advertisement. A server without the method answers
`-32601`, which already means "unavailable, never that a resource was not found"
(`rpc_v0.3.md:125-129`). Clients of `rpc_v0.3`, and of `rpc_v0.4` without the method,
never call it and see no change. `get_chain_info` is not modified.

#### 5.2 Request validation

Validation operates on the **raw JSON request**, before any storage access:
- `params` is a JSON **object** with exactly one member, `hash`;
- a positional `params` array, a bare string, a missing or `null` `params`, or any other
  member is `-32602`;
- `hash` is a JSON string: `0x` followed by exactly 64 characters from `0-9a-f`, which
  decodes to exactly 32 bytes;
- uppercase hexadecimal, a missing `0x`, any other length, or a non-string is `-32602`.

The method must not reuse the existing leniencies:
- `Hash: Deserialize` accepts an optional `0x` and either letter case
  (`crates/mbongo-core/src/primitives.rs:22-35`);
- the existing `get_block_by_height` handling accepts a bare value and ignores extra
  members (`server.rs:190-210`).

#### 5.3 Results

```json
{ "status": "INCLUDED", "transaction_hash": "0x…", "chain_id": "0x…",
  "block_height": 10, "block_hash": "0x…", "position": 2 }

{ "status": "UNKNOWN", "transaction_hash": "0x…", "chain_id": "0x…" }
```

- **`status`** is the stable identifier; `INCLUDED` and `UNKNOWN` are the only values in
  this version, with the meanings of §4.1.
- **`transaction_hash`** echoes the request.
- **`chain_id`** is the identity the node is bound to. As RFC 0006 §7 requires, a client
  compares it with its own configuration and never adopts it.
- **`block_height` and `position`** are JSON numbers, as `rpc_v0.3` encodes every `u64`
  (`rpc_v0.3.md:71`).
  - Clients must parse integers exactly. The SDK does (`parseExact`,
    `sdk/typescript/src/client.ts:508-510`), and so does the Explorer
    (`mbongo-explorer/lib/rpc.ts:20`, `:263`).
  - Heights grow by one per block (§1.5). At five seconds per block, `2^53` is about 1.4
    billion years away.
- **`block_hash`** is `B` from §4.2, verified against the stored bytes.

#### 5.4 Errors

Codes follow `rpc_v0.3`. Messages are not contract, and carry no storage paths or internal
text. `data.reason` is contract for this method, and is a closed set:

| Condition | Code | `data.reason` |
|---|---|---|
| Malformed request (§5.2) | `-32602` | — |
| No chain bound | `-32603` | `NOT_READY` |
| A storage read failed | `-32603` | `STORAGE_UNAVAILABLE` |
| A persisted value has the wrong length or does not decode (§4.2) | `-32603` | `INDEX_CORRUPT` |
| Values decode but disagree: location above the tip; height index or block missing; block hash, height, position or transaction hash wrong | `-32603` | `INDEX_INCONSISTENT` |

`JsonRpcResponse::error` already carries an optional `data` value
(`crates/mbongo-network/src/rpc.rs:169-174`).

**Recovery.** `INDEX_CORRUPT` and `INDEX_INCONSISTENT` mean the store violates L1–L5 or
holds damaged values. The node keeps serving its other methods. The operator restores the
directory from a known-good copy, or resynchronizes a new directory (§6).

#### 5.5 Bounds

- **Response:** at most about 300 bytes.
- **Work per lookup:**
  - three point reads;
  - one read of the stored block bytes, with one BLAKE3 pass over them;
  - a header decode, and a body decode up to `L.position`;
  - one transaction hash.

  That is proportional to the size of the stored block, which no consensus rule bounds
  (§1.10).
- **On a node that commits only through production and P2P,** the stored block is at most
  one 16 MiB frame. The method then does strictly less work than `get_block_by_height` for
  the same block, which decodes it fully and serializes it to JSON (`backend.rs:1930-1946`).
- **Concurrency is not bounded by the node today.** The JSON-RPC router has no concurrency
  or rate limit (`server.rs:22-31`).
- **Requirement (Q6):** before the node's JSON-RPC is exposed beyond a trusted operator,
  a node-local limit on concurrent or per-client requests is required.
  - It covers this method and the existing ones alike.
  - It is separate work, and a node-local policy, not a consensus rule.
  - The Explorer's 2-active/8-waiting limiter protects only the Explorer's own calls.

### 6. Schema 5 and existing directories

The new binary writes schema **5**: the nine schema-4 column families plus `tx_locations`.

**M1 — clean boundary (recommended).**

| Directory found | Outcome | Code path once `SCHEMA_VERSION_CURRENT = 5` |
|---|---|---|
| none, or empty | created with ten column families, stamped 5 | existing creation |
| ten column families, all empty, no stamp | interrupted schema-5 creation: stamped 5 | existing `(None, None)` arm (`:335`) |
| stamp 5, this chain | reopened | existing |
| stamp 4 (any content) | **refused, unchanged**, with a message naming schema 5 and this RFC | existing `(Some(v), _) if v < CURRENT` arm (`:341`), with new message text |
| nine schema-4 column families, no stamp (an interrupted schema-4 creation) | **refused, unchanged**. Message: an interrupted creation of an older schema; this binary writes schema 5; start from an empty directory. Never reinterpreted as an empty schema-5 directory | the `(None, _)` arm (`:336`) today gives the schema-1 message, so it needs a new, specific message |
| stamp above 5, or malformed | refused | existing |
| an unknown column family | refused | existing (`:320-324`) |

- **Index population:** block by block from genesis, by the write rule. There is nothing
  to backfill.
- **Storage limits:** insufficient disk is a write failure of the batch that needed it.
  That batch is not visible (§1.6), and the node stops committing, as it does today.
- **Rollback:** a schema-5 directory is refused by a schema-4 binary (unknown column family
  `tx_locations`, `:320-324`). Rolling back the binary means a new directory.

This repeats the precedent of RFC 0006 ("a clean version boundary… no migration") and
PROTOCOL_LOCK_v0.4 §10. The storage layer has no migration code today ("Nothing is
migrated", `rocksdb.rs:22`).

**Sequencing.** Schema 5 should land before `PROTOCOL_LOCK_v0.5`. No `v0.5` tag and no
`PROTOCOL_LOCK_v0.5.md` exist, so no released schema-4 directory exists. The Docker devnet
keeps node state without volumes (`docker-compose.yml:51`).

**Activation condition (normative).** M1 must not be activated until the owner confirms
whether any schema-4 database outside this repository holds data that must be preserved.
This RFC does not assume that every external database is disposable. If one must be kept,
M1 cannot be used for it, and M2 would need its own approval.

**M2 — deterministic backfill: an unapproved alternative design sketch.** M2 is **not
specified to implementation level** and is not proposed for approval. It records the
shape of a data-preserving path, and the gaps it would have to close:

```
S4   stamp 4, no tx_locations
S4C  tx_locations created (empty), no progress key        ← creation is not batch-atomic
S4B  tx_locations present, progress key = n
       repeat: one synced batch per height range n..m:
         PutTxLocation(hash, h, i) for each first occurrence
         (put only if absent, also within the batch); progress key = m + 1
       verify L1–L5 over every entry
S5   stamp 5 (synced); progress key retired
```

**Gaps to close before M2 could be proposed:**
1. Creating a column family is not part of a `WriteBatch`, so `S4C` (created, no progress
   key) must be defined: resume from 0 if the family is empty, refuse otherwise.
2. "Retiring" the progress key needs a delete. **`BatchOp` has no delete operation**
   (`storage.rs:20-45`). Either a delete operation, or a terminal value that the open
   sequence recognizes, must be specified.
3. A bound on batch size, and its relation to the 16 MiB frame bound of §1.10.
4. Crash tests at every transition.

### 7. REST

`GET /transactions/:hash` is unchanged by this RFC and its initial implementation.
- It returns no block height or position (`backend.rs:2046-2047`).
- It is not the Explorer's transport.
- Its router has no limits and allows any origin (`crates/mbongo-api/src/rest.rs:290-308`).
- It returns internal error text (`rest.rs:196-219`).

Enriching or hardening it is separate work.

### 8. Resources (estimates, not measurements)

| Item | Estimate |
|---|---|
| Bytes per entry | 44 raw (32 + 12), plus RocksDB per-key overhead, roughly 60–70 bytes uncompressed. Hashes do not compress |
| Write amplification | One put per applied transaction, next to `PutTransaction` (≥ 154 bytes) and `PutTxSeqIndex` (40 bytes) in the same batch. The index adds at most about 44/154 ≈ 29% of the transaction bytes the same block writes, and less for larger transactions |
| Entries per block, produced here | ≤ 1000 (producer policy) |
| Entries per block, received | ≤ about 108,000 (a 16 MiB frame of minimal transactions), about 4.75 MB raw |
| Entries per block, consensus | **no bound** (§1.10) |
| Growth over time | proportional to applied transactions. Neither transactions per block nor blocks per second is bounded by consensus. At this producer's policy of 1000 transactions every 5 seconds: about 17.3 million entries per day, about 0.76 GB raw per day |
| Lookup | 3 point reads, 1 stored-block read with 1 BLAKE3 pass, a partial decode and 1 transaction hash; proportional to the stored block's size (§5.5) |
| Startup (M1) | None |
| Concurrency | Lookups never take the writer and share no mutable state. Node-side request concurrency is unbounded today (§5.5) |
| Response size | At most about 300 bytes |

### 9. Future fork choice

The node replaces no block today (§1.5). Any RFC that introduces block replacement must,
**in the same RFC and in the same batch that removes or replaces a block**:

| Requirement | Detail |
|---|---|
| Location correctness | Delete or rewrite the `tx_locations` entries that the removed blocks' applied transactions created, so L4 holds after every batch |
| Applied-sequence consistency | Roll back `tx_seq_index`, `tx_seq` and `last_included_tx_seq` with them, so L1, L2 and L5 hold |
| Atomic invalidation or reassignment | No separate pass; the batch that changes the chain changes the index |
| First-applied-occurrence semantics | Re-derive the applied occurrence on the new branch: a transaction skipped on the old branch may become applied on the new one, at another location |
| Snapshot-consistent lookup | L3 no longer holds, so §4.3 must move to snapshot reads |
| RPC compatibility | If the meaning of `INCLUDED` changes, for example to depend on a finality rule, that is a versioned RPC change |

---

## Compatibility

- **Nodes:** no wire or consensus change. Schema-4 and schema-5 nodes interoperate over
  P2P and agree on every block.
- **Data:** under M1, a schema-4 directory is refused by the new binary, and a schema-5
  directory by the old one. M1 is activated only after the owner's retention confirmation
  (§6). M2 is a sketch only.
- **Clients:** additive. Clients of `rpc_v0.3`, and of `rpc_v0.4` without the method, are
  unaffected. A client calling the method on a node without it gets `-32601`. The
  contract's version is selected at the EXP-4B2 gate (§5.1).
- **SDK and Explorer:** unchanged until separately authorized. The Explorer's read
  allow-list (`mbongo-explorer/lib/rpc.ts:25-31`) is not widened by this RFC.

---

## Security

- **Read-only.** The method writes nothing and takes no writer lock.
- **Bounded per request, not per node.** Work per lookup is proportional to one stored
  block, with no consensus bound on block size (§1.10, §5.5). It never exceeds
  `get_block_by_height` for the same block.
- **Exposure requires node-side limits.** Request concurrency is unbounded today, so
  node-side limits are required before the node's JSON-RPC is exposed beyond a trusted
  operator (Q6, separate work).
- **Fail closed.** A location the node cannot verify is never returned as `INCLUDED`.
  Corrupt values give errors, never panics and never `UNKNOWN` (§4.2).
- **No cross-chain answers.** Responses carry `chain_id`, and the store already refuses
  another chain's directory.
- **No new secret, key or signature handling.** All data returned is public chain data.

**Pre-existing, not changed here:** the JSON-RPC router allows any origin
(`server.rs:22-31`). A web page in an operator's browser can therefore call a
loopback-bound node's RPC, its write methods included. This is recorded as a separate
security item.

---

## Testing

"Today" marks what the current code can already show; everything else needs the
implementation.

**Storage:**

| ID | Case | Today? |
|---|---|---|
| T-S1 | Empty store: no entries; lookup `UNKNOWN` | — |
| T-S2 | Fresh chain with several blocks: L1–L5 hold after every block, and every entry is checked by L4 | — |
| T-S3 | Many transactions per block: positions `0..n-1` | — |
| T-S4 | Skipped re-inclusion keeps the first location byte-for-byte, adds no entry and no sequence; L1–L5 hold | behaviour: yes (`:4146`); index: — |
| T-S5 | Producer, follower and replay of one chain hold **byte-identical full `tx_locations` contents**. The chain includes a skipped duplicate, a `ComputeTask` and an `AnchorReceipt`. Counts alone do not pass | pattern exists (`:4364`, `:3510`) |
| T-S6 | RocksDB reopen keeps entries; L1–L5 hold after reopen | pattern exists (`:4419`) |
| T-S7 | Memory and RocksDB give byte-identical full contents for the same chain | — |
| T-S8 | A failed batch writes no block, no location and no sequence; L1–L5 still hold | injection exists (`backend_durability_tests.rs:26-52`) |
| T-S9 | Corrupt values give `INDEX_CORRUPT` and **no panic**: a location of 11 or 13 bytes; a height-index value that is not 32 bytes; `latest_height` that is not 8 bytes; an undecodable block | — |
| T-S10 | Inconsistent values give `INDEX_INCONSISTENT`: location above the tip; height index missing; block missing; stored-bytes hash ≠ height index; header height ≠ location; position beyond the body; another transaction hash at the position | — |
| T-S11 | Another chain's directory refused | yes (`lib.rs:872`) |
| T-S12 | `ComputeTask` and `AnchorReceipt` re-inclusion still reject the block, and leave no entry | behaviour: yes |
| T-S13 | A reader racing commits never sees a location without its block | — |
| T-S14 | A position that does not fit in `u32` fails the batch (a synthetic unit test of the guard) | — |

**Migration** (M1):

| ID | Case |
|---|---|
| T-M1 | An empty schema-4 directory, and one with history: refused, unchanged, with the schema-5 message |
| T-M2 | Nine schema-4 column families, unstamped: refused, unchanged, with the interrupted-older-schema message |
| T-M3 | Schema-5 directory refused by the schema-4 rules; stamp above 5 refused |
| T-M4 | Interrupted schema-5 creation (ten empty column families, no stamp) resumes |

M2 tests are not defined: M2 is a sketch (§6).

**RPC:**

| ID | Case |
|---|---|
| T-R1 | Included hash: exact fields; `block_hash` equals the height index's and the stored bytes' hash |
| T-R2 | Unknown hash → `UNKNOWN` |
| T-R3 | Malformed requests give `-32602` with **no storage read**: uppercase, no `0x`, 63 or 65 hex characters, non-string, positional array, bare string, extra member, missing or `null` `params` |
| T-R4 | No chain bound → `NOT_READY` |
| T-R5 | Storage read failure → `STORAGE_UNAVAILABLE` |
| T-R6 | Every T-S9 and T-S10 case through the method, with its reason; never `INCLUDED`, `UNKNOWN` or a panic |
| T-R7 | Concurrent appends and lookups |
| T-R8 | Response size bound; no write method added; other methods unchanged; `-32601` on a node without the method |
| T-R9 | Vector `test-vectors/rpc/transaction-location-v1.json`, from the `compute-task-rpc-v3` block, with independent TypeScript derivation |

**Integration** (separately authorized):
- the SDK typed read;
- the Explorer: one lookup, independent re-verification (`getBlockWithHash` plus
  `transactionHash` at the position), then a 303 to `/block/<h>/tx/<p>?block=<hash>`;
- no scan; Node 20 and 24; browser-bundle scan;
- a real-node E2E: inclusion, skipped duplicate, restart, crash injection, limits, chain
  isolation.

**Acceptance criteria for Implemented:**
- every T-S, T-M and T-R item passes in CI on the exact SHA;
- `storage_invariants.md` is updated, and the RPC specification for the version selected
  under §5.1 is written;
- Devnet Convergence and the Compute vertical pass on that SHA.

---

## Rollout

1. `READY_FOR_REVIEW`, cooling period and written adversarial review (`RFC_PROCESS.md`).
   Then acceptance. Until then this RFC is a Draft.
2. **EXP-4B1 — storage.**
   - Files: `crates/mbongo-storage/src/{storage.rs, rocksdb.rs, memory.rs, lib.rs}`
     (including the length-checked readers of §4.2 that EXP-4B1 owns), the write
     rule in `crates/mbongo-node/src/backend.rs`,
     `crates/mbongo-node/src/backend_durability_tests.rs`,
     `docs/architecture/storage_invariants.md`.
   - Tests: T-M, and T-S at the storage layer. *(Amendment 0007-A1.)* The lookup outcomes
     of T-S1 (`UNKNOWN`), T-S9 (`INDEX_CORRUPT`) and T-S10 (`INDEX_INCONSISTENT`) are
     EXP-4B2's.
     - At the storage layer, T-S1 is "no entries".
     - T-S9 is, for every malformed value the location, `latest_height` and height-index
       reads can meet, an error that identifies a malformed value, distinct from the error
       of a failed read (§4.2, *Read outcomes*). Never a panic, never `None`, and never the
       0 of a missing counter.
   - Rollback: a new directory.
   - Tier 0: Core approval.
   - Activation is subject to the M1 condition (§6).
3. **EXP-4B2 — RPC.**
   - The version is selected at this gate (§5.1).
   - Files: `crates/mbongo-network/src/{server.rs, rpc.rs}`, the RPC backend trait and its
     implementation in `backend.rs`, the RPC specification of the selected version,
     `test-vectors/rpc/transaction-location-v1.json`.
     - *(Amendment 0007-A1.)* Also `crates/mbongo-storage/src/{storage.rs, rocksdb.rs,
       memory.rs}`, for the raw stored-block read, which also supplies `B` for step 4, and the
       corruption-safe decoding of steps 5 to 7 (§4.2).
   - Tests: T-R, and the lookup outcomes of T-S1, T-S9 and T-S10 *(Amendment 0007-A1)*.
   - Tier 0: Core approval *(Amendment 0007-A1)*. It adds a `Storage` read.
   - Depends on 4B1.
4. **EXP-4B3 — SDK and Explorer** (Tier 2, owner authorization).
   - Files: `sdk/typescript/src/{client.ts, types.ts}` (an additive typed read; version
     under the SDK release policy), `mbongo-explorer/lib/{rpc.ts, transactions.ts}`
     (allow-list plus one method), `mbongo-explorer/app/transactions/`.
   - The Explorer re-verifies every location (§4.1).
   - Positional routes and `?block=` protection unchanged.
   - Depends on 4B2.
5. **EXP-4B4 — real-node E2E** on an isolated loopback chain.
6. **Sequencing:** 4B1 before `PROTOCOL_LOCK_v0.5` (§6), which then records schema 5 and
   the RPC version. Public exposure of node RPC is subject to Q6.

---

## Alternatives Considered

| Alternative | Why not |
|---|---|
| In-memory index rebuilt at start | No schema change, but a full pass at every start and memory that grows with the chain. It still needs the RPC method |
| Location inside the `transactions` value | Changes an existing value format that `get_transaction` decodes, for every reader |
| Derive from `tx_seq_index` | Needs a sequence-to-height map, which is another index |
| Index every occurrence | Multi-valued keys for a rare, effect-free case; v1 answers the applied location only |
| Extend REST | Needs this storage anyway; REST has no limits and is not the Explorer transport |
| External indexer | Duplicates chain logic and adds a process, a database and a trust boundary |
| Bounded recent-block scan | Incomplete by design; "not in the last N blocks" is not "unknown" |
| Lookup under the backend writer lock | Removes the need for L3, but lookups would delay block production |
| Dropping the stored-bytes hash (step 5) | Cheaper, but would return a `block_hash` not bound to the stored bytes (§4.2) |

---

## Open Questions

These are proposed directions, **not decisions**. Each is decided at the gate named.

| # | Question | Proposed direction | Gate |
|---|---|---|---|
| Q1 | RPC version | Conditional (§5.1): in `rpc_v0.4` if its specification is not yet finalized, otherwise an additive successor, provisionally `rpc_v0.4.1` | EXP-4B2 authorization |
| Q2 | M1 or M2 | M1, with schema 5 before `PROTOCOL_LOCK_v0.5`, **conditional on the owner's confirmation** about external schema-4 data (§6) | RFC acceptance; activation |
| Q3 | Is `data.reason` contract? | Yes, for this method, as a closed set (§5.4). Safe only with the corruption-safe reads of §4.2 | RFC acceptance |
| Q4 | Method name | `get_transaction_location`. It does not collide with the five reserved compute names (`COMPUTE_INTERFACE_v0.1.md:115-125`) | RFC acceptance |
| Q5 | Which occurrence | The first applied inclusion only (§2 theorem) | RFC acceptance |
| Q6 | Node-side rate limits | Required before node JSON-RPC is exposed beyond a trusted operator; separately scoped (§5.5) | separate authorization |
| Q7 | The `CONTRIBUTION_TIERS.md` row labelled "RPC v0.1", and stale `docs/INDEX.md` statements | Corrected in a separate documentation change | separate authorization |

---

## Review record

The written adversarial review of the head `72d94501` found five MEDIUM and six LOW
findings, and no CRITICAL or HIGH. This revision addresses them as follows:

| Finding | Where addressed |
|---|---|
| F-01 Follower buffered durability; "stays true" overstated | §1.6, §4.1, §4.3 table |
| F-02 `MAX_TX_PER_BLOCK` is a producer policy, not a validity rule | §1.10, §3, §5.5, §8, Security |
| F-03 Existing readers panic on malformed values | §4.2, §5.4, T-S9, T-S10, T-R6, Rollout 4B1 |
| F-04 `rpc_v0.4.1` assumed an unwritten `rpc_v0.4` | metadata, §5.1, Compatibility, Testing, Rollout, Q1 |
| F-05 Count-only invariants; unclear L2 | §1.3 (sequences from 1), §3 L1–L5, T-S2, T-S4, T-S5, T-S7, T-S8, T-S10 |
| F-06 Dependence on RocksDB write options | §1.6, §4.3 condition 1 |
| F-07 Interrupted schema-4 creation | §1.9, §6 M1 table, T-M2 |
| F-08 M2 gaps | §6 (classified as a sketch, with its gaps) |
| F-09 Strict raw-request validation | §5.2, T-R3 |
| F-10 Cost of the block-hash check | §4.2 (kept; one pass over stored bytes, no re-encoding), Alternatives |
| F-11 Future fork choice | §9 |

The review's informational findings, outside this RFC's scope:
- **F-12:** CI spell-checking does not cover `docs/`.
- **F-13:** node JSON-RPC allows any origin and has no request limits (Security).
- **F-14:** external schema-4 data is unconfirmed (§6 activation condition).

The final adversarial re-review of `521fbef7` found no CRITICAL and no HIGH finding. It
recorded three LOW findings, which do not block acceptance and are carried to the gates
named:
- **R-1:** after genesis, an absent `latest_height` means height 0 and must not be
  classified as corruption (EXP-4B1 acceptance tests).
- **R-2:** lookup resource bounds must be re-evaluated for every block-application path,
  including any that bypasses P2P (EXP-4B2 gate).
- **R-3:** the no-snapshot lookup argument depends on a single writer and a `latest_height`
  that never decreases (EXP-4B1 consistency tests; any future fork-choice RFC).

---

## Amendments

The acceptance record at the head of this RFC is unchanged by any amendment. An amendment
records its own proposal, review and acceptance here.

### 0007-A1 — Lookup-time block reads belong to EXP-4B2 (decision D5)

| | |
|---|---|
| **Identifier** | 0007-A1 |
| **Parent** | RFC 0007, Accepted — sole-maintainer, 2026-12-08 (#302) |
| **Status** | **Accepted — sole-maintainer**, 2026-12-28, in the text of revision 3. See *Acceptance record*, at the end of this amendment |
| **Owner decision** | D5, of the frozen EXP-4B1 plan, retained by the owner on 2026-12-09 |
| **Changes** | Assignment of work between EXP-4B1 and EXP-4B2: §4.2 (two passages), Rollout steps 2 and 3. From revision 2, three clarifications from its review: the exposure rule (§4.2, LOW-2), the count of new `Storage` reads (Scope, §3, LOW-3), and the distinct outcomes of a read (§4.2, Rollout 2, LOW-4). From revision 3, two corrections: which reads have a distinct missing outcome (§4.2, R2-1), and that the raw stored-block read supplies `B` for step 4 (Scope, §3, §4.2, Rollout 3, R2-2) |
| **Does not change** | Any invariant, encoding, hash, signature, consensus rule, storage layout, RPC behaviour, error identifier, or Testing table entry. No requirement is relaxed |

**Reason.** The focused review of the EXP-4B1 implementation (#303, head `cd12e8ed`)
found that this RFC assigned to EXP-4B1 two things that are only used by the lookup of
EXP-4B2:
- the raw stored-block read (step 5);
- the corruption-safe decoding of steps 5 to 7, and the lookup outcomes of T-S1, T-S9 and
  T-S10.

Decision D5 defers them to EXP-4B2, with the lookup they serve. In EXP-4B1 nothing would
call them.

**Allocation after 0007-A1.**

| EXP-4B1 | EXP-4B2 |
|---|---|
| `tx_locations` storage and its atomic write rule (§3) | The production raw stored-block read: `B` and the stored bytes (§4.2 steps 4, 5) |
| Schema 5, and the refusal of earlier directories (§6) | Corruption-safe decoding of the stored block's header and body (steps 6, 7) |
| Length-checked reads of the location, `latest_height`, the height index and the commit path's metadata (steps 2 to 4) | Lookup-time verification of block integrity and location consistency (steps 3 to 8) |
| L1–L5 and their tests; corruption and durability tests | `UNKNOWN`, `INDEX_CORRUPT`, `INDEX_INCONSISTENT`, `NOT_READY`, `STORAGE_UNAVAILABLE` (§4.2, §5.4) |
| Test-only raw-byte inspection, outside `Storage` | The read-only JSON-RPC method (§5) and its tests (T-R) |
| Producer, follower and replay parity | Re-evaluation of per-request resource bounds (review finding R-2) |

**Text replaced.**

| Where | Accepted text | Amended text |
|---|---|---|
| §4.2, *Corruption-safe decoding* | "EXP-4B1 adds length-checked reads for every value in steps 2 to 7, and none of these cases may panic." | No case of steps 2 to 7 may panic. EXP-4B1 adds the reads of steps 2 to 4 and of the commit path's metadata; EXP-4B2 adds those of steps 5 to 7. Its raw stored-block read also supplies `B` for step 4 (revision 3). Followed by *Read outcomes* and *Exposure* (rows below) |
| §4.2, *Read outcomes* (revision 3) | — (new; revision 2 had *Four outcomes*, which required a distinct missing outcome of every read, counters included) | A read that can return an absent record keeps missing, valid, malformed and failed distinct. A counter read keeps valid, malformed and failed distinct; a missing counter is 0. Malformed and failed are distinct errors, never `None`, an absent value, a missing counter's 0, or `UNKNOWN`; the lookup's mapping is EXP-4B2's |
| §4.2, *Exposure* (revision 2) | — (new; revision 1 had "The method is not exposed until steps 1 to 9 are all implemented.") | No production-facing interface returns a location from `tx_locations`, or data derived from one, except as the result of steps 1 to 9; `get_tx_location` has no production-facing caller before EXP-4B2; interfaces that do not read `tx_locations` are unaffected |
| Scope (revision 2) | "one new batch operation, one new read, schema 5" | "one new batch operation, two new reads, schema 5": `get_tx_location` (EXP-4B1) and the raw stored-block read (EXP-4B2) |
| §3, *Storage operations* (revision 2; step 4 added in revision 3) | — (new item) | The raw stored-block read of §4.2 steps 4 and 5, added by EXP-4B2; its signature is an EXP-4B2 design decision |
| §4.2, *New read* | "EXP-4B1 adds it." | EXP-4B2 adds it, with the lookup. EXP-4B1 adds no production read of stored block bytes; its tests use test-only diagnostics outside `Storage` |
| §4.2, *The new read supplies `B`* (revision 3) | — (new) | The raw stored-block read yields the hash stored in the height index, `B`, with the stored bytes of `blocks[B]`. `B` is never computed from the block |
| Rollout 2, files | "(including length-checked readers and the raw stored-block read, §4.2)" | "(including the length-checked readers of §4.2 that EXP-4B1 owns)" |
| Rollout 2, tests | "Tests: T-S, T-M." | T-M, and T-S at the storage layer. The lookup outcomes of T-S1, T-S9 and T-S10 move to EXP-4B2. At the storage layer, T-S9 is an error that identifies a malformed value, distinct from a failed read (revision 2; revision 1 said "a typed storage error") |
| Rollout 3 | files and "Tests: T-R." | Adds the storage files of the raw read, which also supplies `B` (revision 3); adds the lookup outcomes of T-S1, T-S9 and T-S10; Tier 0 (a `Storage` read) |

**Safety.**
- No requirement is removed or weakened. Every step of §4.2, the fail-closed rules (§4.2,
  §5.4, Security), and the stored-bytes check of step 5 still bind the lookup.
- What moves is the milestone that delivers each part. No production-facing interface,
  the method or any other, may return a location without all of them (§4.2, *Exposure*).
- Before EXP-4B2, `get_tx_location` has no production-facing caller, so nothing is served
  unverified in between.
- A malformed value and a failed read stay distinct errors at every layer (§4.2, *Read
  outcomes*), so the lookup can keep `INDEX_CORRUPT` and `STORAGE_UNAVAILABLE` apart.
- Step 5 still compares the stored bytes with a hash it did not compute from them (§4.2, *The
  new read supplies `B`*).

**Compatibility.**
- None for nodes, data or clients: no wire, consensus, storage-encoding or RPC change.
- Schema 5 stays held by the M1 activation condition (§6,
  `SCHEMA_4_EXTERNAL_RETENTION_UNCONFIRMED`).
- The acceptance criteria for **Implemented** (Testing) are unchanged: every T-S, T-M and
  T-R item still has to pass.

**Review.** `RFC_PROCESS.md` does not say how an Accepted RFC is amended. Until it does,
this amendment takes the route of an RFC under the governance mode in force:
1. an explicit, timestamped `READY_FOR_REVIEW` declaration on its pull request;
2. a cooling period of **7 calendar days** from that declaration. RFC 0007 affects locked
   surfaces, and the longer period applies when the classification could be disputed;
3. a written adversarial review;
4. required CI green;
5. zero unresolved CRITICAL or HIGH findings, and every substantive objection addressed;
6. an acceptance record for the amendment, here.

The cooling period of RFC 0007 itself does not count for it.

**Revisions of this proposal.**

| Revision | Head | Content | Governance |
|---|---|---|---|
| 1 | `f8e14608` | The D5 allocation | `READY_FOR_REVIEW` 2026-12-09T02:07:15Z on #304. Written adversarial review: a self-review that found 4 LOW and no CRITICAL or HIGH findings. Owner disposition: LOW-1 at acceptance; LOW-2 to LOW-4 to be fixed before acceptance. Its review period is **superseded** |
| 2 | `0867537a` | Revision 1, plus LOW-2 (*Exposure*), LOW-3 (two new reads) and LOW-4 (*Four outcomes*) | `READY_FOR_REVIEW` 2026-12-09T05:27:20Z on #304. A self-review on 2026-12-11 found R2-1 (MEDIUM) and R2-2 (LOW), and no CRITICAL or HIGH finding. The owner directed both to be fixed. Its review period is **superseded** |
| 3 | this revision | Revision 2, with R2-1 corrected (*Read outcomes*) and R2-2 specified (*The new read supplies `B`*) | Needs its own `READY_FOR_REVIEW` declaration, cooling period and written adversarial review. No earlier period counts toward its acceptance |

LOW-1 is not a text change. The *Status* row stays **Proposed** until a separately
authorized acceptance commit, made before any merge.

**Acceptance record.**

| | |
|---|---|
| **Status** | Accepted — sole-maintainer |
| **Governance mode** | SINGLE_MAINTAINER |
| **Accepted** | 2026-12-28 |
| **Accepted by** | @gkalombo21 (author) |
| **Independent Core Maintainer review** | unavailable — `E(R) = 0` at acceptance |
| **Accepted text** | Revision 3, as carried by `9d6244d8caf30645303338dac46c1616ee40abf8` |
| **READY_FOR_REVIEW** | 2026-12-11T04:04:38Z (#304); cooling period completed 2026-12-18T04:04:38Z |
| **Written adversarial review** | Posted on #304 for revision 3, 2026-12-11T04:04:39Z. It is a self-review, not independent approval |
| **Unresolved findings** | 0 CRITICAL, 0 HIGH. LOW-1 is closed by this record |
| **References** | Checked before acceptance against `dev` at `191f70104bf238f4f8d03f575bd6dea951bf14c8`. What this amendment says of the code still holds |

This record authorizes no merge, no implementation and no activation of schema 5.
