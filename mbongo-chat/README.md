# Mbongo Chat: private preview

A chat page and an OpenAI-style API for the people you give a key to, answered by the compute providers you choose. Each answer comes from a real model, through Mbongo Compute, and is shown
only once its receipt is on MbongoChain and has been checked.

| | |
|---|---|
| **Status** | **PRIVATE PREVIEW** (2026-12-16). For its operator and the people they invite, with no personal or confidential data |
| **Model** | Qwen3-4B on CPU, with llama.cpp. No other model or engine was tested |
| **Not here** | Payment, wallet, public access. The gateway listens on loopback only |

```text
                                  ┌─ job_client ── provider A ── runner.mjs ── llama-server (stays loaded)
browser or API client ── gateway ─┤
                            │     └─ job_client ── provider B ── …
                       checks each receipt, in the blocks of your node
```

Only the gateway, its page and `runner.mjs` are new. Jobs, tasks and receipts use the existing `mbongo-job:v1`, `mbongo-runner:v1` and
receipt formats, unchanged.

## Start it

You need about 6 GB of free memory and 3 GB of disk. From the repository root, do
[steps 1 and 2 of the quickstart](../docs/integration/QUICKSTART.md): they build the programs and start a local node. Then:

```bash
scripts/setup-mvp-inference-runtime.sh          # once: downloads the pinned llama.cpp and model, and checks both
node mbongo-chat/start.mjs ../mbongo-chat-data  # a directory of your choice, made on the first run
```

