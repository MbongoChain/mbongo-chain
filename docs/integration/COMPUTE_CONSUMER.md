# Compute consumer

You have a job, you know a provider, and you want a result you can check.

## What you need

| | |
|---|---|
| A node you trust | Yours, on the same machine. The client reads tasks and receipts from it |
| A key, with an account that exists | A file with 64 hex characters. The account needs no balance for a task, but it must exist |
| The provider's address and executor | Given by the provider, outside the network. There is no directory of providers |
| A job specification | Agreed with the provider: workload, runtime, limits, types. Format: `mbongo-job:v1`, with examples in [`job-contract-v1.json`](../../test-vectors/job/job-contract-v1.json) |

## Run a job

```bash
job_client --dev --provider http://127.0.0.1:8760 --executor <64 hex> \
  --job-spec job.json --input input.json --key-file client.key
```

| Option | Meaning |
|---|---|
| `--dev`, or `--genesis <file>` | The network the task is signed for. Exactly one, from your own configuration |
| `--provider` and `--executor` | A provider **on this machine**. Plain HTTP to another machine is refused |
| `--provider-endpoint <file>` | A provider on another machine, over TLS 1.3. Instead of the two above |
| `--rpc-url`, `--rest-url` | Your node, if not on the default ports |
| `--timeout-secs` | 180 by default |

The specification must be canonical JSON: keys sorted, no spaces, no final newline.

**On success** it prints a JSON report and exits 0. `technical_level: T1` means that the named executor signed a receipt
for this task, that the receipt is on the chain, and that the bytes you received are the ones it commits to.
`business_correctness` is always `NOT_ASSESSED`. **On failure** it exits 3, with a code on standard error.

The provider sees your input in clear. Neither the input nor the result goes on the chain.

## Two machines

`job_client` and `provider_service` are made for it, and CI tests the path between two isolated networks on one host.
**It has not been run between two physical machines.**

`provider_service` listens on loopback only. Its operator puts a TLS 1.3 server in front of it
([reference](../runbooks/PROVIDER_TLS_REFERENCE_LINUX.md)), and gives you a certificate and this file:

```json
{
  "schema": "provider-endpoint-v1",
  "executor": "<64 hex characters>",
  "url": "https://provider.example:8443",
  "trust_anchors": "provider-ca.pem"
}
```

Check the certificate's fingerprint with the operator by another channel, such as a call.
