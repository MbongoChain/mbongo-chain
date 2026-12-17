# Verify a receipt

You can check a receipt without trusting the provider, with your own node.

```bash
export MBONGO_CHAIN_ID=<the network's chain id>      # leave unset for the dev network
node docs/integration/examples/03-verify-receipt.mjs <task id> <height where you submitted>
```

It reads blocks from that height, finds the task and its receipt, and checks them. Exit 0 means that all checks passed.

| Check | Question it answers |
|---|---|
| The chain id is yours | Am I reading the right network? |
| The signature is valid | Did this executor really sign it? |
| The receipt is bound to the task | Same task, same input, and the executor that the task names? |
| **Still yours to do:** compare the result | Are the bytes I received the ones behind `output commitment`? `job_client` and `mbongo-mvp verify` do it for you |

## In Mbongo Explorer

Open `/block/<height>`, then the transaction. A task shows `Task id`, and its receipt shows the same value as
`Receipt task id`. The Explorer displays; it does not verify signatures.

## What a receipt does not prove

- That the result is right.
- That the declared model or program really ran. [Computing the answer again](VERIFY_ANSWERS.md) shows that the order gives this answer, when the provider allows it.
- That the executor's key belongs to a given person or company. You learn that from them, outside the chain.

There is no search by task id. Keep the height when you submit.
