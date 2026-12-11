# Node Health and Transaction Status Endpoints

| | |
|---|---|
| **Status** | Contract of S3 PR 4, as implemented. Additive REST endpoints. No protocol, JSON-RPC, storage or P2P change |
| **Where** | The REST port, `127.0.0.1:8080` by default. `GET` only |
| **Design** | [`S3_TRANSACTION_SERVICE_DESIGN.md`](S3_TRANSACTION_SERVICE_DESIGN.md) §6. Section 4 below lists the differences |
| **Tracked in** | #207, under #209 |

**Every answer is about one node, now.** No endpoint asks another node, and none says anything about
the network as a whole.

## 1. Health

| Endpoint | Question | Answer |
|---|---|---|
| `GET /health` | Is the process alive? | `200 {"status": "ok"}`. It checks nothing else, so a node whose storage fails is still alive |
| `GET /ready` | Can it do its work now? | `200` or `503`, with `{"ready": …, "not_ready": […]}` |
| `GET /status` | What is it doing? | `200` with the fields below, ready or not. `500 {"error": "storage error"}` if it cannot read its own tip |

Restart a process on `/health`, never on `/ready`: a producer that waits to catch up, or a follower
whose producer is down, gains nothing from a restart.

**Ready means:**

| Role | Ready when | Otherwise |
|---|---|---|
| Producer | It may produce (RFC 0006 §3) | `catching_up` or `production_stopped`. The details of a stop are in the log only |
| Follower | At least one peer is connected | `no_peers` |
| Both | It can read its tip | `storage` |

**Not known, and so not claimed: whether a follower is at the tip.** A peer's height is its word, and
any peer can report any height. `/status` gives the highest one as `unverified_peer_height`, and it
changes nothing in `ready`. To judge a follower, compare its `height` and `head_hash` with those of a
node you trust.

**`/status` fields:**

| Field | Meaning |
|---|---|
| `role` | `producer` or `follower` |
| `ready`, `not_ready` | As `/ready` |
| `accepts_transactions` | A producer, or a follower with a route. It does not say that the route works: see `forwards` |
| `height`, `head_hash` | The last block this node committed |
| `peers`, `unverified_peer_height` | Connected peers, and the highest height one of them reported. `null` if none has answered |
| `mempool.pending`, `mempool.max_pending` | On a follower, `pending` is always 0 |
| `evictions` | Count by reason, since the start |
| `forwards` | Count by outcome, since the start: `accepted`, or a failure class of JSON-RPC |
| `last_forwarded_at` | Unix time of the last one the producer accepted, or `null` |

It gives no address of a peer or of the producer, no path, no key, no error text and no transaction.
The REST API has no authentication, and it answers any web page (CORS `*`), as before. So what is not
for everyone is not in it.

## 2. Status of a transaction

`GET /transactions/{hash}/status`, where `hash` is the transaction hash that a submission returns.

| `status` | What this node knows | What it does not say |
|---|---|---|
| `included` | The transaction is in a block this node committed | Anything about finality, see below |
| `pending` | It is in this node's mempool. Producer only | That it will be included |
| `forwarded` | The producer accepted it at `forwarded_at` | That it still holds it. It may have dropped it or restarted since |
| `forward_failed` | No attempt through this node was accepted. `reason` is the class of the last one | With `outcome_unknown` or `bad_response`: **whether it was admitted.** It may still be included |
| `evicted` | It left this node's mempool and was not in a block. `reason` says why | That it can never be included. It can be submitted again, here or elsewhere |
| `unknown` | Nothing | That it does not exist. See below |

`reason` for `evicted`: `stale_nonce`, `superseded`, `expired`, `dependent`, `failed`.

**Admission is not inclusion.** A hash returned by `submit_transaction` means admitted by the producer,
or already in a block. Only `included` means in a block.

**No finality is claimed.** A node never removes a block it committed, and v0.4 has one authority and
no fork choice, so `included` does not go back on that node. The protocol defines no finality rule, and
this endpoint does not add one.

**`unknown` is `200`, not `404`.** A node that predates this endpoint answers `404`, so a client can tell
"this node knows nothing of it" from "this node cannot be asked". It means one of: never seen here;
seen, and forgotten; or on a node that has not caught up. A hash that is not one is `400`.

**Memory, not history.** `pending` and `included` are read from the mempool and from storage. The other
three come from a table in memory: 4096 transactions, the oldest out first, each kept for the mempool's
time limit plus 10 minutes, and all lost on restart. There is no new index, and nothing is written to
disk. Anyone who can submit enough valid signatures can push older entries out of the table, which
only turns them into `unknown`.

**After `outcome_unknown`:** ask the follower again after a few blocks. `included` settles it. If the
hash stays `forward_failed` or becomes `unknown` while the follower's height advances, submit the **same**
transaction again: it has one nonce, so it cannot be included twice.

## 3. Compatibility

The five existing endpoints are unchanged, `GET /transactions/{hash}` included: it still knows
committed transactions only, and gives `404` for a pending one. JSON-RPC is unchanged. A client that
meets a field or a `status` it does not know should treat it as unknown to itself.

`block_hash` and `block_height` of that older endpoint stay `null`. RFC 0007 is what will fill them.
Once it is merged, a status can name the block too.

## 4. What differs from the design

| Design, section 6 | Here | Why |
|---|---|---|
| `status` added to `GET /transactions/{hash}` | Its own path | Clients read `200` there as "in a block". A pending transaction would have changed that |
| Unknown is 404 | `200`, `unknown` | As explained above |
| Storage is read before the mempool | The mempool first | A transaction that is included between the two reads would have been found in neither |
| A map of 16384 blocks in memory, for `block_hash` and `block_height` | Left out | RFC 0007 brings a complete index. Two mechanisms for one answer would be worse than one |
| `GET /status` only | `/health` and `/ready` as well | Alive and ready are different questions, and one answer misleads whatever restarts nodes |

## 5. Tests

| Cases | Where |
|---|---|
| Each status, its bounds and its expiry, readiness of each role | `crates/mbongo-node/src/node_status_tests.rs` |
| HTTP codes, liveness against readiness, read-only, the OpenAPI document | `crates/mbongo-api/tests/rest_tests.rs` |
| A producer and a follower as real processes, with a forwarded transfer and a restart | `crates/mbongo-node/tests/node_status.rs` |
