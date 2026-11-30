# RFC 0007 — Transaction Location Index and Read-only Lookup

**Status:** Draft
**Author:** Gilbert Kalombo
**Created:** 2026-11-30
**Tracking:** EXP-4B (no issue)
**Protocol version:** v0.5 → v0.5. No consensus, encoding, hashing, signing or P2P change.
Storage schema 4 → 5. RPC `rpc_v0.4` → `rpc_v0.4.1` (additive).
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
- [x] Storage trait semantics — one new batch operation, one new read, schema 5
- [ ] P2P wire formats
- [ ] Protocol negotiation strings
- [x] RPC method names, params, or return types — one new read-only method, in a new additive RPC version
- [ ] Frame encoding

The REST API, the SDK and the Explorer are not changed by this RFC. Their later
integration is described under Rollout as separately authorized work.

---

## Non-Goals

- Execution results, success or failure of a transaction. Inclusion is not success.
- Finality or confirmations. The protocol defines neither (RFC 0006 Non-Goals).
- Fork choice, reorganization or block replacement. See *Future fork choice*.
- Enumerating every occurrence of a transaction hash in the chain.
- Pending (mempool) status. The mempool is node-local and in memory only
  (`crates/mbongo-node/src/mempool.rs:189-190`).
- Search by address, nonce, task id or any other key.
- Any change to `GET /transactions/:hash` or the rest of the REST API.
- Any write capability.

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

| Path | Call |
|---|---|
| Local production | `produce_block` → `apply_locked(…, Durability::Synced)` (`:1886`) |
| Block pushed by a peer | `main.rs:545` → `receive_block` (`backend.rs:553-583`) → `apply_locked` (`:570`) |
| P2P synchronization and catch-up after restart | `main.rs:641` → `receive_block` → `apply_locked` |
| Tests and `replay_harness` | `apply_block` (`backend.rs:540-543`) → `apply_locked`; the harness compiles `backend.rs` itself (`crates/mbongo-node/src/bin/replay_harness.rs:43`, `:106`) |
| Genesis | `ensure_genesis` (`backend.rs:461-508`) writes block 0 once, in its own batch. Block 0 has no transactions (`:1389-1403`) |

The remaining direct storage writes in `backend.rs` are test fixtures inside
`#[cfg(test)]` (`:2344`, `:2365`, `:2913`). `sync_service.rs` only reads.

**1.3 Execution and storage.** `apply_locked` executes every transaction of the block, in
body order, on a `BlockView` (`:668-672`). Any failure rejects the whole block. It then
builds one list of batch operations (`:684-691`) and writes it with one
`write_batch_with` (`:694-696`). An applied transaction contributes
`PutTransaction(hash, tx)` and `PutTxSeqIndex(seq, hash)` (`BlockView::commit`,
`:1174-1199`). Sequence numbers increase by one per applied transaction (`:1181`).

**1.4 Skipped re-inclusion.** Before applying a transaction, execution looks for a stored
copy of its hash (`:976-997`):

| Stored copy of a… | Outcome |
|---|---|
| `Transfer` or `Stake` | `Executed::Skipped`: the block stays valid, and the transaction changes nothing and writes nothing (`:852-855`, `:996`). Pinned by `a_transaction_included_again_changes_nothing` (`:4146-4157`) |
| `ComputeTask` | the block is rejected (`TaskAlreadyRegistered`, `:995`) |
| `AnchorReceipt` | the block is rejected (`TaskIdAlreadyAnchored`, `:994`) |

The look-up is against storage, never the current view. A byte-identical second copy
within one block is refused by the nonce rule (`InvalidNonce(1)`,
`the_same_transfer_within_one_account_twice_in_a_block_is_refused`, `:4174-4185`).

**1.5 Append-only storage.**
- Blocks are applied only at `tip + 1` (`:608-614`); a block at or below the tip is
  `Held` and ignored (`:560-562`).
- `BatchOp` has no delete operation (`crates/mbongo-storage/src/storage.rs:20-45`), and
  neither store removes a key.
