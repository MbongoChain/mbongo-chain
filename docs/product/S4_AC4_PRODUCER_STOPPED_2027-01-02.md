# S4, AC4: a follower whose producer is stopped, on two real machines

| | |
|---|---|
| **Status** | **INFORMATIVE.** A record of one run. AC4 is accepted for this scenario ([decision](https://github.com/MbongoChain/mbongo-chain/issues/208#issuecomment-8299051243)); S4 is not |
| **Date** | 2027-01-02, 04:18 to 04:33 UTC |
| **Commit** | `53e5c499f848fadd42935b08379eb153a8f2e279`, tag `v0.5-devnet-stable` |
| **Binary** | `mbongo-node.exe`, SHA-256 `8674882393138927843a02971ea57bb35f71a94baa08ec89b5a07fa314702ab6`, the same on both machines. A test build, unsigned and unpublished: not evidence for AC10 |
| **Network** | The built-in dev network, on new data directories. Public test key, test balances |
| **Scripts** | [`scripts/s4/`](../../scripts/s4/), run as they are committed with this page |

## Setting

Two Windows machines on one local network: **A** ran a follower, **B** the producer, with a block time of 5 s. Transactions
went from A to B over mutual TLS, with certificates made for this run. Only the public certificates were exchanged, and each
fingerprint was compared over a second channel. On B, one temporary firewall rule let A's address, and no other, reach two
ports of that one program.

## What was observed

| Step | UTC | Observation |
|---|---|---|
| Control | 04:19:40 | A transfer given to the follower was admitted, included in **block 11**, and took effect |
| Stop | 04:20:03 | The producer was stopped. From A, both of its ports were closed, the follower had no peer, and its height stayed at 15 |
| Submission | 04:20:22 | A second transfer was refused in 2.0 s: HTTP 500, `error.data.kind` = **`not_delivered`**, no transaction hash |
| Restart | 04:23:07 | The producer came back on the same data. The follower caught up with blocks 16 to 19, then saw each next height up to 28 |
| Before the resend | 04:24:03 | The refused transfer was in **none of the 13 blocks, 16 to 28**, which hold no transaction at all. The accounts had not moved. This result was written to a file first |
| Resend | 04:24:18 | The same bytes, by their SHA-256, were admitted |
| Inclusion | 04:24:25 | **Once, in block 32.** It took effect once |

The error, in full:

```json
{"jsonrpc":"2.0","error":{"code":-32603,"message":"internal backend error: the transaction did not reach the producer: no connection","data":{"kind":"not_delivered"}},"id":1}
```

**Both machines agree.** The follower read 38 blocks, 0 to 37, and all 38 are equal to the producer's. The producer's own
snapshot has **73 blocks, 0 to 72: the transfer is in one of them, block 32.** Only blocks 11 and 32 hold a transaction. A
search for the transfer's signature in the producer's raw blocks, which does not use the scripts' own hashing, gives the same.

## "Not retained"

A follower looks for a hash in its own mempool before anything else, and answers `pending` if it is there. It was asked
**426 times,** from just before the submission until the blocks had been read. It never answered `pending`: the answers were
`unknown` before the submission, and `forward_failed` with the reason `not_delivered` after it. At each reading its mempool
held 0 transactions, and its eviction counters did not move.

- This is direct evidence about **the mempool, as the node reports it, at each reading.** It is not a reading of the
  process's memory.
- The transfer's signature was found in no file of the follower's data directory that could be read, while the control's
  was. One file could not be read, and compressed or split bytes would escape such a search. It is an indication only.
- The follower does keep the hash of a refused transfer and the class of the refusal, in memory. That is by design, and it
  is not the transfer.

## Cleanup

Confirmed on both machines: no process of the test, no open port on A, and no test rule.

**On B, removing the firewall rule took three attempts.** Windows asked for approval each time. The first two requests ended
as cancelled, each after about two minutes, and the third was accepted. So the rule stayed until 04:33:07, more than five
minutes after the producer had stopped for good, at 04:27:45. Someone must be at B when the run ends.

## What this does not show

- **A network cut while the producer keeps running was not tested.** There, an open connection can be lost in the middle of
  a request, and `outcome_unknown` becomes possible.
- **AC9** (restarts of the node, the provider and the follower) and **AC10** (published artifacts, following the guide alone).
- One run, one follower, one local network, and Windows on both sides.

## Evidence

The raw evidence stays on the two machines, and is not published. These SHA-256 identify it:

| File | SHA-256 |
|---|---|
| The run's list of sums, on A | `cd53f02e039826c05477da0abe1fc1ef0b0552a59f6c0a8ecc20cd986c00c902` |
| `before-resend.json`, on A | `a602a664296c4b4744d780e851f1d44f94a49bb37ab14a1f6767006646fd2e21` |
| `report.json`, on A | `cde80854ed9859e60d22e03413079717997c5a9d9c64ec9d095cec572bcd285d` |
| B's results: its blocks, events and logs | `1a45e7d3b5fb5243d1d50e39d07abc8d7aa8cdc22ae8c53f697e515fe2960cef` |
| The refused request, sent twice | `ac68f6353c10db0e97939135af5c05d57d55c4147f505aa2d11cdaaad300ace0` |
| `ac4-producer-stopped.mjs`, as run | `381301c48437feb96e389aa66085ca26c835c0e4e3a48924306a3a70a3b0f185` |

Hash of the refused transfer: `0xc97cce6b4ba86b99d1c5cb3e00facfe4cc8f2256d16647a054af0c8c43b30176`.
