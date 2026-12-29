# Mbongo Chain RPC Specification v0.4

> **DRAFT. NOT IN FORCE.** [`rpc_v0.3.md`](rpc_v0.3.md) stays the current contract document. This draft becomes final
> with the v0.5 protocol lock, and not before.

| | |
|---|---|
| **Status** | DRAFT (2026-12-29) |
| **Authority** | [RFC 0007](../rfcs/0007-transaction-location-index.md) §4 and §5, as amended by 0007-A1, for what is below |
| **Version** | The maintainer selected `rpc_v0.4` for `get_transaction_location` on 2026-12-29 (RFC 0007 §5.1 and Q1, first row: this contract was not final) |

**What this draft does not describe yet.** `rpc_v0.4` also carries the changes of
[RFC 0006 §7](../rfcs/0006-chain-identity-authenticated-blocks.md): `get_chain_info`, the producer fields of a block, the
chain-bound signatures, and what `submit_transaction` means on a follower. `dev` serves them. Until they are written
here, RFC 0006 and the vectors in [`test-vectors/rpc/`](../../test-vectors/rpc/README.md) are their reference.

Everything in `rpc_v0.3` holds unless this page restates it: one `/rpc` endpoint, JSON-RPC 2.0, the byte encodings, the
error codes, and `-32601` for any other method. Error messages are not contract.

## 1. `get_transaction_location` (new)

Where a transaction sits in this node's chain, from its canonical hash: `BLAKE3(SCALE(transaction))`, signature included,
which is what `submit_transaction` returns. Read-only.

### 1.1 Request

```json
{ "jsonrpc": "2.0", "id": 1, "method": "get_transaction_location", "params": { "hash": "0x…" } }
```

- `params` is an object with exactly one member, `hash`.
- `hash` is a string: `0x`, then exactly 64 characters of `0-9a-f`.

Anything else is `-32602`: no `params` or `null`, an array, a bare string, another member, uppercase digits, no `0x`,
another length. This is stricter than the other methods, on purpose. The request is checked before the store is read.

A member written twice in the JSON text is read as one, the last. `transaction_hash` in the answer says which hash was
looked up.

### 1.2 Results

```json
{ "status": "INCLUDED", "transaction_hash": "0x…", "chain_id": "0x…",
  "block_height": 10, "block_hash": "0x…", "position": 2 }

{ "status": "UNKNOWN", "transaction_hash": "0x…", "chain_id": "0x…" }
```

| Member | Meaning |
|---|---|
| `status` | `INCLUDED` or `UNKNOWN`. No other value in this version |
| `transaction_hash` | The hash asked for |
| `chain_id` | The chain the node is bound to. A client compares it with its own configuration, and never adopts it |
| `block_height` | The height of the block, a JSON number up to `u64::MAX` |
| `block_hash` | The hash of that block. The node has checked that its stored bytes hash to it |
| `position` | The place of the transaction in the block body, from 0, a JSON number up to `u32::MAX` |

**`INCLUDED`** means that, when the location was read, this node held it and checked it against the block it names. The
node checks, in this order (RFC 0007 §4.2): the location is not above the tip; the height index names a block; the stored
bytes of that block hash to that name; its header says that height; its body reaches that position; and the transaction
there has the hash asked for.

It is **not** finality, success, or agreement between nodes. A follower can lose its last blocks in a machine crash, and
answer `UNKNOWN` until it receives them again.

**`UNKNOWN`** means only that this node's store held no location for the hash. The transaction may be pending, may have
been refused, may be in a block this node has not received, or may never have existed.

**A transaction included twice** has one answer. A `Transfer` or a `Stake` can appear again in a later block, where it has
no effect. The answer is the place where it took effect, which is the first.

**A client re-verifies a location before acting on it:** it reads the block at `block_height`, establishes its hash, and
checks the transaction at `position`.

### 1.3 Errors

| Condition | Code | `data.reason` |
|---|---|---|
| Malformed request (section 1.1) | `-32602` | absent |
| The node is bound to no chain | `-32603` | `NOT_READY` |
| A read of the store failed | `-32603` | `STORAGE_UNAVAILABLE` |
| A stored value has the wrong length, or does not decode | `-32603` | `INDEX_CORRUPT` |
| The stored values decode, and disagree: a check of section 1.2 failed, or the height index or the block is missing | `-32603` | `INDEX_INCONSISTENT` |

`data` is `{"reason": "…"}`. For this method the four reasons are contract, and a closed set. None of them is ever
answered as `UNKNOWN`.

After `INDEX_CORRUPT` or `INDEX_INCONSISTENT`, the node keeps serving its other methods. The operator restores the
directory from a good copy, or synchronizes a new one.

A node that does not serve the method answers `-32601`, as for any unknown method. There is no other way to discover it.
The listener a producer opens to its followers does not serve it.

### 1.4 Bounds

- **Response:** the result is at most 329 bytes, with the largest height and position. The JSON-RPC envelope adds its
  own members and the caller's `id`.
- **Work:** four point reads (the location, the tip, the height index and the block); one BLAKE3 pass over the stored
  block; decoding up to the position; one transaction hash. It never takes the writer, so it does not delay a commit.
- **Size of that block, for each way a node commits one** (review finding R-2 of RFC 0007, evaluated on 2026-12-29):

  | Path | Bound |
  |---|---|
  | Local production | At most 1,000 transactions, a producer policy |
  | A block pushed by a peer, or received by synchronization | One P2P frame, at most 16 MiB |
  | The genesis block | No transaction, so no location names it |

  A running node has no other path. Tests and the replay harness apply blocks directly, and serve no RPC. No validity
  rule bounds a block, so a new path would need this table to be evaluated again.
- **Requests are not limited by the node.** See section 2.

Vector: `test-vectors/rpc/transaction-location-v1.json`.

## 2. Exposure

The JSON-RPC has no authentication, accepts any web origin, and limits neither the rate nor the concurrency of requests.
Keep it on loopback ([operator guide](../runbooks/OPERATOR_GUIDE.md)). RFC 0007 Q6 requires node-side limits before any
wider exposure. They do not exist yet, and this method does not change that.