- `latest_height` only grows (`rocksdb.rs:729-743`).
- `height_index[h]` is written only by `apply_locked` for `h = tip + 1` and by
  `ensure_genesis` for `h = 0` when no block 0 exists (`backend.rs:468-469`, `:497-499`).
- There is no fork choice (RFC 0006 Non-Goals, and its "one block per height" rule).

**1.6 Atomicity.**
- **RocksDB:** writes one `WriteBatchWithTransaction` per commit (`rocksdb.rs:659-748`).
- **Memory store:** takes every write lock before applying any operation
  (`crates/mbongo-storage/src/memory.rs:241-254`), so a reader of any one map sees the
  batch entirely or not at all.
- **Durability:** produced blocks are synced; peer blocks on a follower are buffered, so
  a machine crash, but not a process crash, may lose them (`backend.rs:354-360`,
  `storage.rs:115-130`).

**1.7 No read snapshot.** The `Storage` trait has no snapshot or read-transaction API
(`storage.rs:133-308`). Lookups would read key by key.

**1.8 Chain identity.** A store records one chain identity and refuses to open under
another (`rocksdb.rs:22-45`; `rocksdb_identity_is_checked_on_reopen`,
`crates/mbongo-storage/src/lib.rs:872`).

**1.9 Schema handling.** The schema is 4 (`rocksdb.rs:82-87`), with exactly nine column
families (`:89-98`). Nothing is migrated. A stamp above 4, or an unknown or missing column
family, is refused (`rocksdb.rs:22-45`).

### 2. Identifiers and states

Four facts, which this RFC keeps apart:

| Fact | Meaning | Source |
|---|---|---|
| **Accepted** | `submit_transaction` returned the hash | node-local; not persisted |
| **Included** | the transaction appears in a block of this node's chain | blocks |
| **Applied** | the occurrence at which the transaction took effect; exactly one per hash, or none | `Executed::Applied` |
| **Skipped occurrence** | a later occurrence of an applied `Transfer` or `Stake`, with no effect | `Executed::Skipped` |

**Theorem (first inclusion is the applied inclusion).** For every hash with at least one
occurrence in a chain committed by this code, the earliest occurrence in chain order
(height, then position) is the applied one.

*Proof.* A `Skipped` outcome requires a stored copy of the hash (§1.4). A copy is stored
only by `PutTransaction`, only for an applied transaction (§1.3), in an earlier block's
batch, because the look-up never sees the current view. An earlier occurrence in the same
block is impossible: it would have to be applied in this block, and the second copy is then
refused by the nonce rule. So any skipped occurrence has an applied occurrence before it.
`ComputeTask` and `AnchorReceipt` occurrences after the first make the block invalid, so they
never appear in a committed chain. ∎

The index therefore records **the applied occurrence**, which is also the first.

### 3. The index

A new column family, `tx_locations`:

| | Bytes | Encoding |
|---|---|---|
| Key | 32 | the canonical transaction hash, raw |
| Value | 12 | `height: u64` big-endian ‖ `position: u32` big-endian |

- **Fixed width.** A value of any other length is corrupt. Big-endian matches the existing
  `height_index` and `tx_seq_index` keys (`rocksdb.rs:517`, `:588`).
- **Position as `u32`.** It covers `MAX_TX_PER_BLOCK` (1000, `backend.rs:32`) with a wide
  margin, and matches the Explorer's position bound.
- **No version field.** The schema stamp (5) versions the whole layout.
- **Storage operations:**
  - `BatchOp::PutTxLocation(Hash, u64, u32)`;
  - `Storage::get_tx_location(&Hash) -> Result<Option<(u64, u32)>, StorageError>`;
  - a 12-byte value that does not decode is `StorageError::Serialization`, never `None`.

  Both stores implement them identically.
- **Per-block cost:** one entry per applied transaction, so at most 1000 per block.

**Write rule (normative).** In `apply_locked`, for each transaction at body position `i`
whose execution is `Applied`, the batch gains `PutTxLocation(hash, block.header.height, i)`.
- A `Skipped` transaction gains nothing. Its applied location is already stored and must
  never be overwritten.
- No other code path writes `tx_locations`.
- Because every commit path reaches `apply_locked` (§1.2), production, push, sync, catch-up
  and replay all derive identical entries from identical blocks.

