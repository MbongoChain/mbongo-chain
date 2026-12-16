# API and SDK

A node serves two interfaces, both on loopback by default: JSON-RPC at `http://127.0.0.1:9944/rpc`, and REST at
`http://127.0.0.1:8080`.

> **Keep them private.** Neither has authentication, and both accept requests from any web origin. Call them from your
> server, never from a browser, and never publish the ports.

## TypeScript SDK

The version that works with this node is **0.3.0, in [`sdk/typescript`](../../sdk/typescript/README.md)**. Build it with
`npm ci && npm run build`. It is not on npm: the published 0.2.0 is for an older protocol.

| You want | Use |
|---|---|
| Make sure of the network first | `client.verifyChain(expectedChainId)` |
| Height, a block | `getBlockHeight()`, `getBlockByHeight(height)` |
| A transaction's hash | `transactionHash(tx)` |
| The tasks or receipts of a block | `computeTasksInBlock(block)`, `receiptsInBlock(block)` |
| Check a receipt | `verifyReceiptSignature(receipt)`, `assertReceiptBoundToTask(receipt, task)` |
| Sign and submit a task or a receipt | `signComputeTaskTransaction`, `submitComputeTask`, `signBoundReceipt`, `submitAnchorReceipt` |

Heights, amounts and nonces are `bigint`. Working code: [`examples/01-read-network.mjs`](examples/01-read-network.mjs).

**Always give the chain id from your own configuration.** A node must not choose the network you sign for.

## JSON-RPC

Seven methods: `ping`, `get_block_height`, `get_latest_block_hash`, `get_block_by_height`, `get_chain_info`,
`submit_transaction` and `produce_block`. The last is for a producer's operator, not for clients.

```bash
curl -s -H 'content-type: application/json' http://127.0.0.1:9944/rpc \
  -d '{"jsonrpc":"2.0","id":1,"method":"get_block_by_height","params":{"height":1}}'
```

Contract: [`rpc_v0.3.md`](../specs/rpc_v0.3.md), plus `get_chain_info` and the producer fields of
[RFC 0006 §7](../rfcs/0006-chain-identity-authenticated-blocks.md). A hash returned by `submit_transaction` means
accepted, not included.

## REST

| Path | Gives |
|---|---|
| `/status` | Role, readiness, height, tip hash, number of peers |
| `/accounts/{address}` | Balance, as a decimal string of test units, and next nonce |
| `/transactions/{hash}/status` | `included`, `pending`, `forwarded`, `unknown` and others |
| `/blocks?limit=n`, `/blocks/{hash}` | Block summaries |
| `/transactions/{hash}` | The transaction. It does not say in which block it is |
| `/health`, `/ready` | For a supervisor |

Working code: [`examples/02-read-account.mjs`](examples/02-read-account.mjs).

A node speaks for itself only. A follower can be behind, and `unknown` does not prove that a transaction does not exist.

## Not available

- **Transfers from the SDK.** No public function signs one. The wallet is deferred.
- **Finding a block by task id or transaction hash.** Record the height when you submit.
- **Subscriptions.** Poll, at most once per block.
