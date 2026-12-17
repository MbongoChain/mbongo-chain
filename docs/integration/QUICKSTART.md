# Developer quickstart

From nothing to a verified compute receipt, on your own machine. No access to any network is needed.

> **Tested on Windows 11, in Git Bash, on 2026-12-16:** steps 2 to 5, with programs already built and other ports.
> **Not yet followed from start to finish on Linux or macOS.** CI builds and tests the same programs on Linux.

**You need** Git, Rust 1.85 or later, Node.js 20.19 or later, and what RocksDB needs to build (a C++ compiler and
`libclang`). The first build takes several minutes. The commands are for Bash; on Windows, use Git Bash.

## 1. Build

```bash
git clone https://github.com/MbongoChain/mbongo-chain && cd mbongo-chain
cargo build --release -p mbongo-node
cargo build --release -p mbongo-compute --bin provider_service --bin job_client --bin mvp_service
(cd sdk/typescript && npm ci && npm run build)
export PATH="$PWD/target/release:$PATH"
```

## 2. Start a local network

```bash
DEMO="$PWD/../mbongo-demo"          # on Windows: DEMO="$(cygpath -m "$PWD/../mbongo-demo")"
node docs/integration/examples/00-prepare-local-demo.mjs "$DEMO"
mbongo-node --dev --producer --block-time 1 --no-mdns --data-dir "$DEMO/node" > "$DEMO/node.log" 2>&1 &
```

`--dev` is a test network whose keys are public. Its RPC listens on `127.0.0.1:9944` and its REST on `127.0.0.1:8080`.

## 3. Read it

```bash
node docs/integration/examples/01-read-network.mjs
node docs/integration/examples/02-read-account.mjs e734ea6c2b6257de72355e472aa05a4c487e6b463c029ed306df2f01b5636b58
```

Expected: the chain id, marked `matches your configuration`, a growing height, and a balance of `1000000000 test units`.

## 4. Run a job and get a receipt

The provider needs an account before it can anchor a receipt, so the first commands give it some test units:

```bash
export MBONGO_MVP_EXECUTOR_KEY_FILE="$DEMO/executor.key"
EXECUTOR=$(mvp_service --dev executor-address)
mvp_service --dev fund-executor --funder-key-file "$DEMO/client.key"
provider_service --config "$DEMO/provider.json" --dev > "$DEMO/provider.log" 2>&1 &
sleep 3
job_client --dev --provider http://127.0.0.1:8760 --executor "${EXECUTOR#0x}" \
  --job-spec "$DEMO/job.json" --input "$DEMO/input.json" --key-file "$DEMO/client.key" | tee "$DEMO/result.json"
```

Expected: one line of JSON with a `task_id`, a `receipt_height` and `"technical_level":"T1"`. `output` is hexadecimal:
here it decodes to `{"count":3,"sum":42}`.

## 5. Check the receipt yourself

```bash
TASK=$(node -p 'JSON.parse(require("fs").readFileSync(process.argv[1])).task_id' "$DEMO/result.json")
node docs/integration/examples/03-verify-receipt.mjs "$TASK" 1
```

Expected: `signature          valid, by the executor the task names` and `bound to the task  yes`.

## 6. Look at it in Mbongo Explorer

```bash
(cd mbongo-explorer && npm ci && npm run build && npm start -- -H 127.0.0.1 -p 3100)
```

Open `http://127.0.0.1:3100/block/<height>` with the heights that step 5 printed. The Explorer says `Unverified` until you
tell it which network to expect: see [`mbongo-explorer/.env.example`](../../mbongo-explorer/.env.example).

## Stop

Stop both background programs (`kill %1 %2`) and delete `$DEMO`.

## If something fails

| Message | Cause |
|---|---|
| `MbongoChainMismatchError` | The node is on another network than the one you configured |
| `JOB_RUNTIME_FAILED` | The provider's runner did not start or stopped. It gets an empty environment: list what it needs in `pass_env` |
| `the provider declares another executor` | `--executor` is not this provider's address |
| `provider unavailable` | The provider is not running, or on another port |

Next: [send your own jobs](COMPUTE_CONSUMER.md), or [run the AI workflow](AI_INFERENCE.md).