**Atomicity (normative).** The block's one batch holds, together:
- `PutBlock`;
- `PutBlockHeightIndex`;
- `PutTransaction`, `PutTxSeqIndex` and `PutTxLocation` for each applied transaction;
- tasks, receipts, accounts and counters.

A committed block is never visible without its locations, nor a location without its
block. There is no separate or best-effort index write.

**Invariants (normative, tested):**
- **L1 — count.** The number of `tx_locations` entries equals `last_included_tx_seq`.
- **L2 — sequence agreement.** For every `s` in `1..=last_included_tx_seq`,
  `tx_locations[tx_seq_index[s]]` exists. The first of these is a block applied, the second
  a count of applied transactions, so the two agree from the same commit.
- **L3 — write once.** Every key of `tx_locations`, `height_index` and `blocks` is written
  at most once and never deleted.

### 4. Lookup and consistency

**Algorithm (node side).** Input: `hash`, already validated (§5).

1. If no chain is bound, return the error `NOT_READY`.
2. Read `L = get_tx_location(hash)`.
   - `None` → `UNKNOWN`.
   - Undecodable → `INDEX_CORRUPT`.
3. Read `tip = get_latest_height()`. If `L.height > tip` → `INDEX_INCONSISTENT`.
4. Read `B = height_index[L.height]` and the block it names.
   - Either missing → `INDEX_INCONSISTENT`.
   - Undecodable → `INDEX_CORRUPT`.
5. Check that `compute_block_hash(block) = B` and `block.header.height = L.height`.
   Otherwise → `INDEX_INCONSISTENT`.
6. If `L.position ≥ block.body.transactions.len()` → `INDEX_INCONSISTENT`.
7. If `compute_tx_hash(block.body.transactions[L.position]) ≠ hash` → `INDEX_INCONSISTENT`.
8. Return `INCLUDED` with `L.height`, `L.position`, `B` and the bound `chain_id`.

A stored location is never returned on its own: steps 3 to 7 verify it against the block
it names.

**Why no snapshot is needed (and when one will be).** The reads in steps 2 to 4 are
separate calls, and storage has no snapshot API (§1.7). They are consistent because of
three properties:
1. **Atomic visibility.** A batch is visible entirely or not at all: RocksDB's write-batch
   semantics, and the memory store's up-front locks (§1.6). The RocksDB property is
   documented by RocksDB, not tested in this repository. Test T-S13 adds an in-repository
   check.
2. **Monotonic reads.** Each later call sees a state at least as recent as the earlier one.
3. **Write once (L3).** No key read here changes once written.

So if step 2 sees `L`, the batch that wrote `L` has committed. That batch also wrote
`height_index[L.height]` and the block, and neither can change afterwards.

**Linearization point:** the read in step 2. The answer is true of this node's store at
that moment, and stays true on that store. It says nothing about other nodes.

The smallest correct mechanism is therefore **no new mechanism**: three normative
invariants, plus verification in steps 3 to 7. **A change that makes any key of
`tx_locations`, `height_index` or `blocks` mutable must, in the same RFC, move this lookup
to a consistent snapshot**, for example a RocksDB snapshot behind a new `Storage` read API.

**Concurrency cases:**

| Case | Behaviour |
|---|---|
| A block is appended during a lookup | The lookup sees the location or not. Either answer was true at step 2. It never takes the writer, so it never delays a commit |
| Simultaneous lookups | Independent reads. No shared mutable state |
| Restart during a lookup | The request fails at the transport. Nothing was written |
| Schema migration (M2 only) | Runs during open, before the RPC server starts. A partially built index is never served |
| Corruption | `INDEX_CORRUPT` or `INDEX_INCONSISTENT`. Never `INCLUDED`, and never `UNKNOWN` for a key whose value cannot be decoded |
| Operator reset (new data directory) | A new store. The index is built from its own blocks (§6) |
| Future fork choice | Out of scope. It must delete or replace locations in the same batch as the blocks it removes, and adopt snapshot reads |

### 5. RPC: `get_transaction_location`

