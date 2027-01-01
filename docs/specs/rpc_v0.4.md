# Mbongo Chain RPC Specification v0.4

> **CANDIDATE. NOT IN FORCE.** [`rpc_v0.3.md`](rpc_v0.3.md) stays the current contract document. This document describes
> what this commit serves. It takes effect with [`PROTOCOL_LOCK_v0.5.md`](PROTOCOL_LOCK_v0.5.md), also a candidate, and not
> before.

| | |
|---|---|
| **Status** | CANDIDATE (2027-01-01) |
| **Authority** | [RFC 0006 §7](../rfcs/0006-chain-identity-authenticated-blocks.md) for sections 3 to 5. [RFC 0007](../rfcs/0007-transaction-location-index.md) §4 and §5, as amended by 0007-A1, for section 1. The maintainer's two decisions of 2026-12-31 for sections 4.1 and 4.3 |
| **Version** | The maintainer selected `rpc_v0.4` for `get_transaction_location` on 2026-12-29 (RFC 0007 §5.1 and Q1, first row: this contract was not final) |

Everything in `rpc_v0.3` holds unless this page restates it: one `/rpc` endpoint, JSON-RPC 2.0, the byte encodings, the
error codes, and `-32601` for any other method. Error messages are informative, and not contract.

## Methods

Eight: the six of `rpc_v0.3`, and two new ones.

| Method | Against `rpc_v0.3` |
|---|---|
| `ping`, `get_block_height`, `get_latest_block_hash`, `produce_block` | Unchanged |
| `get_block_by_height` | The block shape gains two fields (section 5) |
| `submit_transaction` | Signed bytes (section 5), and the meaning on a follower (section 4) |
| `get_chain_info` | New (section 3) |
| `get_transaction_location` | New (section 1) |

**`error.data` has two shapes,** one for each method that sets it: `{"kind": "…"}` for `submit_transaction`, and
`{"reason": "…"}` for `get_transaction_location`. On the ordinary endpoint, no other method sets `data`. The listener below
is an exception for `get_chain_info` (section 4.3).

The listener a producer opens to its followers serves only `submit_transaction` and `get_chain_info`.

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
It serves `produce_block` on a producer. Keep it on loopback
([operator guide, section 3.4](../runbooks/OPERATOR_GUIDE.md)). RFC 0007 Q6 requires node-side limits before any
wider exposure. They do not exist yet, and the two new methods do not change that.

## 3. `get_chain_info` (new)

| | |
|---|---|
| Params | None. Any `params` is ignored |
| Result | An object with exactly three keys: `chain_id`, `genesis_hash` and `authorities` |
| Values | Each is `0x` and 64 lowercase hex characters. `authorities` holds exactly one |
| Errors | `-32603` if the node cannot answer, with no `data`. On a producer's forward listener, a node that is refused gets a `-32603` with `data.kind` (section 4.3) |

**A client takes `chain_id` from its own configuration,** and uses this method only to compare. An endpoint must not
choose the network a user signs for. Vector: `test-vectors/rpc/chain-info-rpc-v1.json`.

## 4. `submit_transaction` (meaning changed on a follower)

Parameters, result shape and codes do not change. On a node that is not the producer:
- **a hash** means that the producer admitted the transaction, or that it is already in a block;
- **`-32603`** means that the node gives no hash, and keeps nothing. `error.data.kind` says why.

Admission is not inclusion. A transaction is included once a committed block holds it. `get_transaction_location` says
where.

### 4.1 The ten values of `error.data.kind`

