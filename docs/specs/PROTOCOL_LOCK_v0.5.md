# PROTOCOL LOCK v0.5 — Chain Identity and Authenticated Blocks

> **CANDIDATE. NOT IN FORCE.** [`PROTOCOL_LOCK_v0.4.md`](PROTOCOL_LOCK_v0.4.md) stays the current lock. This document
> freezes nothing yet. It takes effect when every condition of [section A](#a-conditions-before-this-can-become-a-lock) is
> met, the maintainer has approved it (gate G4), and the tag `v0.5-devnet-stable` is on the commit that was qualified.

| | |
|---|---|
| **Status** | CANDIDATE (2027-01-01) |
| **Authorizing RFC** | [RFC 0006](../rfcs/0006-chain-identity-authenticated-blocks.md), accepted. [RFC 0007](../rfcs/0007-transaction-location-index.md), accepted, with its amendment 0007-A1 (accepted 2026-12-28) |
| **Read from** | `dev` `54e1a737`: every value below was read there, in the code or in a test vector. Read again for this candidate on 2027-01-01: [the values, read again](#the-values-read-again) |
| **Will supersede** | PROTOCOL_LOCK_v0.4 |
| **Git tag** | `v0.5-devnet-stable`: not created |

## A. Conditions before this can become a lock

**State on 2027-01-01: a candidate, not qualified.** K6, K7 and K9 are open. The commit to lock is the one that the merge of
[#336](https://github.com/MbongoChain/mbongo-chain/pull/336) creates on `dev`. This document is part of that commit, so it cannot name it, and it
cannot hold the evidence about it. Every run before that commit is a rehearsal.

**Order of the freeze,** decided by the maintainer on 2026-12-31:
1. The corrections of two tests are merged: [#376](https://github.com/MbongoChain/mbongo-chain/pull/376), `0b9e46a0`.
2. #336 makes this document and `rpc_v0.4.md` `CANDIDATE`, with the final names of the node. The maintainer authorizes its
   merge on the exact commit.
3. K6 and K7 are qualified together on the exact commit that the merge creates on `dev`, by its push CI, Devnet Convergence
   included.
4. The maintainer decides on S3 (#207), then on G4.
5. After that approval, the tag is created on the qualified commit.

If a correction is needed after step 2, the commit it creates on `dev` is the new candidate, and step 3 starts again. The
evidence and the decisions of steps 3 to 5 are recorded in #336, and then by a later commit that changes documents only.

| # | Condition | Required by | State | Evidence, and the commit it is about |
|---|---|---|---|---|
| K1 | Amendment 0007-A1 accepted | `RFC_PROCESS.md` | **Met** | Accepted 2026-12-28 by the sole maintainer, after the 7 days. The written adversarial review is a self-review, not an independent one. #304, `44c10c43` |
| K2 | Storage schema 5 merged, after K1 | RFC 0007 §6 | **Met** | #303, `5eec67bf` |
| K3 | Activation of schema 5 confirmed: does an external schema-4 database have to be preserved? | RFC 0007 §6, *Activation condition* | **Met** | Decided by the maintainer on 2026-12-31: `mbongo-private-1` is the only one that the project undertakes to keep and maintain for the MVP. It stays on schema 4, on its own branch ([record](https://github.com/MbongoChain/mbongo-chain/pull/336#issuecomment-8247497589), section 6) |
| K4 | RPC version of the location lookup chosen | RFC 0007 Q1 | **Met** | `rpc_v0.4`, 2026-12-29. Method: #371, `3c0d46ca`. SDK and Explorer: #372, `54e1a737`. One real node: EXP-4B4, below |
| K5 | Reconnection and the `submit_transaction` failure rule implemented | RFC 0006, Rollout 4 | **Met** | #307, `a20193f1`. Their tests pass on `54e1a737` (K6) |
| K6 | Every item of RFC 0006, *Testing*, passes in CI on the exact commit to lock | RFC 0006, *Acceptance criteria* | **Not met** | To qualify on the commit to lock. Rehearsed on `108b2ec7`, where the gaps of the tests are filled. See *K6* below |
| K7 | Vectors derived independently, derived again at the lock, and consumed by Rust and by the SDK | RFC 0006, *Testing*; lock v0.4 §11 | **Not met** | To qualify on the commit to lock, with K6. The tools are merged (#373) and were rehearsed on `108b2ec7`. See *K7* below |
| K8 | `storage_invariants.md`, [`rpc_v0.4.md`](rpc_v0.4.md), `INDEX.md` and the node's constants agree | RFC 0006, Rollout 4 | **Met here** | This commit makes both documents `CANDIDATE` and gives the node its final names. Its tests refuse one without the other. They must pass on the commit to lock, with K6. See *K8* below |
| K9 | Approval at gate G4 | Maintainer | **Open** | None. G4 also asks for S3's own approval. The decision log records none, and #207 is open |
| K10 | The rule for `transactions_root` decided | Maintainer | **Met** | Section 3.1 adopted by the maintainer on 2026-12-30, as it stood at `11a39df2`. Record: [section F](#f-decision-transactions_root) |

### K6: obtained, and still to produce

| | Obtained, on `108b2ec7` | To produce, on the exact commit to lock |
|---|---|---|
| Items of *Testing* | Push run 52891689574, below | The same jobs, on a push to `dev`: Devnet Convergence does not run on a pull request |
| The gaps of the tests | Filled by #373 | The new cases pass there |
| Location lookup on a real node | EXP-4B4, one node, on the sources of `54e1a737` | Not an item of *Testing*. The maintainer decides whether to repeat it |

Nothing in the middle column counts for another commit, even if the code it tests did not change.

**Detail of what was obtained.** `108b2ec7` is the merge of #373 into `dev`. The first attempt of its push run
([run 52891689574](https://github.com/MbongoChain/mbongo-chain/actions/runs/52891689574)) succeeded: 13 jobs passed,
Devnet Convergence and the compute vertical among them. The live SEV-SNP job was **skipped**. Rust Checks reported 1,682
passes, no failure and 20 ignored tests. The TypeScript SDK ran on Node 20.19.0 and on Node 24.

The earlier rehearsal, on `54e1a737`
([run 52678720799](https://github.com/MbongoChain/mbongo-chain/actions/runs/52678720799)), matched each item of *Testing*
by hand to named tests, and found three places where the tests were narrower than the RFC. #373 filled them, and changed
no product code:
- **`state_root` shared with the TypeScript SDK.** `sdk/typescript/test/state-root.test.mjs` recomputes the 11 roots.
- **Copies of a transaction, "for each transaction type […] with a vector".** `repeated-transactions-v1` holds seven exact
  copies of a `Stake`, a `ComputeTask` and an `AnchorReceipt`. A test runs them on a node.
- **Strict negatives "for blocks, transactions and receipts".** `ed25519-strict-receipt-block-v1` adds the non-canonical
  key and `R` of a receipt, and the non-canonical key of a block. Tests run them through the receipt check, `apply_block`,
  admission and the genesis file.

The new cases found no difference between the node and RFC 0006.

**EXP-4B4** ([run 52692559960](https://github.com/MbongoChain/mbongo-chain/actions/runs/52692559960), sources of
`54e1a737`) checked `get_transaction_location`, the SDK and the Explorer against one node on schema 5, with a restart. It
says nothing about several nodes, a machine crash, `mbongo-private-1`, or the other items of RFC 0006.

### K7: obtained, and still to produce

| | Obtained | To produce, on the exact commit to lock |
|---|---|---|
| Independent derivation, in the repository | On `108b2ec7`: 15 files, 1,567 comparisons, no mismatch, on Node 20.19.0 and 24 | `node derive.mjs --self-test` passes there, in CI, with the same 15 files |
| `state-root-v1` read in TypeScript | On `108b2ec7`: a test recomputes its 11 roots | The test passes there |
| The files read by Rust and by TypeScript | On `108b2ec7`, as section 11 lists them | The same tests pass there |
| Blobs of section 11 | Read at `108b2ec7` | Read again, and compared with section 11 |

The evidence is in the same push run, in its Rust Checks and both TypeScript SDK jobs.

Limits of what was obtained:
- **An earlier check, 2026-12-30.** A throwaway script with its own BLAKE3, strict Ed25519 and SCALE recomputed the 13
  files and `ed25519-strict-v1` at `54e1a737`: 651 comparisons, no mismatch. It is not in the repository, so it cannot be
  repeated from it.
- **Rules read from the code or the vectors.** The README of the derivation lists them. For these, it shows
  agreement, not a second source. `transactions_root` was one of them. It now has a written rule (section 3.1), but that
  text was itself written from the code.
- **Shared libraries.** The derivation uses the same `@noble` packages as the SDK.
- **Review.** Only its author has reviewed it.

### K8: what agrees in this commit

- **The announcement.** At start-up the node prints `Protocol: PROTOCOL_LOCK_v0.5 (rpc_v0.4, storage schema 5)`. The compute
  vertical requires that exact line from each of its three nodes. The line is informational: no peer reads it. It names the
  lock that this source implements. It does not say that the lock is in force: only the tag does.
- **Its link to the documents.** The tests of `crates/mbongo-node/src/version.rs` require these names while this document and
  `rpc_v0.4.md` are both `CANDIDATE` or `FROZEN`, and refuse them while both are `DRAFT`. They also refuse two documents
  with different statuses.
- **`storage_invariants.md`** describes schema 5, and records the decision on `mbongo-private-1` (K3). The comment of
  `crates/mbongo-storage/src/rocksdb.rs` that still waited for that decision now gives it.
- **`INDEX.md`** lists both documents as `CANDIDATE`, not in force.

The mechanism came with #375, merged at `e763c79f0de07a6f7cee1011bac92c448a11c8ca`. The first attempt of its push run
([run 52907101114](https://github.com/MbongoChain/mbongo-chain/actions/runs/52907101114)) succeeded, with the names of the
draft: 13 jobs passed, Devnet Convergence among them. The live SEV-SNP job was **skipped**. In its Forwarding job, criterion
A6 was `NOT MET — OWNER RISK ACCEPTED` in the three passes, for the CPU with 64 sources only: +1.113511 cores above V1 at
most, where the owner accepted up to +1.139788 and the target is under 1.

**`rpc_v0.4.md` has no open point left.** On 2026-12-31 the maintainer decided that the ten `data.kind` values of
`submit_transaction` are contract, in spelling and in meaning ([record](https://github.com/MbongoChain/mbongo-chain/pull/336#issuecomment-8263167918)).
The maintainer then decided the same for `not_authorized` and `producer_error` as the access control of the forward listener
gives them, to `get_chain_info` too, and on that listener only ([record](https://github.com/MbongoChain/mbongo-chain/pull/336#issuecomment-8264549968)).
[Section 4.4](rpc_v0.4.md#44-what-is-tested-and-what-was-only-read) separates what CI tests from what was only read. The
tests that it needed come with this pull request.

### The values, read again

Done on 2027-01-01, by comparing Git objects of `54e1a737` with this candidate:
- `crates/mbongo-core`, `crates/mbongo-compute/src` and `sdk/typescript/src` are the same trees.
- In the sources of `mbongo-storage`, `mbongo-network` and `mbongo-node`, outside tests, only comments and the announcement
  of K8 changed. So each value of section C that was read there is the same.
- The 15 vectors have the blobs that section 11 lists.

This is a reading, not a qualification: K6 and K7 stay open. Line numbers in section F are those of `54e1a737`.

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

**Not changed:** how `transactions_root` is computed (section 3.1 corrects how the earlier locks describe it); the
`Transaction` field order and hash; `TransactionType` and `TransactionPayload` indexes; `ComputeTask`,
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
- `transactions_root`: section 3.1.

Code: `BLOCK_SIGNING_DOMAIN` and `compute_transactions_root`, `primitives.rs`. Vectors:
`test-vectors/block/block-signature-v1.json` (`8a33a29e`), and for a body that is not empty `compute-task-rpc-v3`
(`81fdef50`).

#### 3.1 `transactions_root` (rule adopted on 2026-12-30)

The maintainer adopted the text quoted here as the normative rule for v0.5 ([section F](#f-decision-transactions_root)).
It takes effect with this lock. Until then v0.4 stays the current lock.

> `transactions_root` is the 32-byte BLAKE3 hash of the concatenation, for each transaction of the body, of the length
> of its encoding and then the encoding itself:
>
> ```text
> transactions_root = BLAKE3( len(t1) || t1 || len(t2) || t2 || ... || len(tn) || tn )
> ```
>
> - **Order.** `t1` to `tn` are the transactions in the order of `body.transactions`. They are not sorted.
> - **Entry.** `ti` is the SCALE encoding of the whole `Transaction`, signature included: the bytes whose BLAKE3 is the
>   transaction hash. The entry is the encoding, not that hash.
> - **Length.** `len(ti)` is the number of bytes of `ti`, as a `u32` in 4 bytes, little-endian. It is not a SCALE compact
>   integer. An encoding always fits: a block travels in a frame of at most 16 MiB.
> - **Hash.** One unkeyed BLAKE3 over all these bytes, 32 bytes of output. No domain tag and no transaction count is added.
> - **Empty body.** The input is empty, and the value is
>   `af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262`. It is not zero. The genesis block has this value.
>
> It is **not a Merkle root**. It gives no proof that a transaction is in a block: checking it takes every transaction of
> the body. This text replaces the line "Transactions root" of PROTOCOL_LOCK_v0.2 §2, which v0.3 and v0.4 carried forward.

**Earlier wording, for external implementations.** Lock v0.2 §2 says "Transactions root: `BLAKE3` Merkle commitment over
SCALE-encoded transactions". Do not implement that line: no tagged version of the node computes a Merkle root here. The
earlier locks are kept unchanged, as records.

**Checking an implementation.** Use `block` in
[`test-vectors/rpc/compute-task-rpc-v3.json`](../../test-vectors/rpc/compute-task-rpc-v3.json) (`81fdef50`):

1. Encode the three transactions of `object.body.transactions`, in order. They take 154, 284 and 348 bytes, and their
   BLAKE3 hashes are `expected.transaction_hashes`.
2. Apply the rule. The result is `expected.transactions_root`:
   `1dd596dd16bd7b318f59c86d5b0072f722f158263a17a6fa7318c16d734ab30d`.
3. For an empty body, compare with the value in the text above. That case alone does not show that the order or the length
   is right.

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
It is the only external schema-4 database that the project undertakes to keep and maintain for the MVP
([decision of 2026-12-31](https://github.com/MbongoChain/mbongo-chain/pull/336#issuecomment-8247497589)).
- That decision sets what is maintained. It authorizes no migration and no deletion of data: each needs its own
  authorization.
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

The contract is [`rpc_v0.4.md`](rpc_v0.4.md), also a candidate: eight methods, of which `get_chain_info` and
`get_transaction_location` are new.

### 10. Activation

A clean boundary, as before: no activation height and no migration. A v0.5 network starts from its own genesis file, in
an empty directory. `mbongo-private-1` already runs the consensus and P2P rules of this document, from commit `36888ab6`,
before any lock, on storage schema 4 (section 6).

### 11. Vectors

The v0.4 fixtures stay as records, and so does `ed25519-strict-v1`. The set to lock is 15 files: #373 added two, and changed
none of the 13 others. The hashes are the first eight characters of the Git blob at `108b2ec7`.

| Fixture in `test-vectors/` | Blob | Section | Rust | TypeScript |
|---|---|---|---|---|
| `genesis/genesis-v1.json` | `9b9adbac` | 1 | yes | yes |
| `compute-task/compute-task-v2.json` | `e8864838` | 2 | yes | yes |
| `compute-task/anchor-binding-v2.json` | `ceb4eeb8` | 2 | yes | yes |
| `transaction/anchor-receipt-v2.json` | `a1922615` | 2 | yes | yes |
| `transaction/nonce-boundary-v2.json` | `4b0eeebb` | 2 | yes | yes |
| `block/block-signature-v1.json` | `8a33a29e` | 3 | yes | yes |
| `signature/ed25519-strict-v2.json` | `be8654f4` | 4 | yes | yes |
| `signature/ed25519-strict-receipt-block-v1.json` | `29b670c8` | 4 | yes | yes |
| `state/state-root-v1.json` | `690d24cc` | 5 | yes | yes |
| `state/repeated-transactions-v1.json` | `1499dcd1` | 7 | yes | derivation only |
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

## F. Decision: `transactions_root`

**Adopted on 2026-12-30 by the maintainer:** section 3.1, as it stands at `11a39df29c636d1fc4a87557d5d01009ccb2738f`, is the
normative rule for `transactions_root` in protocol v0.5
([record](https://github.com/MbongoChain/mbongo-chain/pull/336#issuecomment-8215858380)).
- **No separate RFC.** The maintainer accepts to proceed in #336, because this corrects the documents and writes down what
  the code already does.
- **Scope.** `transactions_root` only. The decision approved neither gate G4 (K9) nor this document.

The rest of this section is the evidence the decision was taken on. Earlier locks and the code do not describe the same
thing: the code has never computed a Merkle root here.

### What the texts say

- **[Lock v0.2](PROTOCOL_LOCK_v0.2.md) §2, *Hashing Rules*:** "Transactions root: `BLAKE3` Merkle commitment over
  SCALE-encoded transactions." Its table of forbidden changes also speaks of "Merkle root verification".
- **Still in force.** Lock v0.3 says "Everything frozen at v0.2 remains frozen unless explicitly restated below", v0.4
  says the same of v0.3, and neither restates this line.
- **Lock v0.2 also points to the code.** Its §3 takes the block validity rules from
  [`PROTOCOL_DEFINITION_v0.1.md`](PROTOCOL_DEFINITION_v0.1.md), whose rule 4 is: "`block.header.transactions_root` equals
  `compute_transactions_root(&block.body.transactions)`."
- **RFC 0002** says the root "hashes whole SCALE-encoded transactions". **RFC 0005** §2.3 says it separates its inputs "by
  length-prefixing". **RFC 0006** §1 says "as computed today for an empty list", and lists "Membership proofs or light
  clients" among its non-goals. None of them gives the width or the byte order of the length.
- [`block_structure.md`](../block_structure.md) gives the exact formula, "u32 LE", but it is not in the authority map.

### What the code does, at `54e1a737`

| Element | Where it was read |
|---|---|
| Order, entry, length, hash | `compute_transactions_root`, `crates/mbongo-core/src/primitives.rs:306`: a loop over the slice, `tx.encode()`, `(len as u32).to_le_bytes()`, one `blake3::Hasher` |
| Order at production | `crates/mbongo-node/src/backend.rs:2060` and `:2071`: the root and the body are made from the same `txs` |
| Check on every block | `backend.rs:667`: recomputed from the body, else `TransactionsRootMismatch` |
| Empty body | `backend.rs:1468`, the genesis block. The loop does not run, so nothing is hashed |
| Bound on the length | `MAX_FRAME_SIZE`, `crates/mbongo-network/src/p2p_protocol.rs:175` |

The text of the function is the same, byte for byte, at `v0.2-devnet-stable`, `v0.3-devnet-stable`,
`v0.4-devnet-stable`, `448df72b` (the schema-4 branch) and `54e1a737`.

### A vector that shows it

`block` in `test-vectors/rpc/compute-task-rpc-v3.json` (`81fdef50`), which the derivation of #373 recomputes
(`108b2ec7`). Its body holds three transactions, in this order:

| Transaction | Length | `len` in the input |
|---|---|---|
| `Transfer` | 154 | `9a000000` |
| `ComputeTask` | 284 | `1c010000` |
| `AnchorReceipt` | 348 | `5c010000` |

```text
transactions_root = 1dd596dd16bd7b318f59c86d5b0072f722f158263a17a6fa7318c16d734ab30d
```

A separate throwaway script gave this value again on 2026-12-30. It also tried nine other rules, and each gave another
value: reversed order; big-endian, `u64`, compact or no length; a transaction count in front; entries without their
signature; a hash of the transaction hashes; and the Merkle tree of `crypto.rs` over those hashes. This vector therefore
separates the proposed text from those readings. The rule was read from the code, so this shows agreement with the code,
and is not a second normative source. For an empty body, see `block-signature-v1.json`.

### This is not the block hash

| | `transactions_root` | Block hash |
|---|---|---|
| Input | The transactions of the body only | `SCALE(block)`: header, body and `producer_signature` |
| Where it is | A field of the header | In no field of its own block. The next block holds it as `parent_hash` |
| In this vector | `1dd596dd…` | `ff9e2462…` (`transaction-location-v1.json`) |
| Lock v0.2 §2 | "Merkle commitment" | `BLAKE3(SCALE_encode(header))` |
| Settled by | This decision, 2026-12-30 | RFC 0006 §3: "`compute_block_hash` keeps hashing the SCALE of the whole block" |

The block hash covers the header, so it covers `transactions_root` too. Settling one did not settle the other.

### Does anything depend on a Merkle proof?

**None was found** in the repository at `54e1a737`.

| Looked at | Result |
|---|---|
| JSON-RPC (eight methods) and REST | Whole blocks, or the location of a transaction. No method returns or accepts a proof |
| P2P | `SyncResponse::Blocks` and `NewBlock` carry whole blocks. No message carries a proof |
| Node, storage | The root is recomputed from the full body. It is never used as a tree |
| TypeScript SDK | Copies the field. It has no function that computes or checks it |
| Explorer | Shows the field |
| `MerkleTree`, `verify_proof`, `compute_merkle_root` in `crates/mbongo-core/src/crypto.rs` | Public, but called only by their own tests and examples. For an empty list their root is 32 zero bytes, not the value above |
| Documents of the authority map | Only the line of lock v0.2, carried forward. No accepted RFC asks for a proof |
| Other documents | `sync_validation.md` lists a "Transactions merkle root" check, and `guardian_status.md` describes nodes that verify Merkle proofs. `docs/archive/` holds older Merkle designs. None is in the authority map, and no such code exists |

This search says nothing about programs outside the repository. One that read lock v0.2 literally and computed a Merkle
root would already disagree with every tagged version of the node.

### The choices that were put to the maintainer

- **Adopt the text (chosen).** No node, vector, SDK or chain changes, and the inputs of BLAKE3 stay as they are. A later
  version that needs membership proofs would need its own RFC ([`RFC_PROCESS.md`](../RFC_PROCESS.md)).
- **Make the code follow the line of lock v0.2 instead.** That changes headers, so producer signatures, block hashes and
  vectors, and makes existing chains invalid. It needs an RFC, which would also have to define the tree, since lock v0.2
  does not.

No incompatibility was found that had to be handled first.
