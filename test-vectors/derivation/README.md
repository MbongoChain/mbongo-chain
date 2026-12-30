# Independent derivation of the v0.5 vectors

`derive.mjs` derives the expected values of the shared protocol v0.5 vectors
from their inputs and from the protocol rules, and compares them with the
committed files. It uses neither the Rust crates nor the SDK. It reads the
vectors and writes nothing.

RFC 0006 (*Testing*) asks for vectors that are independently derived and shared
with the TypeScript SDK. This directory is the derivation. The Rust and SDK
tests named in each vector's README are the two consumers.

## Run it

Node 20.19 or later, from the repository root:

```sh
cd test-vectors/derivation
npm ci --ignore-scripts
node derive.mjs --self-test
git diff --exit-code HEAD -- ..
```

- **`node derive.mjs`** derives and compares. It prints each file with its Git
  blob id, so that a run can be tied to the committed objects, and the number of
  comparisons, which is pinned in `families.mjs`. The first difference is
  labelled `FIRST MISMATCH`, with the derived and the expected value.
- **`--self-test`** then alters every field of every file, one at a time, in
  memory. Each alteration must be caught, or the field must be listed in
  `NOT_COMPARED` with a reason. A crash counts as a failure, not as a catch.
- **Exit code:** 0, or 1 on any difference or failed control.
- **`git diff`** shows that the vectors were left as committed.

CI runs these commands in the `TypeScript SDK` job, on every pull request and
push to `dev`.

**If a value differs, do not edit the vector.** The expected value stays, and
the difference is reported. Changing a vector or the protocol is a separate
decision.

## What is reused, and what is not

| Part | Where it comes from |
|---|---|
| BLAKE3 | `@noble/hashes` 2.4.0, checked at each run against three of the BLAKE3 authors' vectors |
| Ed25519 keys and signatures | OpenSSL, through `node:crypto`, checked against RFC 8032 test 1 |
| SHA-512 | OpenSSL, through `node:crypto` |
| Ed25519 group arithmetic and point decoding | `@noble/curves` 2.4.0 |
| Strict verification | Written here, over that arithmetic |
| SCALE, signed messages, the genesis file, the state transition | Written here, in `rules.mjs` |

**The library's `verify` is not used.** The protocol checks the equation without
the cofactor, and refuses small-order and non-canonical `R` and keys (RFC 0006
section 3). `@noble/curves` checks the cofactored equation, in both of its
modes. The vectors hold a signature that only the cofactored equation accepts.

**The SDK uses the same two `@noble` packages.** For BLAKE3 and the group
arithmetic, this derivation is therefore independent of the Rust crates, not of
the SDK's libraries. The published vectors above are the check on that.

## Families

| File | Encoding rule, and where it is stated | Recomputed |
|---|---|---|
| `receipt/receipt-v1` | Fields 1 to 6 in SCALE; hash and signature: `RECEIPT_SPEC_v0.1` sections 3 and 4 | Payloads, hashes, signatures, full encodings, reason of refusal |
| `account/account-v1` | `SCALE(Account)`: RFC 0006 section 4 makes it a consensus input. The field order comes from the code, see below | Encodings, offsets |
| `genesis/genesis-v1` | Canonical file and `chain_id`: RFC 0006 section 1 | `chain_id`, contents, class of the first defect of the 35 refused files, dev keys |
| `compute-task/compute-task-v2` | Envelope and `task_id`: Lock v0.4 sections 1 and 3, RFC 0005. Signed bytes: RFC 0006 section 2 | Encodings, `task_id`, the wrong-tag values, signatures, transactions and hashes, rule (n) |
| `compute-task/anchor-binding-v2` | Rules (q), (r), (s): RFC 0005 | Receipts, transactions, signatures, the rule that refuses each |
| `transaction/anchor-receipt-v2` | Transaction layout: Lock v0.4 section 2, RFC 0002. Signed bytes: RFC 0006 section 2 | Transactions, signatures, hashes, the two wrongly signed cases, the JSON form |
| `transaction/nonce-boundary-v2` | The same layout. State transition: RFC 0006 section 6 | Transactions, signatures, the four wrong signatures, the outcome and accounts of 7 cases |
| `signature/ed25519-strict-v2` | Strict definition: RFC 0006 section 3 | Messages, verdicts, the first requirement not met |
| `signature/ed25519-strict-receipt-block-v1` | The same definition, for the forms the other two files hold for transactions only | Messages, verdicts, the first requirement not met, whether the equation holds, the `apply_block` outcome |
| `block/block-signature-v1` | Header, block and signing hash: RFC 0006 section 3. Rules (t), (u), (v): section 5 | Genesis blocks, encodings, signing and block hashes, verdicts, `apply_block` outcomes, honest signatures |
| `state/state-root-v1` | `state_root` and entries: RFC 0006 section 4. Execution: section 6 | Which transactions apply, every entry, its encoding, every root, the production block |
| `state/repeated-transactions-v1` | Copies of a transaction: RFC 0006 section 6. Refusal of a stored task or receipt: Lock v0.4 section 5 | The outcome of 7 blocks of copies, on the chain of `state-root-v1` |
| `rpc/compute-task-rpc-v3` | JSON form: `rpc_v0.3` sections 1 and 4. Producer fields: RFC 0006 sections 3 and 7 | The bytes behind each JSON object, signatures, hashes, `transactions_root`, header, producer signature |
| `rpc/transaction-location-v1` | RFC 0007 and `rpc_v0.4` | Block hash and length, each answer, the 22 malformed requests |
| `rpc/chain-info-rpc-v1` | RFC 0006 section 7. Byte encoding: `rpc_v0.3` section 1 | `chain_id`, genesis hash, authority, the 23 malformed results |

