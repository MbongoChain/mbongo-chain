# Build on MbongoChain

Guides for people who integrate with MbongoChain without working on the blockchain itself.

| | |
|---|---|
| **Status** | **INFORMATIVE** (2026-12-16). Everything here was run as written, unless it says otherwise. Protocol v0.5 is not locked: formats can still change |
| **Where you can use it** | On your own machine, with the built-in dev network. The project's own network is private: access is by its operator's authorization. **There is no public testnet and no mainnet** |
| **Not here** | Addresses, keys or settings of the private network. Its operators give them directly |

## Start here

| You want to | Guide |
|---|---|
| See it work on your machine | [Developer quickstart](QUICKSTART.md) |
| Read the chain from your code | [API and SDK](API_AND_SDK.md) |
| Send work to a compute provider | [Compute consumer](COMPUTE_CONSUMER.md) |
| Run work for others | [Compute provider](COMPUTE_PROVIDER.md) |
| Try a conversation or a JSON extraction on an inference server of your own. **Experimental**, local test only | [OpenAI-style runner](experimental/openai-chat/README.md) |
| Run the supported AI workflow | [AI inference](AI_INFERENCE.md) |
| Check a receipt yourself | [Verify a receipt](VERIFY_RECEIPTS.md) |
| Call the AI workflow from your own application | [External application](EXTERNAL_APPLICATION.md) |
| Run a node of a private network, with its operator's agreement | [Node operator](NODE_OPERATOR.md) |

## What you can do now, and what you cannot

| Now | Not yet |
|---|---|
| Read the network identity, blocks, transactions and balances | Find a transaction's block from its hash. RFC 0007 covers it, and it is not merged |
| Submit a generic job to one provider you know, and verify the result | Find providers, or let the network choose one |
| Extract a structured profile from a CV text with a real model, on CPU | Chat, other models, other documents, GPU |
| Verify that a receipt is signed by the right provider, for the right task and the right bytes | Prove that the result is correct |
| Look at all of it in Mbongo Explorer, on your own node | Use a public Explorer |
| Use the TypeScript SDK from this repository (0.3.0) | Install it from npm: the published 0.2.0 does not work with this version |
| | Create a wallet, or sign a transfer with a public SDK function |
| | Pay for compute, or be paid: no fee, reward or settlement exists |
| | Rely on quantum-resistant signatures |

## Evidence

Run on 2026-12-16 on Windows 11, with programs built from the sources of the deployed commit:

| What | On the built-in dev network | On the private network |
|---|---|---|
| Examples 01, 02 and 03 | Yes | Yes |
| Generic job: `provider_service` and `job_client` | Yes | Yes: task in block 9990, receipt in block 9992 |
| AI workflow | Yes | Yes, through example 04: task in block 10012, receipt in block 10027 |
| Receipts visible in Mbongo Explorer | Not run | Yes |
| Consumer and provider on **two machines** | Not run | **Not run.** See [Compute consumer](COMPUTE_CONSUMER.md#two-machines) |

CI builds and tests the same programs on Linux. These guides were not followed there step by step.

Older guides in `docs/` (`getting_started`, `ts_sdk_overview`, `compute_provider_setup`, `full_node_setup`,
`openapi_reference`, `cli_*`) describe designs that were never built, or are out of date. Use these instead.
