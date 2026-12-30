# RPC public-wire vectors

Neutral fixtures for the JSON that crosses the node's JSON-RPC boundary.
Owned by no implementation: Rust reads them at the boundary in
`crates/mbongo-network/tests/jsonrpc_tests.rs`, and the TypeScript SDK will
read the same file under Workstream D of the Compute vertical epic (#126).

The protocol fixtures under `../receipt/`, `../transaction/` and
`../compute-task/` pin **bytes**: SCALE encodings, hashes, signatures. This
directory pins the **JSON objects** built from those bytes, which is what an
RPC client actually sends and receives. Nothing here restates a byte the
protocol fixtures already own; every object resolves to a named vector there.

## `compute-task-rpc-v1.json`

Authority: [`docs/specs/rpc_v0.3.md`](../../docs/specs/rpc_v0.3.md) §1, §4.1,
§4.4. It pins:

- **`transactions`** — the `minimal` (empty `execution_spec`), `canonical`
  and `maximal` (1024-byte `execution_spec`) `ComputeTask` transaction
  objects, each with its `task_id`, full SCALE encoding and transaction hash,
  so a consumer can prove the object it reads or writes is the transaction
  the protocol fixture pins.
- **`block`** — one `get_block_by_height` result carrying all three payload
  variants in body order: a `Transfer` (`"None"`), the minimal `ComputeTask`,
  and a bound `AnchorReceipt`. Its `transactions_root` is the real commitment
  over those transactions.
- **`unknown_variant`** — payload objects the server rejects with `-32602`
  before any consensus code runs.
- **`old_client`** — the observed behaviour of the published rpc_v0.2 SDK
  (`@mbongo/sdk` 0.1.0) against such a block, recorded as evidence for D.

## The one rule this fixture adds nothing to

`rpc_v0.2` §1 already states how bytes appear in JSON: `Address` and `Hash`
are `0x` hex, a 64-byte signature is `0x` hex, and an unannotated `[u8; N]`
or `Vec<u8>` is an array of numbers. A `ComputeTask` follows that rule
exactly — `submitter` and `executor` are hex, `salt`, `input_commitment` and
`execution_spec` are arrays of numbers — and the payload is externally tagged
as `{"ComputeTask": {…}}`, like `{"AnchorReceipt": {…}}`. No new encoding
convention exists.

`execution_spec` crosses the wire as the exact bytes the submitter signed:
not decoded, not normalised, not interpreted. If a submitter publishes
private bytes there, the chain holds them and RPC returns them; RPC redacts
nothing, because nothing on chain is private.

`task_id` is **not** a transaction wire field. A client derives it per
RFC 0005 §2.2 from the canonical task bytes; on the wire it appears only as
the `task_id` array inside a receipt.

## How the expected values were derived

**Nothing here was produced by the node or the SDK.** The objects were
assembled by hand from the serde annotations; the transfer and the minimal
task were signed with an independent Ed25519 over hand-laid SCALE; the
canonical and maximal tasks were re-derived and compared byte-for-byte with
`../compute-task/compute-task-v1.json`; the anchor is the
`bound-named-executor` vector of `../compute-task/anchor-binding-v1.json`
rendered to JSON; `transactions_root` is an independent BLAKE3 over
length-prefixed SCALE transactions. The Rust boundary tests are consumers
that must agree.

## Key material

The TEST ONLY submitter key from `../receipt/receipt-v1.json` (seed `0x2a`
repeated), resolved from there and never restated. **Never a production key.**

## Version 2: the signing domain (RFC 0006 section 2, S1-5)

The `-v2.json` files supersede the `-v1.json` files of this directory, which
stay as the v0.4 record. In version 2 every transaction signature is over

```text
"mbongo-tx:v2"[12] || chain_id[32] || transaction_fields
```

`transaction_fields` is what version 1 called the signing payload: the SCALE
fields before the signature, which is also what the transaction encoding holds.
The encoding and the hash formula do not change; a hash changes only because
the signature in it does.

Each v2 file states the network it signs for in `chain`. That network is the dev
chain, `chain_id = 2fd700ac…d1a4`, from `crates/mbongo-core/genesis/dev.json`.
The file also gives an `other_chain_id`, for which no signature in it verifies.
Expected entries carry both `transaction_fields` and `signing_payload`, with their
lengths. Task encodings, receipts and receipt signatures are those of version 1.

**Derivation.** No production code was used:

- Each v2 file was derived from its v1 file by finding, for every signed
  transaction, the test seed that reproduces the v1 signature over the bare fields.
- The transaction was then signed again over the v2 bytes, with an Ed25519 that is
  independent of `ed25519-dalek` and `@noble` (OpenSSL through `node:crypto`).
- Its encoding and its BLAKE3 hash were recomputed with a BLAKE3 written from its
  specification. Its tree mode was cross-checked on 10,050 inputs of up to 66,561
  bytes.
- Every new signature was checked to verify for `chain_id`, and not over the bare
  fields or for `other_chain_id`.

Invalid signatures keep their defect under the new domain:

- one over the receipt hash is unchanged;
- one over a prehashed payload is over BLAKE3 of the v2 bytes;
- one from another transaction is that transaction's v2 signature.

`nonce-boundary-v2.json` adds two cases: a v0.4 signature over the bare fields, and
a signature for `other_chain_id`.

**Consumers.**

- Rust and the SDK read the v2 files.
- `crates/mbongo-core/tests/transaction_vectors.rs` and
  `sdk/typescript/test/signing-domain.test.mjs` also read
  `anchor-receipt-v1.json`, to prove that every v0.4 signature in it is refused.

## Version 3: the block fields (RFC 0006 sections 3 and 7, S1-7)

`compute-task-rpc-v3.json` supersedes `compute-task-rpc-v2.json`, which stays
as the record of the block shape before S1-7. Every transaction and payload
object is the one of version 2. Only the block result changes. It gains the
two fields RFC 0006 §3 appends, in the `0x` hex of `rpc_v0.3` §1:

- `header.producer`, the last header field: the dev authority;
- `producer_signature`, the last block field: the dev authority's Ed25519
  signature over `BLAKE3("mbongo-block:v1" || chain_id || SCALE(header))` for
  the dev chain.

`block.expected` adds the header encoding, the signing hash, the producer and
the signature. RPC represents a block and validates nothing, so `parent_hash`
and `state_root` stay zero. The node checks the signature; see
`../block/README.md`.

**Derivation.** The script `derive-compute-task-rpc-v3.mjs` uses no production
code. It reads version 2 and signs the header with the S1-2 Ed25519, which
gives the same bytes as OpenSSL. It uses the S1-5 BLAKE3 and lays the header
SCALE out by hand.

The observation of `@mbongo/sdk` 0.1.0 recorded under `old_client` in versions
1 and 2 is not carried over, because it is not measured again here.

**Consumers.** `crates/mbongo-network/tests/jsonrpc_tests.rs` and the SDK
tests (`compute-task.test.mjs`, `bound-receipt.test.mjs`,
`block-signature.test.mjs`) read version 3.

## `chain-info-rpc-v1.json`: the network a node runs (RFC 0006 section 7, S1-11)

Authority: RFC 0006 §7 (`get_chain_info`, and the rule that a client takes
`chain_id` from its own configuration), §1 (exactly one authority in
`mbongo-genesis:v1`) and `rpc_v0.3` §1 (`0x` and lowercase hex). The final
`rpc_v0.4.md` document is a G4 deliverable. Until then, this file and the PR
that added it pin the result. `rpc_v0.3.md` stays the historical v0.4
contract.

It pins:

- **`chains`**: the exact result for the dev genesis and for a second genesis.
  It has three keys: `chain_id` is the full 32 bytes, never the 16-character
  P2P prefix; `genesis_hash` is the hash of block 0; `authorities` holds
  exactly one entry.
- **`prefix_twin`**: a `chain_id` equal to the dev one in its first 8 bytes,
  and different after them. It shows that a comparison must cover all 32
  bytes.
- **`invalid_results`**: results a client must refuse: missing or extra keys,
  hex that is not `0x` plus 64 lowercase characters, a truncated identity, a
  byte array, and `authorities` that is not a list of exactly one.
- **`unsupported`**: what a node answers when it does not serve the method,
  as a v0.4 node does. A client must fail here, and never fall back to a
  network of its own choosing.

**What the comparison proves.** It detects an endpoint on another network,
such as a misconfigured URL or a dev node. It does not authenticate the
endpoint: a hostile endpoint can repeat the right values. The transaction
signing domain (RFC 0006 §2) is what keeps a signature on its network. It
uses the caller's own `chain_id`, which is never read from this answer.

**Derivation.** No value was computed for this file. `chain_id`,
`genesis_block_hash` and `authority` are copied from
`../block/block-signature-v1.json` (`chains.dev`, `chains.other`), which
derived them independently of the node. This file adds only the JSON form,
and the invalid cases that are each one defect away from the dev result.

**Consumers.**

- `crates/mbongo-network/tests/jsonrpc_tests.rs`: the router's result and
  the method's place among the others.
- `crates/mbongo-node/src/backend_chain_info_tests.rs`: a real backend on
  each genesis, and every refusal path.
- `sdk/typescript/test/chain-info.test.mjs`: decoding, `verifyChain`, and
  every refusal.

Each consumer also checks that the values agree with
`../block/block-signature-v1.json`.

## `transaction-location-v1.json`: where a transaction is (RFC 0007 section 5, EXP-4B2)

Authority: RFC 0007 §4.1, §4.2 and §5, and the draft
[`rpc_v0.4.md`](../../docs/specs/rpc_v0.4.md) §1.

It pins, for the block of `compute-task-rpc-v3.json`:

- **`included`**: the exact request and response for each of its three
  transactions (`Transfer`, `ComputeTask`, `AnchorReceipt`);
- **`unknown`**: the exact request and response for a hash it does not hold;
- **`malformed_params`**: 22 requests refused with `-32602`, before the store
  is read. The first has no `params` at all;
- **`errors`**: the closed set of `data.reason` values;
- **`unsupported`**: what a node without the method answers.

Error messages are not contract, so none is pinned.

**Derivation.** No value comes from the node.
`sdk/typescript/test/transaction-location-vector.test.mjs` derives each one from
the source block: transactions encoded by the SDK, the header and the block laid
out by hand, and BLAKE3 from `@noble/hashes`. It runs with the SDK tests, so a
drift fails there.

**Consumers.**

- `crates/mbongo-network/tests/jsonrpc_tests.rs`: the router, on each request
  and each reason.
- `crates/mbongo-node/src/backend_tx_lookup_tests.rs`: a real backend holding
  that block, over HTTP, and the malformed requests against a store that
  records every call.
- `sdk/typescript/test/transaction-location-vector.test.mjs`: the derivation.
- `sdk/typescript/test/transaction-location.test.mjs`: the SDK's
  `getTransactionLocation`, on each request, answer and reason.
- `mbongo-explorer/test/lookup.test.mjs`: the Explorer's lookup, on the same
  hashes and reasons.