Families take inputs from one another, never expected values, with two
exceptions. The `other_chain_id` of a file is compared with that of
`nonce-boundary-v2`, which signs for it. The anchoring transaction inside
`compute-task-rpc-v3` is compared with the one of `anchor-binding-v2`, which has
its own derivation.

## `transactions_root`: an adopted rule, first read from the code

```text
transactions_root = BLAKE3( len(t1) || t1 || … || len(tn) || tn )
```

Each `t` is the whole SCALE encoding of a transaction, signature included, in
body order. Each `len` is its length in bytes, as a `u32` little-endian.

- **The normative decision.** The maintainer adopted this rule on 2026-12-30 for
  the future protocol lock v0.5:
  [decision K10](https://github.com/MbongoChain/mbongo-chain/pull/336#issuecomment-8215858380).
  Its text is section 3.1 of the draft lock, `docs/specs/PROTOCOL_LOCK_v0.5.md`,
  in that pull request. It takes effect with that lock. Until then Lock v0.4 is
  the current one, and no document in force states the exact layout.
- **What the vectors show.** This derivation finds the committed
  `transactions_root` of `compute-task-rpc-v3`, and, through the block hash, the
  value in `transaction-location-v1`. That shows the vectors, the implementation
  and the rule agree. It does not make the rule normative: the decision does. It
  is not a second source either, because both this derivation and the adopted
  text were written from `compute_transactions_root`, in
  `crates/mbongo-core/src/primitives.rs`.

For a block without transactions, the value is the BLAKE3 hash of the empty
string. A vector with only empty blocks therefore does not test the layout.

## Rules that only the code defines

For these, the derivation shows that the vectors and the implementation agree.
It is **not** a second normative source, because the rule itself was read from
the code or from the vectors.

- **The `Account` fields.** RFC 0006 section 4 uses `SCALE(Account)` and does
  not list its fields. Their order and widths, address, balance as `u128`, nonce
  as `u64`, come from `crates/mbongo-core/src/account.rs`. It concerns
  `account-v1` and every kind 0 entry of `state-root-v1`.
- **The nonce bound.** RFC 0006 section 6 adds one to the sender's nonce and
  does not say what happens at `u64::MAX`. The refusal with `InvalidNonce` is
  an implementation note (`docs/architecture/S1_IMPLEMENTATION_PLAN.md`, S1-1).
- **Names and order of refusals.** The RFC says which genesis files and
  signatures are refused. The class names, and which defect is reported first,
  come from the vectors' READMEs and the code.
- **Bytes left over.** No protocol document says that decoding a transaction or
  an account must consume every byte. The `trailing-byte` cases state it.

## What is not covered

- Fields that no comparison depends on. `NOT_COMPARED` lists them: text, names
  of cases, and the inputs of cases that must be refused, for which another
  refused input would do as well.
- `TooLarge` for a genesis file, which has no vector.
- Vectors replaced by a later version, such as `ed25519-strict-v1`, and those
  outside the consensus and RPC contracts of v0.5 (`attestation`, `inference`,
  `job`, `mvp`).
- Whether the Rust crates and the SDK agree with the vectors: their own tests
  check that.

A passing run holds for the commit it ran on, and for no other. The commit that
freezes v0.5 needs its own run.
