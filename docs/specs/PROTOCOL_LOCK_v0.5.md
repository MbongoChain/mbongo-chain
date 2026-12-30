# PROTOCOL LOCK v0.5 — Chain Identity and Authenticated Blocks

> **DRAFT. NOT IN FORCE.** [`PROTOCOL_LOCK_v0.4.md`](PROTOCOL_LOCK_v0.4.md) stays the current lock. This draft freezes
> nothing, authorizes no implementation, and changes no code. It becomes a lock only when every condition of
> [section A](#a-conditions-before-this-can-become-a-lock) is met and the maintainer approves it (gate G4).

| | |
|---|---|
| **Status** | DRAFT (2026-12-30) |
| **Authorizing RFC** | [RFC 0006](../rfcs/0006-chain-identity-authenticated-blocks.md), accepted. [RFC 0007](../rfcs/0007-transaction-location-index.md), accepted, with its amendment 0007-A1 (accepted 2026-12-28) |
| **Read from** | `dev` `54e1a737`. Every value below was read in the code or in a test vector at that commit, and must be read again at the commit that is locked |
| **Will supersede** | PROTOCOL_LOCK_v0.4 |
| **Git tag** | `v0.5-devnet-stable`: not created |

## A. Conditions before this can become a lock

**State on 2026-12-30: not ready to lock.** K7, K8 and K9 are open, K3 lacks one confirmation, and K6 has gaps. K7 and K8
need commits that do not exist yet, so the commit to lock is a later one than `54e1a737`. The evidence of K6 has to be
taken again on it.

| # | Condition | Required by | State | Evidence, and the commit it is about |
|---|---|---|---|---|
| K1 | Amendment 0007-A1 accepted | `RFC_PROCESS.md` | **Met** | Accepted 2026-12-28 by the sole maintainer, after the 7 days. The written adversarial review is a self-review, not an independent one. #304, `44c10c43` |
| K2 | Storage schema 5 merged, after K1 | RFC 0007 §6 | **Met** | #303, `5eec67bf` |
| K3 | Activation of schema 5 confirmed: does an external schema-4 database have to be preserved? | RFC 0007 §6, *Activation condition* | **Partly** | Answered for `mbongo-private-1`: it stays on schema 4, on its own branch (section 6). **Missing:** the owner's written confirmation that no other external schema-4 database must be kept |
| K4 | RPC version of the location lookup chosen | RFC 0007 Q1 | **Met** | `rpc_v0.4`, 2026-12-29. Method: #371, `3c0d46ca`. SDK and Explorer: #372, `54e1a737`. One real node: EXP-4B4, below |
| K5 | Reconnection and the `submit_transaction` failure rule implemented | RFC 0006, Rollout 4 | **Met** | #307, `a20193f1`. Their tests pass on `54e1a737` (K6) |
| K6 | Every item of RFC 0006, *Testing*, passes in CI on the exact commit to lock | RFC 0006, *Acceptance criteria* | **Not met** | Rehearsed on `54e1a737`, with the gaps below. No evidence exists for the commit to lock |
| K7 | Vectors derived independently, derived again at the lock, and consumed by Rust and by the SDK | RFC 0006, *Testing*; lock v0.4 §11 | **Not met** | See *K7* below. `state-root-v1` has no TypeScript consumer |
| K8 | `storage_invariants.md`, [`rpc_v0.4.md`](rpc_v0.4.md), `INDEX.md` and the node's constants agree | RFC 0006, Rollout 4 | **Partly** | See *K8* below. The node still announces `PROTOCOL_LOCK_v0.4` and `rpc_v0.3` |
| K9 | Approval at gate G4 | Maintainer | **Open** | None. G4 also asks for S3's own approval. The decision log records none, and #207 is open |

### K6: what `54e1a737` shows

CI run [52678720799](https://github.com/MbongoChain/mbongo-chain/actions/runs/52678720799) (push, first attempt): 13 jobs
succeeded, including Devnet Convergence, the compute vertical, and the replay harness, which goes through `apply_block`.
The live SEV-SNP job was **skipped**. Each item of *Testing* was matched by hand to named tests that ran there.

Three items are narrower in the tests than in the RFC:
- **`state_root` is not shared with the TypeScript SDK.** This is K7.
- **Copies of a transaction, "for each transaction type […] with a vector".** The vectors hold copies of a `Transfer` only.
  Rust tests, with no vector, cover a stored copy of the three other types. No test was found for an exact second copy of
  those types in one block. For `ComputeTask` and `AnchorReceipt`, the tests repeat the `task_id` under the next nonce.
- **Strict negatives "for blocks, transactions and receipts".** Transactions have every form. Receipts have no case for a
  non-canonical `R` or key, and blocks none for a non-canonical key. One function verifies all three.

The maintainer may accept the last two as they are, in writing, or ask for the missing cases.

**EXP-4B4** ([run 52692559960](https://github.com/MbongoChain/mbongo-chain/actions/runs/52692559960), sources of
`54e1a737`) checked `get_transaction_location`, the SDK and the Explorer against one node on schema 5, with a restart. It
says nothing about several nodes, a machine crash, `mbongo-private-1`, or the other items of RFC 0006.

### K7: what is established

- **Recorded derivation.** Each vector's file or README says how it was derived without the Rust crates or the SDK. Those
  scripts are not in the repository, except the test that derives `transaction-location-v1`.
- **Checked again on 2026-12-30.** A throwaway script, with its own BLAKE3, strict Ed25519 and SCALE, and OpenSSL for
  signatures, recomputed the hashes, signatures, verdicts and state roots of the 13 files of section 11 and of
  `ed25519-strict-v1`, as they are at `54e1a737`: 651 comparisons, no mismatch. A changed digit was detected in each file.
  The script is not in the repository, so this cannot be repeated from it, and it does not replace the derivation at the
  commit to lock. Its rule for `transactions_root` comes from the code, since no RFC or lock states the format of the
  length (section 3). It does not cover the refusal reasons of malformed genesis files, nor the `state_transition` cases
  of `nonce-boundary-v2`.
- **Consumers.** Rust and TypeScript tests both read every file of section 11 except `state-root-v1`, which only Rust
  reads.

### K8: what remains

- `PROTOCOL_AUTHORITY` and `RPC_AUTHORITY` in `crates/mbongo-node/src/main.rs`, and the same in
  `src/bin/compute_vertical.rs`. This is a code change, and it needs its own pull request.
- `storage_invariants.md` describes schema 5. Its activation line waits for K3, and its line on the block hash still says
  "header", where RFC 0006 §3 hashes the whole block.
- `rpc_v0.4.md`: one open point, whether the `data.kind` values are contract.

A lock is not S4 acceptance, and S4 comes after it. The open findings of S4 (criteria A1, A5 and A6 of the forwarding
listener) concern a node's resources and latency, not these surfaces, and stay open.

## B. v0.4 to v0.5: what changes

Everything frozen at v0.4 stays frozen unless a section below restates it.

| Change | Class | Section |
|---|---|---|
| A network is defined by a genesis file, and named by a `chain_id` | Consensus | 1 |
| Transaction signatures are bound to a network | Consensus | 2 |
| Blocks name their producer and carry its signature | Encoding, consensus | 3 |
| One strict definition of Ed25519 verification | Consensus | 4 |
| `state_root` commits to what each block changes | Consensus | 5 |
| Storage schema 5, chain identity, refusal of older directories | Storage | 6 |
| Rules (t) to (w), and a normative transfer definition | Consensus | 7 |
| P2P identifiers carry the version and the network | P2P | 8 |
| `rpc_v0.4` | RPC | 9 |

**Not changed:** the `Transaction` field order and hash; `TransactionType` and `TransactionPayload` indexes; `ComputeTask`,
its encoding and `task_id`; `Receipt`, its encoding, hash and signed bytes; rules (a) to (s) and their order;
`MAX_EXECUTION_SPEC_BYTES` (1,024); the receipt metadata bound (4,096); P2P message shapes, framing (16 MiB) and
`MAX_RANGE` (256).

## C. Surfaces to lock

### 1. Genesis and network identity

- The file format `mbongo-genesis:v1`, its canonical form and its refusals, as RFC 0006 §1 defines them. At most 1 MiB.
- Exactly one authority.
- `chain_id = BLAKE3("mbongo:chain-id:v1" || file bytes)`, 32 bytes.
- The genesis block is derived, never received: height 0, zero parent, zero producer and signature.

Code: `crates/mbongo-core/src/genesis.rs`. Vector: `test-vectors/genesis/genesis-v1.json` (`9b9adbac`).

### 2. Transaction signing

```text
signed bytes = "mbongo-tx:v2" || chain_id || SCALE(tx_type, sender, receiver, amount, nonce, payload)
```

The encoding of a transaction and its hash do not change. Code: `TX_SIGNING_DOMAIN`,
`crates/mbongo-core/src/primitives.rs`. Vectors: `compute-task-v2` (`e8864838`), `anchor-binding-v2` (`ceb4eeb8`),
`anchor-receipt-v2` (`a1922615`), `nonce-boundary-v2` (`4b0eeebb`).

### 3. Blocks

- `BlockHeader`, in this order: `parent_hash`, `state_root`, `transactions_root`, `timestamp`, `height`, `producer`.
- `Block`, in this order: `header`, `body`, `producer_signature` (64 bytes).
- `producer_signature` is Ed25519 over the 32 bytes of `BLAKE3("mbongo-block:v1" || chain_id || SCALE(header))`.
- The block hash is BLAKE3 over the SCALE of the whole block, signature included.
- `transactions_root` is BLAKE3 over the body's transactions in order, each written as the length of its SCALE encoding
  (`u32`, little-endian) and then that encoding. An empty body gives the BLAKE3 of no bytes. The rule is not new, but no
  earlier lock or RFC wrote it down.

Code: `BLOCK_SIGNING_DOMAIN` and `compute_transactions_root`, `primitives.rs`. Vectors:
`test-vectors/block/block-signature-v1.json` (`8a33a29e`), and for a body that is not empty `compute-task-rpc-v3`
(`81fdef50`).

### 4. Signature verification

One strict definition for transactions, receipts and blocks (RFC 0006 §3): `s` below the group order; `R` and the key
canonical and not of small order; the equation checked without the cofactor. Code: `verify_ed25519_strict`,
`crates/mbongo-core/src/crypto.rs`. Vector: `ed25519-strict-v2` (`be8654f4`), which supersedes `-v1` (`53fbcd1d`).

The scheme is Ed25519 only. An address is the 32-byte key itself. No field names a scheme: changing that is the subject
of the post-quantum RFC, not of this lock.

### 5. State commitment

```text
state_root(0) = BLAKE3("mbongo:state:v1" || chain_id || SCALE(allocations))
state_root(h) = BLAKE3("mbongo:state:v1" || state_root(h-1) || SCALE(changes))
```

- The content and order of `changes` are those of RFC 0006 §4.
- The `Account` encoding becomes consensus: `address` (32 bytes), `balance` (`u128`), `nonce` (`u64`), in that order.
- It is a hash chain, not a Merkle root. It gives no membership proof.

Code: `crates/mbongo-core/src/state.rs`, `account.rs`. Vectors: `state-root-v1` (`690d24cc`), `account-v1` (`2960c1be`).

### 6. Storage

**To be locked: schema 5,** which `dev` has written since #303 (`5eec67bf`). Ten column families: the default one, and
`accounts`, `blocks`, `transactions`, `meta`, `height_index`, `tx_seq_index`, `receipts`, `tasks` and `tx_locations`.
- `tx_locations` maps a transaction hash to 12 bytes: the height (`u64`, big-endian), then the position in the body
  (`u32`, big-endian). There is one entry for each applied transaction, written in the batch of its block, and never
  changed.
- The directory stores `chain_id` and the genesis hash. A node refuses another chain's directory.
- A directory of any earlier schema is refused and left unchanged. Nothing is migrated. A schema-4 binary refuses a
  schema-5 directory.
- `state_root` does not cover `tx_locations`. The schema is local to a node: it changes no block, no signature and no P2P
  identifier.

The rules in full are in [`storage_invariants.md`](../architecture/storage_invariants.md).

**Schema 4 is kept for `mbongo-private-1` only.** By the maintainer's decision, that network stays on schema 4, and its
future binaries come only from the protected branch `maintenance/mbongo-private-1-schema4` (`448df72b`), never from `dev`.
- This lock's storage section will not describe that network. The lock moves nothing there.
- No binary built from `dev` since `5eec67bf` may be run on its directories. It would refuse them and leave them
  unchanged.
- Moving it to schema 5 later is a separate decision. RFC 0007 defines no approved migration (M2 is only a sketch).
  Synchronizing a schema-5 node from a schema-4 one is **untested**.

### 7. Validity

Order of checks for a block, read in `apply_locked`, `crates/mbongo-node/src/backend.rs`:

| Order | Check | Error |
|---|---|---|
| 1 | `height` is the next one | `BadHeight` |
| 2 | `parent_hash` is the hash of the tip | `BadParent` |
| 3 | `transactions_root` matches the body | `TransactionsRootMismatch` |
| 4 | (t) the producer is `authorities[0]` | `UnauthorizedProducer` |
| 5 | (u) the producer's signature verifies | `InvalidBlockSignature` |
| 6 | (v) `timestamp` is not before the parent's | `InvalidTimestamp` |
| 7 | Each transaction in body order: rules (a) to (s), unchanged | As in v0.4 §5 |
| 8 | (w) `state_root` is the value computed locally | `StateRootMismatch` |

The first failure rejects the block, and nothing is written.

**Transfers** follow RFC 0006 §6, which supersedes v0.4 where they differ, with its invariants I1 to I4. In particular,
only genesis creates balances, and no block changes the total. A `Stake` transaction follows the same path: it moves
balance and records no stake. **No fee, issuance, reward or staking rule exists, and this lock adds none.**

**Producer obligations** (RFC 0006 §3), such as one block per height and waiting until caught up, bind the producer. A
receiving node cannot check them.

### 8. P2P identifiers

| Identifier | Value | Role |
|---|---|---|
| Sync | `/mbongo-sync/3/<c>` | Negotiation gate |
| Block notify | `/mbongo/block_notify/0.3.0/<c>` | Negotiation gate |
| Identify | `/mbongo/0.5.0` | Informational only |

`<c>` is the first 16 lowercase hex characters of `chain_id`. Nodes of another network or version fail to negotiate, so
the gap recorded in v0.4 §9 is closed.

### 9. RPC

The contract is [`rpc_v0.4.md`](rpc_v0.4.md), also a draft: eight methods, of which `get_chain_info` and
`get_transaction_location` are new.

### 10. Activation

A clean boundary, as before: no activation height and no migration. A v0.5 network starts from its own genesis file, in
an empty directory. `mbongo-private-1` already runs the consensus and P2P rules of this draft, from commit `36888ab6`,
before any lock, on storage schema 4 (section 6).

### 11. Vectors

The v0.4 fixtures stay as records, and so does `ed25519-strict-v1`. The set to lock is 13 files. The hashes are the first
eight characters of the Git blob at `54e1a737`.

| Fixture in `test-vectors/` | Blob | Section | Rust | TypeScript |
|---|---|---|---|---|
| `genesis/genesis-v1.json` | `9b9adbac` | 1 | yes | yes |
| `compute-task/compute-task-v2.json` | `e8864838` | 2 | yes | yes |
| `compute-task/anchor-binding-v2.json` | `ceb4eeb8` | 2 | yes | yes |
| `transaction/anchor-receipt-v2.json` | `a1922615` | 2 | yes | yes |
| `transaction/nonce-boundary-v2.json` | `4b0eeebb` | 2 | yes | yes |
| `block/block-signature-v1.json` | `8a33a29e` | 3 | yes | yes |
| `signature/ed25519-strict-v2.json` | `be8654f4` | 4 | yes | yes |
| `state/state-root-v1.json` | `690d24cc` | 5 | yes | **no** (K7) |
| `account/account-v1.json` | `2960c1be` | 5 | yes | yes |
| `receipt/receipt-v1.json` | `acc079af` | unchanged since v0.3 | yes | yes |
| `rpc/compute-task-rpc-v3.json` | `81fdef50` | 3 and 9 | yes | yes |
| `rpc/chain-info-rpc-v1.json` | `56988ea3` | 9 | yes | yes |
| `rpc/transaction-location-v1.json` | `72f1a086` | 9 | yes | yes |

## D. What this lock does not claim

- No mainnet or public-testnet readiness, and no human security audit.
- No post-quantum protection. The post-quantum RFC takes this lock as the baseline it changes
  ([foundations, section 5](../architecture/POST_QUANTUM_ARCHITECTURE_FOUNDATIONS.md#5-work-in-order)).
- An anchored receipt proves who signed for a result and for which task, not that the result is right.

## E. Cryptographic agility statement

This document introduces no cryptography. It records Ed25519 and BLAKE3 as the code uses them. What ties the formats to
one signature scheme, and what replacing it would take, is in sections 2 and 3 of the foundations document.