**Version.** The method belongs to **`rpc_v0.4.1`**, an additive minor version of
`rpc_v0.4` (RFC 0006 §7). Its method set is `rpc_v0.4`'s plus this method. Nothing else
changes.

How this resolves the governance documents:
- `rpc_v0.3.md` §9.1 and PROTOCOL_LOCK_v0.4 §8 say any change to the public method set
  needs a new RPC version, so the frozen file is never edited.
- `RFC_PROCESS.md` ("Non-breaking additive change") classes a new optional method as
  additive: a minor version or a new spec file.
- `CONTRIBUTION_TIERS.md` ("New non-conflicting endpoints (requires spec addendum)", in a
  row still labelled "RPC v0.1") agrees that the addition is versioned and specified.

The authority map names `RFC_PROCESS.md` and `CONTRIBUTION_TIERS.md` as normative for
process, and `rpc_v0.3.md` for the contract (`docs/INDEX.md:37`, `:42-43`). Read together
they do not conflict: a new method is a new versioned spec, never an edit of a frozen one.
This RFC is still required, because the storage half changes a Tier 0 key schema.

If `rpc_v0.4.md` is still unwritten when this RFC is accepted, the method may instead be
specified inside `rpc_v0.4` (Q1).

**Discovery.** There is no capability advertisement. A server without the method answers
`-32601`, which already means "unavailable, never that a resource was not found"
(`rpc_v0.3.md:125-129`). Clients of `rpc_v0.3` and `rpc_v0.4` never call it and see no
change. `get_chain_info` is not modified.

**Request.** `params` is an object with exactly one member, `hash`:
- a string of `0x` followed by exactly 64 lowercase hexadecimal characters;
- anything else is `-32602`, before any storage read: another prefix, uppercase, another
  length, extra members, a missing member, `null`, or a non-string.

This is stricter than the REST parser (optional `0x`, any letter case;
`crates/mbongo-core/src/primitives.rs:22-35`) on purpose. One hash has one spelling.

**Results:**

```json
{ "status": "INCLUDED", "transaction_hash": "0x…", "chain_id": "0x…",
  "block_height": 10, "block_hash": "0x…", "position": 2 }

{ "status": "UNKNOWN", "transaction_hash": "0x…", "chain_id": "0x…" }
```

- **`status`** is the stable identifier; `INCLUDED` and `UNKNOWN` are the only values in
  this version.
- **`transaction_hash`** echoes the request.
- **`chain_id`** is the identity the node is bound to. As RFC 0006 §7 requires, a client
  compares it with its own configuration and never adopts it.
- **`block_height` and `position`** are JSON numbers, as `rpc_v0.3` encodes every `u64`
  (`rpc_v0.3.md:71`). Heights may exceed 2^53, so clients must parse integers exactly, as
  the SDK and the Explorer already do. `position` is below 1000.
- **`block_hash`** is the hash of the block at `block_height` in this node's store, read
  from `height_index` and verified (§4).
- **`INCLUDED`** means the transaction was applied at this location on this node's chain.
  It says nothing of execution success, finality, other nodes, or later skipped
  occurrences.
- **`UNKNOWN`** means this node's store holds no applied occurrence. It does not mean the
  transaction is invalid, was never submitted, or is not pending somewhere.

**Errors.** Codes follow `rpc_v0.3`. Messages are not contract. `data.reason` is contract
for this method:

| Condition | Code | `data.reason` |
|---|---|---|
| Malformed params or hash | `-32602` | — |
| No chain bound | `-32603` | `NOT_READY` |
| Storage read failed | `-32603` | `STORAGE_UNAVAILABLE` |
| Location or block undecodable | `-32603` | `INDEX_CORRUPT` |
| Verification failed (§4, steps 3–7) | `-32603` | `INDEX_INCONSISTENT` |

`JsonRpcResponse::error` already carries an optional `data` value
(`crates/mbongo-network/src/rpc.rs:169-174`).

**Recovery.** An `INDEX_CORRUPT` or `INDEX_INCONSISTENT` answer means the store violates
L1–L3. The node keeps serving its other methods. The operator restores the directory from a
known-good copy or rebuilds it by resynchronizing a new directory (§6).

