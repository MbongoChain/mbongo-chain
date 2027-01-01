# Build on MbongoChain

Guides for people who integrate with MbongoChain without working on the blockchain itself.

| | |
|---|---|
| **Status** | **INFORMATIVE** (2026-12-17). Everything here was run as written, unless it says otherwise. Protocol v0.5 has been locked since 2027-01-01 ([lock](../specs/PROTOCOL_LOCK_v0.5.md)) |
| **Where you can use it** | On your own machine, with the built-in dev network. The project's own network is private: access is by its operator's authorization. **There is no public testnet and no mainnet** |
| **Not here** | Addresses, keys or settings of the private network. Its operators give them directly |

## Start here

| You want to | Guide |
|---|---|
| See it work on your machine | [Developer quickstart](QUICKSTART.md) |
| Read the chain from your code | [API and SDK](API_AND_SDK.md) |
| Send work to a compute provider | [Compute consumer](COMPUTE_CONSUMER.md) |
| Run work for others, on an isolated Linux provider | [Compute provider](COMPUTE_PROVIDER.md) |
| Become the private network's first external provider. **Nobody is admitted yet** | [First external provider](FIRST_EXTERNAL_PROVIDER.md) |
| Run a chat for people you invite, with a receipt for each answer. **Private alpha** | [Mbongo Chat](../../mbongo-chat/README.md) |
| Run the supported AI workflow | [AI inference](AI_INFERENCE.md) |
| Check a receipt yourself | [Verify a receipt](VERIFY_RECEIPTS.md) |
| Compute an answer again, to check more than its signature | [Verify answers](VERIFY_ANSWERS.md) |
| Ask a question that the gateway cannot read. **The provider still can** | [Private requests](PRIVATE_REQUESTS.md) |
| Call the AI workflow from your own application | [External application](EXTERNAL_APPLICATION.md) |
| Run a node of a private network, with its operator's agreement | [Node operator](NODE_OPERATOR.md) |

## What you can do now, and what you cannot

| Now | Not yet |
|---|---|
| Read the network identity, blocks, transactions and balances | Find a transaction's block from its hash. RFC 0007 covers it, and it is not merged |
| Submit a generic job to one provider you know, and verify the result | Find providers: each one is added by a person |
| Chat with Qwen3-4B, through a gateway with a key for each person, several providers and fallback | Public access, streaming before the receipt, or a model on a GPU |
| Accept or refuse each consumer account, with limits, on your own provider | Be proven honest: a provider's model and computer are its word |
| Extract a structured profile from a CV text with a real model, on CPU | Other models, other documents |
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
| Chat with two people and two providers: access, revocation, fallback, receipts | Yes | Yes, both providers on one computer (2026-12-17) |
| Examples 01, 02 and 03 | Yes | Yes |
| Generic job: `provider_service` and `job_client` | Yes | Yes: task in block 9990, receipt in block 9992 |
| AI workflow | Yes | Yes, through example 04: task in block 10012, receipt in block 10027 |
| Receipts visible in Mbongo Explorer | Not run | Yes |
| AI workflow, with the consumer and the provider on **two machines** | Not run | Yes: task in block 11636, receipt in block 11653. See [Compute consumer](COMPUTE_CONSUMER.md#two-machines) |

**Windows and Linux.** Each guide says where it was followed. On Linux, CI follows the provider installation as it is written, with the real model. No other
guide was followed there from start to finish.

Older guides in `docs/` (`getting_started`, `ts_sdk_overview`, `compute_provider_setup`, `full_node_setup`,
`openapi_reference`, `cli_*`) describe designs that were never built, or are out of date. Use these instead.
