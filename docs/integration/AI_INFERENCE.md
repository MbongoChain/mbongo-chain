# AI inference

One workflow is supported: **the text of a CV in, a structured profile out,** with Qwen3-4B on CPU. It is document
extraction, not a chat application, and no other model can be chosen. Use synthetic data only: the provider reads the
text in clear.

> **Tested on Windows 11 on 2026-12-16,** with the model already downloaded. Not yet followed from start to finish on Linux.
> There is a pinned runtime for Windows and for Ubuntu, x86-64 only.

## What you need

A computer with about 6 GB of free memory and 3 GB of disk. With 6 cores, one document takes about a minute.

```bash
cargo build --release -p mbongo-compute --bin mvp_service --bin mbongo-mvp
scripts/setup-mvp-inference-runtime.sh     # downloads the pinned llama.cpp build and model, and checks both
```

## Run it

Start from [steps 1 and 2 of the quickstart](QUICKSTART.md), and fund the executor as in step 4. Then:

```bash
export MBONGO_MVP_EXECUTOR_KEY_FILE="$DEMO/executor.key"
export MBONGO_MVP_KEY_FILE="$DEMO/client.key"
export MBONGO_MVP_EXECUTOR=$(mvp_service --dev executor-address)
mvp_service --dev serve > "$DEMO/mvp.log" 2>&1 &      # ready when the log shows RUNTIME_PROFILE
mbongo-mvp --dev submit crates/mbongo-compute/fixtures/synthetic-cv.txt --wait --show-result
```

Expected: `OUTCOME=VERIFIED`, then the profile. Add `--json` for a program. Other commands: `status`, `result` and `verify`, each
with the task id.

| Line | Means |
|---|---|
| `Receipt integrity: VERIFIED` | The right executor signed a receipt for this task |
| `Result commitment: VERIFIED` | These are the bytes it signed for |
| `Schema conformity: VERIFIED` | The profile has the expected shape |
| `Business extraction accuracy: NOT ASSESSED` | **Nobody checked that the facts are right.** Always so |

Exit codes: [`MVP_HTTP_CLI.md`, section 14](../product/MVP_HTTP_CLI.md#14-error-model).

## Limits

- The service listens on loopback only, and runs one job at a time.
- Everything is in memory. If the service stops, results are lost; receipts stay on the chain.
- A person must review each profile before any decision.

Measurements of a real run: [technical notes](../product/AI_INFERENCE_DEMONSTRATION_2026-12-16.md).
