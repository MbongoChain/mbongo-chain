# Mbongo Chain RPC Specification v0.4

> **DRAFT. NOT IN FORCE.** [`rpc_v0.3.md`](rpc_v0.3.md) stays the current contract document. This draft describes what
> `dev` already serves (`2e72e8fb`). It becomes final with [`PROTOCOL_LOCK_v0.5.md`](PROTOCOL_LOCK_v0.5.md), also a draft.

| | |
|---|---|
| **Status** | DRAFT (2026-12-16) |
| **Authority** | [RFC 0006 §7](../rfcs/0006-chain-identity-authenticated-blocks.md) |
| **Open point** | Whether this version also carries `get_transaction_location` (RFC 0007, Q1). It is not implemented, and not described here |

Everything in `rpc_v0.3` holds unless this page restates it: one `/rpc` endpoint, JSON-RPC 2.0, the byte encodings, the
error codes, and `-32601` for any other method. Error messages are not contract.

## 1. Methods

Seven: the six of `rpc_v0.3`, and `get_chain_info`.

### `get_chain_info` (new)

| | |
|---|---|
| Params | None. Any `params` is ignored |
| Result | An object with exactly three keys: `chain_id`, `genesis_hash` and `authorities` |
| Values | Each is `0x` and 64 lowercase hex characters. `authorities` holds exactly one |
| Errors | `-32603` if the node cannot answer |

**A client takes `chain_id` from its own configuration,** and uses this method only to compare. An endpoint must not
choose the network a user signs for. Vector: `test-vectors/rpc/chain-info-rpc-v1.json`.

### `submit_transaction` (meaning changed on a follower)

Parameters, result shape and codes do not change. On a node that is not the producer:
- **a hash** means that the producer admitted the transaction, or that it is already in a block;
- **`-32603`** means that the node could establish neither. It keeps nothing. With the kinds `outcome_unknown` and
  `bad_response`, the producer may still have admitted the transaction.

The error object carries `data.kind`, one of: `no_route`, `invalid`, `not_delivered`, `outcome_unknown`, `rejected`,
`already_included`, `producer_error`, `misrouted`, `bad_response` or `not_authorized`. **Open:** whether this list is
contract, or only an aid to operators.

Admission is not inclusion. A transaction is included once a committed block holds it.

## 2. Shapes

### Block

`header` gains `producer`, an address. The block gains `producer_signature`, `0x` and 128 hex characters. Other fields are
those of `rpc_v0.3`. Vector: `test-vectors/rpc/compute-task-rpc-v3.json`.

### Signing

| Signature | Signed bytes |
|---|---|
| `transaction.signature` | `"mbongo-tx:v2"`, then the 32 bytes of `chain_id`, then the SCALE fields of `rpc_v0.3` §4.3 |
| `receipt.signature` | Unchanged: the raw 32 bytes of `receipt_hash` |
| `producer_signature` | `BLAKE3("mbongo-block:v1" \|\| chain_id \|\| SCALE(header))` |

Verification is strict (RFC 0006 §3).

## 3. What an rpc_v0.3 client sees

- Reads of height, tip hash and `ping` still work.
- A typed client that refuses unknown fields fails on a block.
- A transaction signed the v0.4 way is refused, because its signature covers other bytes.

`@mbongo/sdk` 0.2.0 is for v0.4 only. The repository's SDK, 0.3.0, follows this draft and is not published.

## 4. Exposure

The ordinary RPC has no authentication, and its CORS policy accepts any origin. It serves `produce_block` on a producer.
Keep it on loopback ([operator guide, section 3.4](../runbooks/OPERATOR_GUIDE.md)). RFC 0007 Q6 requires node-side limits
before any wider exposure.
