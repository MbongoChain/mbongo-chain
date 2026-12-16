# Experimental: an OpenAI-style inference server behind `mbongo-runner:v1`

| | |
|---|---|
| **Status** | **EXPERIMENTAL** (2026-12-16). For a local test with synthetic data. Not a supported workflow: that is [AI inference](../../AI_INFERENCE.md) |
| **What it shows** | Generic `mbongo-job:v1` jobs, a conversation and a JSON extraction, answered by a `llama-server` that stays loaded between jobs. Nothing in the node, the provider service or the contracts was changed |
| **What it does not show** | Several inference engines. **Only llama.cpp, with one model, was tested** |
| **Never** | Use it with personal or confidential data, for another machine, or on a provider that serves others: it runs **without isolation** |

```text
job_client ── provider_service ── runner.mjs (one process per job) ── HTTP, loopback ── llama-server (stays loaded)
```

[`runner.mjs`](runner.mjs) uses only `GET /v1/models` and `POST /v1/chat/completions`, and has no dependency. Its tests need no model:
`node --test docs/integration/experimental/openai-chat/runner.test.mjs`

## Run it

Do [steps 1 and 2 of the quickstart](../../QUICKSTART.md), and get the pinned llama.cpp and model with
`scripts/setup-mvp-inference-runtime.sh`. Then set `LLAMA` to the `llama-server` program and `MODEL` to the model file, both under
`~/.cache/mbongo/inference` (on Windows, write the path of `MODEL` as `C:/...`).

```bash
X=docs/integration/experimental/openai-chat
node $X/prepare.mjs "$DEMO" "$MODEL"       # two jobs, and the runner in provider.json; prints the file's SHA-256

"$LLAMA" --model "$MODEL" --alias qwen3-4b-instruct-2507-q4_k_m --host 127.0.0.1 --port 9931 \
  --n-gpu-layers 0 --threads 6 --threads-batch 6 --ctx-size 8192 --parallel 1 \
  --no-webui --no-slots --no-cache-prompt > "$DEMO/llama.log" 2>&1 &
until curl -sf http://127.0.0.1:9931/health; do sleep 1; done

export MBONGO_MVP_EXECUTOR_KEY_FILE="$DEMO/executor.key"
EXECUTOR=$(mvp_service --dev executor-address)
mvp_service --dev fund-executor --funder-key-file "$DEMO/client.key"
provider_service --config "$DEMO/provider.json" --dev > "$DEMO/provider.log" 2>&1 &
sleep 3

for JOB in chat structured; do
  job_client --dev --provider http://127.0.0.1:8760 --executor "${EXECUTOR#0x}" --key-file "$DEMO/client.key" \
    --job-spec "$DEMO/$JOB-job.json" --input "$DEMO/$JOB-input.json" --timeout-secs 300 > "$DEMO/$JOB-result.json"
  node -e 'const r=JSON.parse(require("fs").readFileSync(process.argv[1]));console.log(r.task_id,"receipt block",r.receipt_height);console.log(Buffer.from(r.output,"hex").toString())' "$DEMO/$JOB-result.json"
done
```

Check a receipt with [`03-verify-receipt.mjs`](../../examples/03-verify-receipt.mjs), as in step 5 of the quickstart. Stop every
background program at the end.

## What was measured

2026-12-16, Windows 11, Intel i7-8850H **on battery**, 6 threads, no GPU, the built-in dev network with one-second blocks. llama.cpp
`0.7.0-dev`, build 11669, commit `620d2225c` (`llama-server` SHA-256 `6a4635ae…5141b`). Model Qwen3-4B-Instruct-2507 Q4_K_M
(SHA-256 `3605803b…e597`, 2.5 GB). One machine and a few runs: an observation, not a benchmark.

| | Conversation, 3 runs | JSON extraction, 2 runs |
|---|---|---|
| Submission to verified result | 9.5, 7.5 and 8.2 s | 7.8 and 7.8 s |
| The same request sent straight to the server, once | 4.5 s | 4.8 s |
| Tokens in and out | 80 and 28 | 33 and 40 |
| Server CPU per job | 28 to 32 s | 30 s |
| Receipt, and result against its commitment | Verified, level T1 | Verified, level T1 |
| Output | Same bytes in all runs | Same bytes in both runs |

- **The server was reused:** one process, loaded once in 7.6 s, answered every job. It held 5.3 GB, of which 3.1 GB private.
- **The same bytes twice** is what this machine did. The jobs declare `NON_DETERMINISTIC`, because nothing promises it elsewhere.
- **A job past its deadline** failed with `JOB_LIMIT_WALL_TIME`. The service killed the runner, and the server dropped the request within
  seconds and kept serving.
- **A job asking for another model file** failed with `JOB_RUNTIME_FAILED` after three attempts. Both failed jobs left a task
  without a receipt on the chain.

## Which model answered?

| | Who says so | Who checked it |
|---|---|---|
| The file on disk has this SHA-256 | The operator, through `prepare.mjs` | The operator, once. **Not the consumer** |
| The server loaded that file | The operator, who typed the `--alias` that `/v1/models` repeats | **Nobody** |
| This executor signed this result for this task | The receipt | The consumer, against the chain |

So the model is **declared by the provider, not verified**. A dishonest provider could serve another one, and the receipt would look
the same. The supported workflow goes further: its service checks the program and the model file itself, then starts the server.
The consumer still has to trust that provider. A verified receipt never says that an answer is right.

## Limits

- **It cannot run with isolation and no network.** With `isolation.mode` set to `required` and `network` to `denied`, the service refuses
  to start unless a runner **fails** to reach a loopback listener: exactly what this runner needs. This comes from
  [the containment runbook](../../../runbooks/PROVIDER_CONTAINMENT_LINUX.md); it was not run here. Do not set `network` to `open` for it:
  that lifts the restriction for every destination.
- **The server is outside the job's limits.** `max_memory_mib` would bind the runner, not the model. `binary_sha256` would pin Node.js.
- **The server has no password, and accepts requests from web pages** (llama.cpp warns about it at start-up). Any program, and any site
  open in a browser on this machine, can use it.
- **Canonical JSON has no `true`, `false`, `null`, negative number or fraction.** A structured answer with one of them is refused.
- **The provider does not check the answer against the schema.** T1 says that it is canonical JSON. The consumer must check the rest.
- **One answer, at the end.** No streaming, no tools, no images. The whole conversation is sent, in clear to the provider, each time.
- **The provider hides why a runner failed.** Run the runner by hand to see.

## What a supported version would need

None of this is approved or started.

| Need | What the test showed |
|---|---|
| **Model files checked once, then reused** | A job's artifacts are read into memory, hashed and copied for every job. That is why the model is not one here, and so is only declared. Needed: the service checks a file once, pins it, and gives its path |
| **Inference servers that stay loaded** | The service should start the server from a checked program and file, watch it, restart it, bound its memory, and keep one consumer's text out of another's job |
| **A narrow way to reach it** | One local endpoint allowed for the runner and everything else refused, proven at start-up like today's rule. A Unix socket is a candidate: the current network rule covers IP only |
| **A conversation contract** | Separate from `mbongo-infer:v1`, which is frozen. Roles, context limit, why an answer stopped, streaming and what a receipt then covers, schema checking, and JSON with every value type. An application's own logic stays outside the chain |
| **vLLM and SGLang** | Both offer an OpenAI-style server, so this runner may work unchanged. **Not tested.** Their structured output and determinism must be checked, on suitable hardware |
| **DeepInfer** | Offline Python only when read on 2026-12-16: it would need its own runner or server, one very large model, and accelerators the project does not have |
