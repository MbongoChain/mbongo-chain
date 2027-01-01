# Storage Invariants

This document defines invariants that must hold for the Phase 1 storage layer.

---

## Account Invariants

- **balance non-negative:** `account.balance >= 0` at all times. No overdraft.
- **nonce monotonic:** For each account, `nonce` never decreases. Each transaction increments sender nonce by exactly 1.

---

## Transaction Invariants

- **hash includes signature:** Transaction hash is computed over the full SCALE-encoded transaction, including the signature field.
- **tx_seq monotonic:** Within a block, transactions are ordered. Nonce ordering is enforced at validation time.
- **applied at most once:** A transaction hash is applied in at most one block, its first occurrence. A later block may include a stored `Transfer` or `Stake` again; it is skipped and changes nothing (Lock §5). A stored `ComputeTask` or `AnchorReceipt` included again makes its block invalid.

---

## Block Invariants

- **height strictly increasing:** Block height N+1 is only valid if block N exists. No gaps.
- **parent linkage required:** `block.header.parent_hash` must equal the hash of the block at `height - 1`.
- **deterministic SCALE hash:** Block hash is `BLAKE3(SCALE(Block))`, over the whole block: header, body and `producer_signature` (RFC 0006 §3). Same bytes produce same hash.

---

## Atomicity Guarantees

- **write_batch usage:** All state changes for a block are applied in a single RocksDB `WriteBatch`. Commit or rollback as a unit. The block's transaction locations are part of it (see below).
- **no partial state writes:** If any write in the batch fails, the entire batch is aborted. No partial application of a block.

---

## Receipt Invariants (RFC 0002 Phase 1)

- **opaque values:** The `receipts` column family maps a raw 32-byte `task_id` key to opaque receipt bytes. The storage layer never decodes, validates, hashes, or inspects them; all receipt validation lives above storage (see [RFC 0002](../rfcs/0002-receipt-anchoring-v0.3.md) §6.1).
- **batch-only writes:** Receipts are written exclusively through `BatchOp::PutReceipt` inside the shared atomic `write_batch`. There is no standalone insert API, and no check-then-insert semantics at the storage level; `task_id` uniqueness is a consensus rule enforced before the batch is built.
- **derived state:** The `receipts` column family is fully derived from chain blocks and is deterministically reconstructed by replay from genesis.

---

## Task Invariants (RFC 0005 §4)

- **opaque values:** The `tasks` column family maps a raw 32-byte `task_id` key to the canonical SCALE `ComputeTask` bytes. The storage layer never decodes, validates, hashes, or inspects them; rules (k)–(p) live above storage, exactly as receipt validation does.
- **batch-only writes:** Tasks are written exclusively through `BatchOp::PutTask` inside the shared atomic `write_batch`, in the same batch as the block, transactions, accounts, indexes and receipts. There is no standalone insert API; `task_id` uniqueness (rule p) is a consensus rule enforced before the batch is built.
- **derived state, no status:** *submitted* is the presence of a `task_id` in `tasks`; *completed* is its presence in `receipts`. No status field is stored (RFC 0005 §4.1). Both column families are fully derived from chain blocks and deterministically reconstructed by replay from genesis.

---

## Transaction Location Invariants (RFC 0007 §3, storage schema 5)

[RFC 0007](../rfcs/0007-transaction-location-index.md) is the authority for
this section; it summarizes what EXP-4B1 and EXP-4B2 implement.

- **layout:** the `tx_locations` column family maps a canonical transaction
  hash (`BLAKE3(SCALE(Transaction))`, signature included; 32 raw bytes) to
  where it was applied: `height` (`u64` big-endian) then `position` (`u32`
  big-endian), 12 bytes. The memory store keeps the same keys and values.
- **write rule:** `apply_locked`, which every commit path reaches, adds
  `BatchOp::PutTxLocation(hash, height, position)` for each transaction whose
  execution is `Applied`, at its height and its position in the block body.
  A skipped re-inclusion of a `Transfer` or a `Stake` adds nothing, so the
  first applied location is kept. Production's selection view writes
  nothing. There is no single-key writer. A position that does not fit in
  `u32` fails the batch (a node-local guard, not a validity rule).
- **atomic with the block:** the locations are in the block's one batch,
  with the block, its height index, its transactions, their sequences, tasks,
  receipts and accounts. A committed block is never visible without its
  locations, nor a location without its block. A refused block or a failed
  batch leaves none.
- **L1, count:** the index holds exactly `N = last_included_tx_seq`
  entries.