**Contract.** The maintainer adopted these ten values on 2026-12-31 ([record](https://github.com/MbongoChain/mbongo-chain/pull/336#issuecomment-8263167918)): their spelling and their meaning.
The text of `error.message` is informative. The conditions below were read in the code of `dev` at `e763c79f`. The table is
complete, and takes effect with the lock.

"The node" is the one the client called. "Admitted" is about this submission, and says nothing of an earlier one.

| `kind` | The submission is refused because | Admitted? |
|---|---|---|
| `no_route` | The node is not the producer, its own checks found no fault, and no route to the producer is configured | No. Not sent |
| `invalid` | The node is not the producer, and its own checks refuse the transaction: payload against type, field rules, receipt or task envelope, signatures. The producer answers `rejected` for the same faults | No. Not sent |
| `not_delivered` | The node is not the producer, and did not send the transaction. It has 32 forwards in flight, its own storage failed, it could not get a connection to the producer, or the network check made before sending got no answer or `producer_error` | No. Not sent |
| `outcome_unknown` | The transaction was sent, or may have been. Then the connection was lost, the deadline passed, or the answer was cut off | **Unknown** |
| `rejected` | The producer refused it: signature, nonce, balance, a receipt or task rule, 64 pending from one sender, or a full mempool. The refusal can be temporary. A follower also gives this value for a producer's error that has no `kind` | No |
| `already_included` | This exact transaction, an `AnchorReceipt` or a `ComputeTask`, is in a block. The node that establishes it found it in its own store: the producer, or a follower that has the block. A transaction with no payload gives its hash instead | **It is in a block** |
| `producer_error` | The producer failed before admitting it: its storage failed, or its forward listener had no place left for the connection | No |
| `misrouted` | The target did not show that it is the producer of this network. Asked for `get_chain_info`, it gave another `chain_id`, none, an error other than `not_authorized` or `producer_error`, or something that is not a JSON-RPC answer. Or it is not the producer, and received a forwarded transaction | No |
| `bad_response` | The transaction was sent, and the answer proves nothing: a redirect, more than 64 KiB, not a JSON-RPC answer to this request, another hash, or a `kind` that a producer does not give | **Unknown** |
| `not_authorized` | The producer's forward listener does not accept the node (section 4.3) | No |

A producer gives `rejected`, `already_included` and `producer_error`. Its forward listener adds `not_authorized`. A
follower passes these on, and `misrouted`.

**`already_included` through a follower that is behind.** A follower whose own store does not have the block yet sends the
transaction, and passes on the producer's answer. The producer's store is then the one that shows the inclusion, and the
follower can still answer `UNKNOWN` to `get_transaction_location`.

### 4.2 When the field is present

- **Present:** in every `-32603` of `submit_transaction`, alone or in a batch. `data` is then `{"kind": "…"}`, with one of
  the ten values.
- **Absent:** with a result, and with every other code. Missing or undecodable parameters are `-32602`, with no `data`.
- **On the producer's forward listener,** the node is accepted or refused before its parameters are read. A node that is
  refused gets the answer of section 4.3, even with bad parameters.
- **No answer at all** carries no field. The listener closes a connection whose request takes too long, and does not say
  that it failed. The follower then reports `outcome_unknown`.

### 4.3 The access control of the forward listener

**Contract, on this listener only.** The maintainer approved it on 2026-12-31 ([record](https://github.com/MbongoChain/mbongo-chain/pull/336#issuecomment-8264549968)).
A producer opens this listener to its followers, over mutual TLS. It decides whether it accepts the node before it reads
the method. So a follower that calls **`get_chain_info`** there can get these two refusals, as with `submit_transaction`.
Each is a `-32603` whose `data` is `{"kind": "…"}`:

| `kind` | Condition in the code | What a follower does when its network check gets it |
|---|---|---|
| `not_authorized` | The certificate passed the handshake, and one of these holds: it is not on the producer's list; the list cannot be read, or was not read in time; the certificate's dates are no longer valid. The first two are checked when the node connects. All are checked when its request is complete, and while the producer works on it | Refuses the client's submission with `not_authorized`. The transaction was not sent |
| `producer_error` | The node is on the list, and had no place when it connected: its certificate, or all followers together, already held as many connections as the listener allows | Refuses the client's submission with `not_delivered`. The transaction was not sent |

**What this does not cover:**
- **Any other error of `get_chain_info`** has no `data`, on this listener too. A follower reads it as `misrouted`.
- **The ordinary endpoint** has no access control: `get_chain_info` never sets `data` there.
- **A connection closed with no JSON-RPC answer** carries no field: a certificate that fails the handshake, too many
  connections not yet accepted, or an open connection of a node that was withdrawn.
- **The limits themselves** (today 8 connections for a certificate, 80 in all, a list trusted for 1 s) are the producer's
  policy, not contract.

For `submit_transaction`, `producer_error` keeps the wider meaning of section 4.1: it also covers a storage failure.

### 4.4 What is tested, and what was only read

"Tested" names tests that CI runs on every pull request. The run for a given commit is in the pull request that carries it.
"Read" is what no test asserts: it was established by reading the code. The ten values are those of
`SubmitFailure::as_str` (`crates/mbongo-network/src/rpc.rs`), with the same spelling.

**The conditions of each value,** in `crates/mbongo-node/src`:

| `kind` | Tested | Read only |
|---|---|---|
| `no_route` | `with_no_route_a_valid_transaction_is_refused_and_not_kept` | |
| `invalid` | `what_is_wrong_on_its_face_is_refused_without_a_request` (12 faults, with and without a route), `a_producer_answers_rejected_for_each_refusal` (the same 12) | |
| `not_delivered` | `no_listener_is_not_delivered`, `forwards_beyond_the_limit_are_refused_at_once`, `a_forward_that_gets_no_connection_in_time_is_not_delivered`, `a_storage_failure_is_not_a_refusal`, `nothing_is_sent_to_a_target_of_another_network` | |
| `outcome_unknown` | `a_lost_answer_is_an_unknown_outcome_and_is_never_retried` | |
| `rejected` | `a_producer_answers_rejected_for_each_refusal`, `the_producers_class_and_message_are_passed_on` | The class of the task and receipt rules that depend on state, except an unregistered task. They take the same path |
| `already_included` | `a_transaction_already_in_a_block_is_answered_without_a_request` (a follower's store and the producer's), `a_resend_that_waits_for_its_own_block_is_told_that_it_is_included`, `the_producers_class_and_message_are_passed_on` | |
| `producer_error` | `a_storage_failure_is_not_a_refusal`, `established_places_are_bounded_per_follower_and_in_all` | Storage failures other than on the lookup of the transaction itself |
| `misrouted` | `nothing_is_sent_to_a_target_of_another_network`, `a_forwarded_transaction_stops_at_a_node_that_is_not_the_producer` | A redirect or an answer over 64 KiB to the network check |
| `bad_response` | `an_answer_that_proves_nothing_is_a_bad_response` (11 cases), `the_producers_class_and_message_are_passed_on` | |
| `not_authorized` | `a_trusted_certificate_that_is_not_listed_is_not_authorized`, `the_list_is_read_for_each_connection`, `a_list_not_read_in_time_accepts_no_one`, `a_certificate_that_expires_on_an_open_connection_is_refused_at_the_next`, `a_request_waiting_for_admission_is_stopped_by_a_withdrawal` | |

Tests with real node processes (`tests/tx_forwarding.rs`, `tests/forward_netns.rs`) also read eight of the ten in a JSON
answer. `producer_error` and `bad_response` have no such test.

**The shape, and the forward listener.** Tests are in `crates/mbongo-network/tests/jsonrpc_tests.rs`, unless named otherwise:

| Clause | Tested | Read only |
|---|---|---|
| The spelling of the ten values in a JSON answer, alone and in a batch | `a_failed_submission_keeps_its_code_and_names_its_class`, `a_batch_gives_each_submission_its_own_failure` | No other value can be written: the type has these ten |
| `-32603` of `submit_transaction` always has a `kind` | The same two | One exception in the code: the fallback of a batch whose answer cannot be serialized has no `data`. Nothing known leads to it |
| `-32602` of `submit_transaction` has no `data` | `a_submission_refused_for_its_params_carries_no_class` (5 requests, alone and in a batch) | |
| No other method sets `data.kind` on the ordinary endpoint | `only_submissions_carry_a_class` (6 methods) | |
| The access control answers before the method and the parameters are read, for both methods | `a_forward_listener_says_why_it_refuses_a_node_to_both_methods` | |
| `get_chain_info` gets both refusals over real TLS, and a follower then sends no transaction | `a_network_check_gets_the_refusals_of_the_access_control`, in `crates/mbongo-node/src/forward_listener_tests.rs` | For `get_chain_info`, an unreadable or old list and an expired certificate: tested with `submit_transaction`, and the check does not know the method |
| Any other error of `get_chain_info` has no `data` on this listener | `a_forward_listener_gives_an_accepted_node_a_class_for_submissions_only` | |

## 5. Shapes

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

## 6. What an rpc_v0.3 client sees

- Reads of height, tip hash and `ping` still work.
- A typed client that refuses unknown fields fails on a block.
- The two new methods cannot be discovered. A node of an earlier version answers `-32601`.
- A transaction signed the v0.4 way is refused, because its signature covers other bytes.

`@mbongo/sdk` 0.2.0 is for v0.4 only. The repository's SDK, 0.3.0, follows this document and is not published.