Open `http://127.0.0.1:8750` and enter the access key, from the file that the command names. Ctrl-C stops everything. For the receipt
links, start [Mbongo Explorer](../docs/integration/QUICKSTART.md#6-look-at-it-in-mbongo-explorer) too. The provider it starts has a
[console](../docs/integration/COMPUTE_PROVIDER.md#the-console), at `http://127.0.0.1:8770`.

**On a private network,** with its operator's agreement, change `chat.json` in that directory: `genesis`, `chain_id`, the addresses of
**your own** node, and two key files. The consumer and the provider need two accounts that already exist. Never point it at the producer.

## People and providers

`admin.mjs` takes the same directory. Its changes need no restart.

```bash
node mbongo-chat/admin.mjs <directory> user add Ada --per-day 50              # prints Ada's key, once
node mbongo-chat/admin.mjs <directory> user remove Ada                        # stops that key at once
node mbongo-chat/admin.mjs <directory> provider add <name> <executor> <where> <key file>
node mbongo-chat/admin.mjs <directory> provider measure <name>                # again, after seven days
```

| A person | |
|---|---|
| Key | Their own. Only its hash is kept. The first, in `api.key`, is the operator's |
| Requests | 100 a day and 2 at once, unless you say otherwise (`--per-day`, `--waiting`). One that reached no provider does not count |
| Providers | All of them, or those of `--providers a,b` |
| Conversations | In their own browser tab. The gateway keeps none, and signing out erases them |

| A provider | |
|---|---|
| Where | A URL on this machine, or a [`provider-endpoint-v1`](../docs/integration/COMPUTE_PROVIDER.md#before-serving-another-machine) file for another one, over TLS |
| Account | **One of yours for each provider,** which its operator must `allow`: an account signs one task at a time |
| Adding it | Its signed declaration is checked, then it runs three real jobs. If one fails, it is not added |
| Measured here | How long an answer takes from this gateway, whether the receipts verify, whether the answers are the expected ones. Kept with the task ids |
| Declared | Its computer, isolation, speed and model. **Its word, and shown apart from what was measured** |
| Not isolated | It serves the operator only, and the people given it by name |

**Who answers.** `Automatic` takes a provider that is available, with the shortest queue, then the fastest measured. If it fails or stops answering for
about 15 seconds, the next one gets a **new** task, and the answer lists the attempt. The first provider has read the conversation all the same, and may still finish its task. Someone
who chooses a provider by name gets that one or an error: never another reader.

Tests: `npm test`, in this directory. They need the built SDK, but no model and no node. CI runs them.

## API

Every route needs `Authorization: Bearer <access key>`.

| Route | |
|---|---|
| `GET /v1/models` | The model, and the hash the provider declares for its file |
| `POST /v1/chat/completions` | A conversation, as in the OpenAI API. `stream` is supported |
| `POST /v1/mbongo/verify` | Takes the `mbongo.replay` of an answer, as it came, and has the answer computed again. Says `REPRODUCED`, `MISMATCH`, `INCOMPATIBLE_ENVIRONMENT` or `UNAVAILABLE`, with the verifier's signed report if there is one |
| `GET /v1/mbongo/private/<name>`, and `CONNECT <name>:443` | For [private requests](../docs/integration/PRIVATE_REQUESTS.md): what a service signed about its channel, then bytes that the gateway cannot read. For `CONNECT`, the key goes in `Proxy-Authorization` |
| `GET /v1/mbongo/status` | Your requests of today, the node, and each provider you may use: its state, what it declares, what was measured |

```bash
curl http://127.0.0.1:8750/v1/chat/completions \
  -H "Authorization: Bearer $(cat ../mbongo-chat-data/api.key)" -H "Content-Type: application/json" \
  -d '{"model":"qwen3-4b-instruct-2507-q4_k_m","messages":[{"role":"user","content":"What is a receipt?"}]}'
```

- **Accepted:** `model`, `messages` (text, from `system`, `user` or `assistant`), `max_tokens`, `temperature`, `top_p`, `seed`, `stream`,
  `response_format` (`text` or `json_schema`), and `provider` (a name, or `auto`). Anything else is refused rather than ignored.
- **Added to the answer:** `mbongo`, with the provider, the attempts before it, the task, the receipt, their blocks, the checks made, and the time taken. `mbongo.replay` holds what a verifier
  needs, **the question and the answer included**, or `null` when this provider's answers cannot be computed again. The gateway keeps no copy of it.
- **Streaming:** the answer arrives in one piece, after its receipt is verified. Empty chunks before it carry `mbongo.status`: `queued`,
  `submitting`, `running`, `verifying`, and `failed_over` when another provider takes over.

| Bound | |
|---|---|
| Conversation | 8 KiB, 64 messages |
| Answer | 512 tokens |
| Requests | On each provider, one runs and three wait. The next gets `429` |
| Time | 180 s for the provider, 240 s in all |

| Error | HTTP | |
|---|---|---|
| `invalid_request`, `request_too_large` | 400, 413 | Nothing was submitted |
| `unauthorized`, `forbidden` | 401, 403 | Wrong key, or a request from another site |
| `evidence_refused` | 422 | The evidence of an answer does not hold together. The message names the check |
| `busy`, `quota_exceeded` | 429 | Try again later, or tomorrow |
| `provider_refused` | 502 | The provider does not accept this gateway's account, or its limits are reached |
| `inference_failed` | 502 | The provider gave up, or signed something that is not an answer |
| `receipt_verification_failed` | 502 | **The answer is withheld** |
| `node_unavailable`, `provider_unavailable` | 503 | Usually before anything was submitted |
| `timeout` | 504 | The task may still finish on the chain |

## What a verified receipt means

The gateway reads the blocks of your node and checks, apart from `job_client`, that the task is for this request and names the expected
provider, and that this provider signed a receipt for this task and for exactly these answer bytes.

**It does not prove that the answer is right, or which model wrote it.** `start.mjs` checks the files of llama.cpp and of the model before
it starts them, but that is the provider checking itself: a consumer only has its word. The model time is also the provider's word.

## Computing an answer again

A verifier with an engine of its own can compute an answer again, and compare every byte. [Verify answers](../docs/integration/VERIFY_ANSWERS.md) says how to run one and add it here. The page shows the receipt and this
verification apart, because they say different things. A provider whose answer does not match gets no new request until you run `provider resume`.

**Even then, nothing shows who computed the answer first, on which computer, or that it is true:** [what each level shows](../docs/architecture/INDEPENDENT_VERIFICATION.md#what-each-level-says).

## Security

- **`start.mjs` runs the provider without isolation** (`isolation.mode` is `none`), as Windows allows nothing else. That is acceptable only
  because the provider, the runner and the consumer are all yours, on one machine. The gateway does not send it anyone else's requests.
- **An isolated provider exists, on Linux:** [Compute provider](../docs/integration/COMPUTE_PROVIDER.md#serve-a-model-on-linux). It uses the same
  runner. Add it with `admin.mjs`. It also runs under [WSL2](../docs/integration/COMPUTE_PROVIDER.md#on-wsl2).
- **The gateway listens on loopback only.** To reach it from another computer, use an SSH tunnel, with an account for each person.
- **Synthetic, non-sensitive text only.** No personal information, confidential document or recruitment data.
- **The gateway writes no question and no answer to a file, an argument or a log.** They are in its memory while it answers, and memory can reach the disk through the
  system's swap. Its operator can still read them.
- **To keep a question from the gateway,** do not use its page: [ask with a program of your own](../docs/integration/PRIVATE_REQUESTS.md). The provider and the verifier still read it.
- **The operator of the gateway and the provider read conversations in clear.** The page says so before and during use. The provider's encrypted state keeps inputs for an hour and results for a day. The chain
  holds only hashes, and a random salt keeps short messages from being guessed from them.
- **The page keeps the key and the conversations in the browser tab's storage,** until the tab closes.
- The model server has its own key, and gives no web page leave to read it.

## Limits

- **Cancelling** frees you, not the provider: a task already on the chain runs to its end, and the next request waits for it.
  `provider_service` has no way to cancel a task.
- **Failed requests** can leave a task without a receipt on the chain.
- **Conversations are sent whole each time,** so they get slower as they grow, up to the 8 KiB bound.
- **People share the gateway's accounts** on the chain. A receipt does not say which of them asked.
- **A provider can behave well when it is measured, and otherwise later.** Nothing here proves which model or computer answered.
- A small model makes confident mistakes. The page says so.

## Measured

2026-12-16, Windows 11, Intel i7-8850H **on battery**, 6 threads, CPU only. A few requests: an observation, not a benchmark.

| | Local dev network, 1 s blocks | Private network, 5 s blocks |
|---|---|---|
| Requests | 3 | 4 |
| From sending to a verified answer | 7.6 to 12.2 s | 17.1 to 26.1 s |
| Of which the model | 3.7 to 8.9 s | 4.1 to 14.0 s |

**Two providers on that private network, the same evening:** the one above, and an isolated one under WSL2. Two people asked at once and got separate, verified
answers. The isolated provider was killed during an answer, and finished it 20 s after it was asked. Stopped for good during another, it was replaced
by the other provider, and the answer came verified after 59 s.

- **Model server:** 5.3 GB of memory, of which 3.1 GB private; 26 to 84 s of CPU per answer. It was loaded once, for all of them.
- **Provider:** 11 MB.
- Most of the rest is waiting for two blocks: one for the task, one for the receipt.
- Run in a real browser: several conversations, a follow-up question, the link to the receipt in Mbongo Explorer, and stopping a request.
- Failures, each with the real programs: provider or node away, a node that alters receipts, a missed deadline, the wrong provider, and
  the model server killed, which starts again by itself.