- **L2, coverage:** for every `s` in `1..=N`, the hash at `tx_seq_index[s]`
  has a location.
- **L3, write once:** every key of `tx_locations`, `height_index` and
  `blocks` is written at most once and never deleted. `BatchOp` has no delete
  operation, blocks are applied only at `tip + 1`, and there is no fork
  choice.
- **L4, location correctness:** every entry `(height, position)` names the
  block indexed at `height`, whose header says `height`, whose stored bytes
  hash to its index entry, and whose body holds, at `position`, the
  transaction with that hash.
- **L5, order:** in sequence order `1..=N`, locations strictly increase in
  `(height, position)`.
- **malformed values:** every reader the index and the commit path depend on
  is length-checked: the height index and sequence index (32 bytes),
  `latest_height`, `tx_seq` and `last_included_tx_seq` (8 bytes), and
  locations (12 bytes). A stored value of the wrong length is
  `StorageError::Serialization`, never a panic and never "absent". A database
  failure is `StorageError::Database`. An absent counter is 0: after the
  genesis, `latest_height` is absent and means height 0. A malformed
  `latest_height` fails a batch before anything is written.
- **one writer:** a batch indexing a height reads `latest_height` outside
  the batch and raises it, never lowers it. That is sound only with one
  writer at a time: every commit holds the node's single writer lock
  (`Writer`) from its first read to the end of its batch.
- **lookups without a snapshot:** the storage layer has no snapshot API. A
  reader that sees a location also sees its block, because the batch that
  wrote the location wrote the block, and L3 keeps both unchanged. This
  depends on atomic batch visibility with the RocksDB options in use, on one
  writer, and on L3. A change that makes any of these keys mutable must move
  lookups to a snapshot in the same RFC (RFC 0007 §4.3, §9).
- **checked before it is served:** `get_tx_location` returns what is stored
  and checks nothing. Its only caller that answers anyone is the lookup of
  `get_transaction_location`, which applies every check of RFC 0007 §4.2
  first. A new interface that returns a location goes through that lookup.
- **raw stored-block read:** `get_stored_block(height)` returns the hash held
  by the height index with the bytes stored under it, undecoded. The hash is
  the stored one, never one computed from the bytes, so that comparing the two
  means something. A missing index entry, an entry without its block, a value
  that is not 32 bytes (`StorageError::Serialization`) and a failed read
  (`StorageError::Database`) are four different answers.
- **evidence:** the full index is compared with one derived from the stored
  chain, entry for entry, by test-only diagnostics on the concrete stores
  (the `test-diagnostics` feature of `mbongo-storage`, enabled only by
  `mbongo-node`'s dev-dependencies). They are not on the `Storage` trait and
  are not served over RPC or REST. The replay harness checks the index key by
  key.

---

## Schema Versioning (RFC 0002 §5, RFC 0006, RFC 0007 §6)

- **version key:** `meta` key `schema_version` (`u32`, big-endian). **The
  current version is 5**: the column families of schema 4 (`accounts`,
  `blocks`, `transactions`, `meta`, `height_index`, `tx_seq_index`,
  `receipts`, `tasks`) and `tx_locations`. Schema 4 (RFC 0006) added the chain
  identity in `meta`.
- **nothing is migrated:** a directory of any earlier schema is refused and
  left unchanged: stamps 1 to 4, and the nine schema-4 column families
  without a stamp (an interrupted creation by an earlier binary). It is never
  given a column family or a stamp. Every decision is first taken on a
  read-only view of the database.
- **interrupted creation:** ten empty column families without a stamp are a
  schema-5 creation interrupted before its stamp; they are stamped 5. Stamp 5
  with nothing else is resumed at the genesis.
- **activation:** a schema-5 binary must not be run against an existing
  schema-4 directory whose data must be kept. The owner decided on 2026-12-31
  that `mbongo-private-1` is the only external schema-4 database that the
  project undertakes to keep and maintain for the MVP. It stays on schema 4,
  and its binaries come only from the branch
  `maintenance/mbongo-private-1-schema4`. This answers the activation
  condition of RFC 0007 §6 (`SCHEMA_4_EXTERNAL_RETENTION_UNCONFIRMED`). It
  authorizes no migration and no deletion of data: each needs its own
  authorization.
- **downgrade:** not supported. A schema-4 binary refuses a schema-5
  directory (unknown column family `tx_locations`). Rolling back the binary
  means a new data directory.
- **history:** schemas 1 (v0.2), 2 (v0.3, `receipts`) and 3 (v0.4, `tasks`)
  were once migrated on open. Since schema 4 no version is migrated.
