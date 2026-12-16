# Mbongo Chat: private preview

A chat page and an OpenAI-style API on your own machine. Each answer comes from a real model, through Mbongo Compute, and is shown
only once its receipt is on MbongoChain and has been checked.

| | |
|---|---|
| **Status** | **PRIVATE PREVIEW** (2026-12-16). For the people who run it, on their own machine, with no personal or confidential data |
| **Model** | Qwen3-4B on CPU, with llama.cpp. No other model or engine was tested |
| **Not here** | Payment, wallet, public access. The gateway listens on loopback only |

```text
browser or API client ── gateway ── job_client ── provider_service ── runner.mjs ── llama-server (stays loaded)
                            │                            │
                       checks each receipt         anchors each receipt
                            └──────── your node ─────────┘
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
links, start [Mbongo Explorer](../docs/integration/QUICKSTART.md#6-look-at-it-in-mbongo-explorer) too.

**On a private network,** with its operator's agreement, change `chat.json` in that directory: `genesis`, `chain_id`, the addresses of
**your own** node, and two key files. The consumer and the provider need two accounts that already exist. Never point it at the producer.

Tests: `npm test`, in this directory. They need the built SDK, but no model and no node. CI runs them.

## API

Every route needs `Authorization: Bearer <access key>`.

| Route | |
|---|---|
| `GET /v1/models` | The model, and the hash the provider declares for its file |
| `POST /v1/chat/completions` | A conversation, as in the OpenAI API. `stream` is supported |
| `GET /v1/mbongo/status` | Whether the node and the provider answer, and how many requests are waiting |

```bash
curl http://127.0.0.1:8750/v1/chat/completions \
  -H "Authorization: Bearer $(cat ../mbongo-chat-data/api.key)" -H "Content-Type: application/json" \
  -d '{"model":"qwen3-4b-instruct-2507-q4_k_m","messages":[{"role":"user","content":"What is a receipt?"}]}'
```

- **Accepted:** `model`, `messages` (text, from `system`, `user` or `assistant`), `max_tokens`, `temperature`, `top_p`, `seed`, `stream`,
  `response_format` (`text` or `json_schema`). Anything else is refused rather than ignored.
- **Added to the answer:** `mbongo`, with the task, the receipt, their blocks, the checks made, and the time taken.
- **Streaming:** the answer arrives in one piece, after its receipt is verified. Empty chunks before it carry `mbongo.status`: `queued`,
  `submitting`, `running`, `verifying`.

| Bound | |
|---|---|
| Conversation | 8 KiB, 64 messages |
| Answer | 512 tokens |
| Requests | One runs, three wait. The next gets `429` |
| Time | 180 s for the provider, 240 s in all |

| Error | HTTP | |
|---|---|---|
| `invalid_request`, `request_too_large` | 400, 413 | Nothing was submitted |
| `unauthorized`, `forbidden` | 401, 403 | Wrong key, or a request from another site |
| `busy` | 429 | Try again later |
| `inference_failed` | 502 | The provider gave up, or signed something that is not an answer |
| `receipt_verification_failed` | 502 | **The answer is withheld** |
| `node_unavailable`, `provider_unavailable` | 503 | Usually before anything was submitted |
| `timeout` | 504 | The task may still finish on the chain |

## What a verified receipt means

The gateway reads the blocks of your node and checks, apart from `job_client`, that the task is for this request and names the expected
provider, and that this provider signed a receipt for this task and for exactly these answer bytes.

**It does not prove that the answer is right, or which model wrote it.** `start.mjs` checks the files of llama.cpp and of the model before
it starts them, but that is the provider checking itself: a consumer only has its word. The model time is also the provider's word.

## Security

- **`start.mjs` runs the provider without isolation** (`isolation.mode` is `none`), as Windows allows nothing else. That is acceptable only
  because the provider, the runner and the consumer are all yours, on one machine. **Do not serve anyone else with it.**
- **An isolated provider exists, on Linux:** [Compute provider](../docs/integration/COMPUTE_PROVIDER.md#serve-a-model-on-linux). It uses the same
  runner. The gateway reaches a provider on its own machine only.
- **Synthetic, non-sensitive text only.** No personal information, confidential document or recruitment data.
- **The operator of the gateway and the provider read conversations in clear.** The page says so before and during use. The provider's encrypted state keeps inputs for an hour and results for a day. The chain
  holds only hashes, and a random salt keeps short messages from being guessed from them.
- **The page keeps the key and the conversations in the browser tab's storage,** until the tab closes.
- The model server has its own key, and gives no web page leave to read it.

## Limits

- **Cancelling** frees you, not the provider: a task already on the chain runs to its end, and the next request waits for it.
  `provider_service` has no way to cancel a task.
- **Failed requests** can leave a task without a receipt on the chain.
- **Conversations are sent whole each time,** so they get slower as they grow, up to the 8 KiB bound.
- **One consumer and one provider.** There is no choice of provider, and no account per user.
- A small model makes confident mistakes. The page says so.

## Measured

2026-12-16, Windows 11, Intel i7-8850H **on battery**, 6 threads, CPU only. A few requests: an observation, not a benchmark.

| | Local dev network, 1 s blocks | Private network, 5 s blocks |
|---|---|---|
| Requests | 3 | 4 |
| From sending to a verified answer | 7.6 to 12.2 s | 17.1 to 26.1 s |
| Of which the model | 3.7 to 8.9 s | 4.1 to 14.0 s |

- **Model server:** 5.3 GB of memory, of which 3.1 GB private; 26 to 84 s of CPU per answer. It was loaded once, for all of them.
- **Provider:** 11 MB.
- Most of the rest is waiting for two blocks: one for the task, one for the receipt.
- Run in a real browser: several conversations, a follow-up question, the link to the receipt in Mbongo Explorer, and stopping a request.
- Failures, each with the real programs: provider or node away, a node that alters receipts, a missed deadline, the wrong provider, and
  the model server killed, which starts again by itself.
