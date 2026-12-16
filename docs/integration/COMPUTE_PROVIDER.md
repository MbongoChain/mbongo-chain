# Compute provider

You run jobs for consumers you know. `provider_service` takes a job, starts **your** program for it, and anchors a
signed receipt for the result.

There are two ways to start:

- **[Serve a model on Linux](#serve-a-model-on-linux):** an isolated provider, ready to answer for others once its operator and its consumers agree.
- **[Run any program, for a local test](#run-any-program-for-a-local-test):** on any system, without isolation.

## Serve a model on Linux

One computer, with its own node already running and synchronized. Ubuntu 24.04 with systemd is what was tested. You need root, Node.js
20.19 or later, `nftables` and `curl`, and about 8 GB of memory for the model below.

**Before you start:** the installation sets a firewall that drops every new incoming connection, except to the ports you list. **List your SSH
port, or you lock yourself out.**

```bash
# 1. Build, and get the engine and the model. Both downloads are checked.
git clone https://github.com/MbongoChain/mbongo-chain && cd mbongo-chain
cargo build --release -p mbongo-compute --bin provider_service
scripts/setup-mvp-inference-runtime.sh
P=scripts/provider/mbongo-provider.sh
CACHE=~/.cache/mbongo/inference

# 2. Install: accounts, files, firewall, services. 22 is the SSH port here.
sudo env "PATH=$PATH" MBONGO_INBOUND_ALLOW=22 bash $P install target/release

# 3. The model. Its SHA-256 is checked now, and before each start.
sudo bash $P model $CACHE/runtime/b11669-ubuntu-x64/llama-b11669 $CACHE/models/Qwen3-4B-Instruct-2507-Q4_K_M.gguf \
  3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597 qwen3-4b-instruct-2507-q4_k_m

# 4. Your identity, and your node. Use --dev instead of --genesis for the local test network.
sudo bash $P configure http://127.0.0.1:9944/rpc http://127.0.0.1:8080 --genesis genesis.json

# 5. Start, then see what the computer has and how fast it answers.
sudo bash $P start
sudo bash $P detect
sudo bash $P calibrate
```

Step 4 prints `EXECUTOR=0x…`: give it to the operator of the network, who must fund that account once before you can sign receipts. **Back up
`/srv/mbongo/keys/executor.key`.** It is your identity, it is never replaced, and whoever holds it can sign as you.

The provider starts with the computer. `status` shows its three services, and `stop` stops it. **It refuses to start if its isolation is not
complete,** and says why in `journalctl -t mbongo-provider`: see [the refusal codes](../runbooks/PROVIDER_CONTAINMENT_LINUX.md#refusals).

| What runs | What it can reach |
|---|---|
| The provider | Your node. It holds your keys |
| A runner, for each request | One connection to the model. Nothing else: no network, no local service, no key, nowhere to write |
| The model | Its own files and its socket. No network, no key, no job |

**What `detect` and `calibrate` say is your word,** and is marked `CLAIM`. A consumer measures for itself.

**Not ready yet:**

| Missing | Meanwhile |
|---|---|
| A list of the accounts you accept. **Any account that exists on the chain may submit** | Let in only the consumers you know, with your firewall |
| A signed declaration of your models and your computer, and a list of providers | Give your endpoint file to each consumer. A person adds you |
| GPU | The model runs on the processor |

To serve another machine, add [a TLS server in front](#before-serving-another-machine). **Synthetic and non-sensitive requests only, for
now: you can read every conversation.**

## Run any program, for a local test

### What you need

| | |
|---|---|
| A node | Yours, on the same machine |
| An executor key, with an account that exists | Its signature is your name on every receipt. Keep it as a secret |
| A program, the *runner* | In any language, speaking `mbongo-runner:v1`, below |
| A configuration file | Made by [`00-prepare-local-demo.mjs`](examples/00-prepare-local-demo.mjs) for a local test |

```bash
provider_service --config provider.json --dev        # or --genesis <file>
```

It prints `PROVIDER_BIND`, `EXECUTOR` and the isolation in force, and is ready at `STATE=DURABLE`.

### The runner

The service starts one process per job:

| | |
|---|---|
| Environment | Empty, except `MBONGO_JOB_DIR` and what `pass_env` lists. On Windows, Node.js needs `SystemRoot` |
| Standard input | `mbongo-runner:v1 <job digest> <input length>`, a newline, then the input bytes |
| Job directory | `job.json`, and the job's files under `artifacts/`, named by their SHA-256 |
| Standard output | `mbongo-runner:v1 ok <output length>`, a newline, then the output bytes. Nothing else |
| Time | Killed after the job's `max_wall_ms` |

A job runs at least once: your program may run twice for one task, and one receipt is anchored.
[`mbongo-runner-fixture.mjs`](../../scripts/fixtures/mbongo-runner-fixture.mjs) is a working example for tests.

## Before serving another machine

| Requirement | Why |
|---|---|
| **Linux, with `isolation.mode` set to `required`** | With `none`, the runner can read your executor key. `none` is for a local test only, and is all that Windows offers. The installation above sets it. [Containment runbook](../runbooks/PROVIDER_CONTAINMENT_LINUX.md) |
| **A TLS 1.3 server in front** | The service refuses to listen on anything but loopback. [TLS reference](../runbooks/PROVIDER_TLS_REFERENCE_LINUX.md) |
| **A firewall that lets in only the consumers you know** | There is no rate limit |
| **A private certificate authority** | Consumers trust only the one in their endpoint file |

## Limits

- **No payment.** Receipts carry no price, and no balance moves for the work.
- **No discovery and no scheduling.** Consumers must know you.
- **Any account that exists may submit.** The service checks signatures. Who may reach it is up to your firewall.
- **One runner for AI models:** [`runner.mjs`](../../mbongo-chat/runner.mjs), for a server with an OpenAI-style interface. Only llama.cpp with
  Qwen3-4B was tested. The CV workflow uses another program: [AI inference](AI_INFERENCE.md).