**Bounds.**
- **Response:** at most about 300 bytes.
- **Cost:** two point reads, plus one block read and decode, one block hash and one
  transaction hash. That is never more than `get_block_by_height` already costs for the
  same block, which also serializes the block to JSON.

### 6. Schema 5 and existing directories

The new binary writes schema **5**: the nine schema-4 column families plus `tx_locations`.
Its open sequence is that of `rocksdb.rs:22-45`, with 4 read as 5, plus the rows below.

**M1 — clean boundary (recommended).**

| Directory found | Outcome |
|---|---|
| none, or empty | created with ten column families, stamped 5 |
| stamp 5, this chain | reopened |
| stamp 4 (any content) | **refused**, unchanged, with a message naming schema 5 and this RFC |
| anything else | as for schema 4 today |

- **Index population:** block by block from genesis, by the write rule. There is nothing
  to backfill.
- **Crash handling:** creation interrupted before the stamp resumes, as today.
- **Storage limits:** insufficient disk is a write failure of the batch that needed it.
  That batch is not visible (§1.6), and the node stops committing, as it does today.
- **Rollback:** a schema-5 directory is refused by a schema-4 binary (stamp above 4;
  unknown column family). Rolling back the binary means a new directory.

This repeats the precedent of RFC 0006 ("a clean version boundary… no migration") and
PROTOCOL_LOCK_v0.4 §10. The storage layer has no migration code today ("Nothing is
migrated", `rocksdb.rs:22`). No network holds value (`RFC_PROCESS.md`, "no production
network and no value at risk").

**Recommended sequencing:** schema 5 lands **before** `PROTOCOL_LOCK_v0.5`. Then the first
schema that any locked release ships is 5, and no released schema-4 directory exists to
strand.

**M2 — deterministic backfill (specified, not recommended now).** For use only if a
directory worth preserving exists at activation (Q2):

```
S4  stamp 4, no tx_locations
 └─ create CF tx_locations (empty); write meta tx_locations_next = 0   [one synced step]
S4B stamp 4, tx_locations present, tx_locations_next = n
 └─ repeat while n ≤ tip:
      one synced batch for heights n..m (m bounded so the batch stays below a size cap):
        for each block in height order, each transaction in body order:
          PutTxLocation(hash, h, i) only if the key is absent
                                    and absent from earlier entries of this batch
        tx_locations_next = m + 1
 └─ verify L1, L2 and a full pass of §4 steps 3–7 over every entry
 └─ stamp 5 (synced), delete meta tx_locations_next
S5  stamp 5
```

| Question | Answer |
|---|---|
| Adding a column family safely | Yes, created empty before any entry. Schema-4 binaries then refuse the directory (unknown column family), which is intended |
| When the schema version changes | Only after the verification pass, as the last synced write |
| A crash halfway | Resumes from `tx_locations_next`. Each step is one atomic batch, so no partial height range survives |
| Querying a partial index | Impossible. Migration runs inside open, before the RPC server starts |
| Reopening schema 4 with the new binary | Under M1, refused. Under M2, migrated |
| Opening schema 5 with an older binary | Refused |
| Insufficient disk | The current batch fails and is invisible. The state stays resumable; the operator frees space or falls back to M1 |
| First-inclusion order | Height ascending, then position ascending; put-if-absent gives the first occurrence, which by the theorem of §2 is the applied one |
| Verification against blocks | L1 and L2 (counts and sequence agreement with existing indexes), plus a §4 check of every entry |
| Resuming without duplicates | Keys are hashes, and put-if-absent with height-ordered resumption writes each key once |

**M2 costs:**
- **Startup:** a pass over every stored block, proportional to chain size.
- **Disk:** at most one entry per applied transaction, as under M1.
- **Complexity:** new migration code in a crate that has none.

Hence M1.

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
| Write amplification | One put per applied transaction, next to `PutTransaction` (≥ ~150 bytes) and `PutTxSeqIndex` (40 bytes) in the same batch |
| Worst case per block | 1000 entries, about 44 KB raw |
| Worst-case growth | 1000 transactions every 5 seconds gives ~17.3 million per day, about 0.76 GB raw per day. Devnet volume is orders of magnitude lower |
| Lookup | 2 point reads plus 1 block read (the block is at most 1000 transactions), 1 block hash and 1 transaction hash |
| Startup (M1) | None |
| Startup (M2) | One pass over all blocks |
| Concurrency | Lookups never take the writer and share no mutable state |
| Response size | At most about 300 bytes |

### 9. Future fork choice

Any RFC that introduces block replacement must, in the same batch that removes or replaces
a block:
- delete or rewrite the `tx_locations` entries that block's applied transactions created;
- restore entries for transactions whose applied occurrence moves.

It must also adopt snapshot reads (§4). Until then, L3 holds.

---

## Compatibility

- **Nodes:** no wire or consensus change. Schema-4 and schema-5 nodes interoperate over
  P2P and agree on every block.
- **Data:** under M1, a schema-4 directory is refused by the new binary, and a schema-5
  directory by the old one. Under M2, schema 4 migrates forward only.
- **Clients:** additive. `rpc_v0.3` and `rpc_v0.4` clients are unaffected. A client that
  calls the method on an older node gets `-32601`.
- **SDK and Explorer:** unchanged until separately authorized. The Explorer's read
  allow-list (`mbongo-explorer/lib/rpc.ts:25-31`) is not widened by this RFC.

---

## Security

- **Read-only.** The method writes nothing and takes no writer lock.
- **Bounded.** Its cost is bounded by one block read, and it adds no amplification beyond
  `get_block_by_height`.
- **Existing gap, not introduced here:** the JSON-RPC router has no rate or concurrency
  limit and allows any origin (`crates/mbongo-network/src/server.rs:22-31`). Public
  exposure stays the operator's and the Explorer limiter's concern.
- **Fail closed.** A location the node cannot verify is never returned as `INCLUDED`.
- **Fixed messages.** Messages carry no storage paths or internal text. `data.reason` is a
  closed set.
- **No cross-chain answers.** Responses carry `chain_id`, and the store already refuses
  another chain's directory.
- **No new secret, key or signature handling.** All data returned is public chain data.

---

## Testing

"Today" marks what the current code can already show; everything else needs the
implementation.

**Storage:**

| ID | Case | Today? |
|---|---|---|
| T-S1 | Empty store: no entries; lookup `UNKNOWN` | — |
| T-S2 | Fresh chain: one entry per applied transaction; L1, L2 | — |
| T-S3 | Many transactions per block: positions `0..n-1` | — |
| T-S4 | Skipped re-inclusion keeps the first location; the later occurrence adds nothing | behaviour: yes (`:4146`); index: — |
| T-S5 | Producer and follower derive byte-identical `tx_locations` from the same blocks | pattern exists (`:4364`, `:3510`) |
| T-S6 | RocksDB reopen keeps entries | pattern exists (`:4419`) |
| T-S7 | Memory and RocksDB give identical entries for the same chain | — |
| T-S8 | A failed batch writes no block and no location | injection exists (`backend_durability_tests.rs:26-52`) |
| T-S9 | A 12-byte value corrupted to 11 or 13 bytes → `INDEX_CORRUPT` | — |
| T-S10 | Location above the tip, missing block, position out of range, other hash at the position → `INDEX_INCONSISTENT` | — |
| T-S11 | Another chain's directory refused | yes (`lib.rs:872`) |
| T-S12 | `ComputeTask` and `AnchorReceipt` re-inclusion still reject the block, and leave no entry | behaviour: yes |
| T-S13 | A reader racing commits never sees a location without its block | — |

**Migration** (M1 always; M2 only if chosen):

| ID | Case |
|---|---|
| T-M1 | Empty schema-4 directory, and one with history: refused, unchanged (M1) |
| T-M2 | Schema-5 directory refused by the schema-4 rules; stamp above 5 refused |
| T-M3 | Creation interrupted before the stamp resumes |
| T-M4 (M2) | History backfilled; L1, L2 and a full §4 pass hold |
| T-M5 (M2) | Crash before, during and after population, before the stamp; resumes; no duplicate; same entries |
| T-M6 (M2) | Simulated disk failure mid-migration: invisible, resumable |
| T-M7 (M2) | Large history, with a bounded batch size |

**RPC:**

| ID | Case |
|---|---|
| T-R1 | Included hash: exact fields; `block_hash` equals the height index's |
| T-R2 | Unknown hash → `UNKNOWN` |
| T-R3 | Malformed: uppercase, no `0x`, 63 or 65 hex characters, non-string, extra or missing member → `-32602`, with no storage read |
| T-R4 | No chain bound → `NOT_READY` |
| T-R5 | Storage failure → `STORAGE_UNAVAILABLE` |
| T-R6 | Corrupt and inconsistent entries → their reasons; never `INCLUDED` |
| T-R7 | Concurrent appends and lookups |
| T-R8 | Response size bound; no write method added; other methods unchanged; `-32601` on a schema-4 node |
| T-R9 | Vector `test-vectors/rpc/transaction-location-v1.json`, from the `compute-task-rpc-v3` block, with independent TypeScript derivation |

**Integration** (separately authorized):
- the SDK typed read;
- the Explorer: one lookup, independent re-verification (`getBlockWithHash` plus
  `transactionHash` at the position), then a 303 to `/block/<h>/tx/<p>?block=<hash>`;
- no scan; Node 20 and 24; browser-bundle scan;
- a real-node E2E: inclusion, skipped duplicate, restart, crash injection, limits, chain
  isolation.

**Acceptance criteria for Implemented:**
- every T-S, T-M (for the chosen option) and T-R item passes in CI on the exact SHA;
- `storage_invariants.md` and the `rpc_v0.4.1` specification are written;
- Devnet Convergence and the Compute vertical pass on that SHA.

---

## Rollout

1. `READY_FOR_REVIEW`, cooling period and written adversarial review (`RFC_PROCESS.md`).
   Then acceptance. Until then this RFC is a Draft.
2. **EXP-4B1 — storage.**
   - Files: `crates/mbongo-storage/src/{storage.rs, rocksdb.rs, memory.rs, lib.rs}`, the
     write rule in `crates/mbongo-node/src/backend.rs`,
     `crates/mbongo-node/src/backend_durability_tests.rs`,
     `docs/architecture/storage_invariants.md`.
   - Tests: T-S, T-M.
   - Rollback: a new directory.
   - Tier 0: Core approval.
3. **EXP-4B2 — RPC.**
   - Files: `crates/mbongo-network/src/{server.rs, rpc.rs}`, the RPC backend trait and its
     implementation in `backend.rs`, `docs/specs/rpc_v0.4.1.md` (or `rpc_v0.4.md`, per Q1),
     `test-vectors/rpc/transaction-location-v1.json`.
   - Tests: T-R.
   - Depends on 4B1.
4. **EXP-4B3 — SDK and Explorer** (Tier 2, owner authorization).
   - Files: `sdk/typescript/src/{client.ts, types.ts}` (an additive typed read; version
     under the SDK release policy), `mbongo-explorer/lib/{rpc.ts, transactions.ts}`
     (allow-list plus one method), `mbongo-explorer/app/transactions/`.
   - Positional routes and `?block=` protection unchanged.
   - Depends on 4B2.
5. **EXP-4B4 — real-node E2E** on an isolated loopback chain.
6. **Sequencing:** 4B1 before `PROTOCOL_LOCK_v0.5` (§6). The lock then records schema 5 and
   the RPC version.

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

---

## Open Questions

| # | Question | Proposed answer |
|---|---|---|
| Q1 | `rpc_v0.4.1`, or inside `rpc_v0.4` if that file is still unwritten at acceptance? | `rpc_v0.4.1`, unless `rpc_v0.4.md` is drafted together with this |
| Q2 | M1 or M2? | M1, with schema 5 before `PROTOCOL_LOCK_v0.5` |
| Q3 | Is `data.reason` contract? | Yes, for this method only |
| Q4 | Method name | `get_transaction_location` |
| Q5 | Report later skipped occurrences in a future version? | Not in v1 |
| Q6 | Rate limits on the JSON-RPC server | Separate work; not introduced here |
| Q7 | The `CONTRIBUTION_TIERS.md` row labelled "RPC v0.1" | Clarify in a separate documentation change |
