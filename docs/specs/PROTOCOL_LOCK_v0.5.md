# PROTOCOL LOCK v0.5 — Chain Identity and Authenticated Blocks

> **DRAFT. NOT IN FORCE.** [`PROTOCOL_LOCK_v0.4.md`](PROTOCOL_LOCK_v0.4.md) stays the current lock. This draft freezes
> nothing, authorizes no implementation, and changes no code. It becomes a lock only when every condition of
> [section A](#a-conditions-before-this-can-become-a-lock) is met and the maintainer approves it (gate G4).

| | |
|---|---|
| **Status** | DRAFT (2026-12-16) |
| **Authorizing RFC** | [RFC 0006](../rfcs/0006-chain-identity-authenticated-blocks.md), accepted. [RFC 0007](../rfcs/0007-transaction-location-index.md), accepted; its amendment 0007-A1 is under review (#304) |
| **Read from** | `dev` `2e72e8fb`. Every value below was read in the code or in a test vector at that commit, and must be read again at the commit that is locked |
| **Will supersede** | PROTOCOL_LOCK_v0.4 |
| **Git tag** | `v0.5-devnet-stable`: not created |

## A. Conditions before this can become a lock

| # | Condition | Decided by | State on 2026-12-16 |
|---|---|---|---|
| K1 | Amendment 0007-A1 accepted (#304) | `RFC_PROCESS.md`: 7 days of cooling, adversarial review, then the maintainer | Cooling ends **2026-12-18T04:04:38Z**. No bypass exists |
| K2 | Storage schema 5 merged (#303), after K1 | RFC 0007 §6: schema 5 lands before this lock | Open, and in conflict with `dev` |
| K3 | Activation of schema 5 confirmed | RFC 0007 §6, *Activation condition*: the owner confirms whether a schema-4 database must be preserved | **Open, and no longer theoretical:** the private network `mbongo-private-1` holds schema-4 data. See section 6 |
| K4 | RPC version of the location lookup chosen (EXP-4B2) | RFC 0007 Q1: in `rpc_v0.4` if that is not final, otherwise an additive successor | Open |
| K5 | Reconnection and the `submit_transaction` failure rule implemented | RFC 0006, Rollout 4 | Met since #307 |
| K6 | Every acceptance item of RFC 0006 passes in CI on the exact commit to lock | RFC 0006, *Testing* | To be checked at that commit. Not claimed here |
| K7 | Vectors re-derived independently, and consumed by Rust and by the SDK | Lock v0.4 §11 | To be done at that commit |
| K8 | `storage_invariants.md`, [`rpc_v0.4.md`](rpc_v0.4.md), `INDEX.md` and the node's constants (`PROTOCOL_AUTHORITY`, `RPC_AUTHORITY`) updated together | RFC 0006, Rollout 4 | Open. The node still announces v0.4 and `rpc_v0.3` |
| K9 | Approval at gate G4 | Maintainer | Open |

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
| Storage schema, chain identity, refusal of older directories | Storage | 6 |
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

Code: `BLOCK_SIGNING_DOMAIN`, `primitives.rs`. Vector: `test-vectors/block/block-signature-v1.json` (`8a33a29e`).

### 4. Signature verification

One strict definition for transactions, receipts and blocks (RFC 0006 §3): `s` below the group order; `R` and the key
canonical and not of small order; the equation checked without the cofactor. Code: `verify_ed25519_strict`,
`crates/mbongo-core/src/crypto.rs`. Vectors: `ed25519-strict-v1` (`53fbcd1d`) and `-v2` (`be8654f4`).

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

**Today, on `dev`: schema 4.** Nine column families: the default one, and `accounts`, `blocks`, `transactions`, `meta`,
`height_index`, `tx_seq_index`, `receipts`, `tasks`. The directory stores `chain_id` and the genesis hash. A node refuses
another chain's directory, and any schema below its own. Nothing is migrated.

**To be locked: schema 5,** which adds `tx_locations` (RFC 0007). This section is rewritten once K1 and K2 are met.

**Effect on a running network.** A schema-5 node refuses a schema-4 directory, unchanged. For `mbongo-private-1` this
means:
- its nodes keep working on the binaries they run. Nothing forces an upgrade;
- a follower that upgrades starts from an empty directory and synchronizes again;
- the producer cannot do that alone, since its directory is the source. RFC 0007 defines no migration (M2 is only a
  sketch), so moving the producer needs either a resynchronization from a follower that already holds the whole chain
  under the new schema, which is **untested**, or a new genesis.

Which of these applies is the owner's decision (K3). Until it is made, do not run a schema-5 binary on that network.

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

The contract is [`rpc_v0.4.md`](rpc_v0.4.md), also a draft.

### 10. Activation

A clean boundary, as before: no activation height and no migration. A v0.5 network starts from its own genesis file, in
an empty directory. `mbongo-private-1` already runs these rules, from commit `36888ab6`, before any lock.

### 11. Vectors

The v0.4 fixtures stay as records. The set to lock is the one named in sections 1 to 5, with `receipt-v1` (`acc079af`,
unchanged), `compute-task-rpc-v3` (`81fdef50`) and `chain-info-rpc-v1` (`56988ea3`). The hashes are the first eight
characters of the Git blob at `2e72e8fb`.

## D. What this lock does not claim

- No mainnet or public-testnet readiness, and no human security audit.
- No post-quantum protection. The post-quantum RFC takes this lock as the baseline it changes
  ([foundations, section 5](../architecture/POST_QUANTUM_ARCHITECTURE_FOUNDATIONS.md#5-work-in-order)).
- An anchored receipt proves who signed for a result and for which task, not that the result is right.

## E. Cryptographic agility statement

This document introduces no cryptography. It records Ed25519 and BLAKE3 as the code uses them. What ties the formats to
one signature scheme, and what replacing it would take, is in sections 2 and 3 of the foundations document.
