# Compute provider

You run jobs for consumers you know. `provider_service` takes a job, starts **your** program for it, and anchors a
signed receipt for the result.

> **Tested on 2026-12-17:** the isolated set-up by CI, on Ubuntu 24.04, with these same commands, and by hand under [WSL2](#on-wsl2) on the private
> network. The local test on Windows 11, without isolation. Not yet tried: a provider on another person's computer.

There are two ways to start:

- **[Serve a model on Linux](#serve-a-model-on-linux):** an isolated provider, ready to answer for others once its operator and its consumers agree.
- **[Run any program, for a local test](#run-any-program-for-a-local-test):** on any system, without isolation.

## Serve a model on Linux

One computer, with its own node already running and synchronized. Ubuntu 24.04 with systemd is what was tested. You need root, Node.js
20.19 or later, `nftables`, `curl` and `libgomp1`, and about 8 GB of memory for the model below.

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

# 5. Accept a consumer, by its account. Until then, every request is refused.
sudo bash $P allow 0x… "Mbongo Chat" max_open_tasks=2 max_wall_ms=180000

# 6. Start, then see what the computer has and how fast it answers.
sudo bash $P start
sudo bash $P detect
sudo bash $P calibrate
```

Step 4 prints `EXECUTOR=0x…`: give it to the operator of the network, who must fund that account once before you can sign receipts. **Back up
`/srv/mbongo/keys/executor.key`.** It is your identity, it is never replaced, and whoever holds it can sign as you.

**Step 3 leaves the engine only its AVX2 kernels,** on a processor that has them, so that [others can compute your answers again](VERIFY_ANSWERS.md). Your declaration then says so. `MBONGO_REPLAYABLE=no` before `bash` keeps every
kernel, and your answers stay signed only.

The provider starts with the computer. `status` shows its services, `stop` stops it, and `uninstall` removes it but keeps your identity. **It refuses to start if its isolation is not
complete,** and says why in `journalctl -t mbongo-provider`: see [the refusal codes](../runbooks/PROVIDER_CONTAINMENT_LINUX.md#refusals).

| What runs | What it can reach |
|---|---|
| The provider | Your node. It holds your keys |
| A runner, for each request | One connection to the model. Nothing else: no network, no local service, no key, nowhere to write |
| The model | Its own files and its socket. No network, no key, no job |

### Who may use it

**Nobody, until you say so.** `allow` names an account and its limits, `revoke` removes it, and `consumers` lists them. The provider reads the
list for every request, so a change needs no restart.

| | |
|---|---|
| An account that is not listed | `403 CONSUMER_NOT_AUTHORIZED` on every signed route, whatever its signature. Nothing of it is kept |
| An account you revoke | Refused at once. Its waiting tasks do not run. One that is already running ends, and its result is refused |
| `max_open_tasks` | Tasks waiting or running, 2 if you do not say. The next gets `429` |
| `max_wall_ms`, `max_memory_mib`, `max_input_bytes`, `max_output_bytes` | The largest job. Yours if you do not say |
| A list that cannot be read | Everyone is refused, and nothing new runs |

`provider_service` is the only program here that takes tasks. Do not run `mvp_service serve` with the same key: it belongs to the CV workflow, and has no such
list. A task that someone only puts on the chain in your name never runs.

### What you declare

Accepted consumers can ask for a **declaration that your key signs**, valid for two minutes: your state, models, isolation and limits, the
computer's processor, memory, storage and GPU, your last calibration, and the environment in which others can compute your answers again. It uses the keys of
[`provider-policy-v1`](../architecture/compute-provider-capability-policy.md), and `x.mbongo.*` where that has none.

```bash
job_client --declaration --provider http://127.0.0.1:8760 --executor <hex> --key-file <key> --genesis genesis.json
```

**All of it is your word, and is marked `CLAIM`.** The signature says who made the claim, not that it is true. A consumer
[measures for itself](../../mbongo-chat/README.md). A GPU is described, not used: this version runs models on the processor.

### The console

`http://127.0.0.1:8770`, with the key in `/etc/mbongo/console.key`: state, node, processor and memory in use, models, calibration, accounts,
tasks and receipts. It reads figures this computer measured, refreshes every few seconds, and can change nothing. It never shows an input or
an answer. From another computer, use an SSH tunnel: `ssh -L 8770:127.0.0.1:8770 <this computer>`.

### On WSL2

Tested on one Windows 11 computer, with Ubuntu 24.04 and systemd under WSL2 (kernel 6.6, 2026-12-16), next to a running follower. **The isolation
starts, and holds.** From inside a job, keys, state, network, local services, `/mnt`, `/run/WSL` and `/init` were all out of reach. The last three
matter here: through them, an ordinary account of the same WSL can read Windows files and start Windows programs.

| | |
|---|---|
| Ports | `MBONGO_INBOUND_ALLOW=none`. Windows still reaches the provider and its console, on `127.0.0.1` |
| Engine | Unpack its archive inside WSL. Unpacked from Windows, it loses its links and does not start |
| Firewall | All WSL distributions share one network, so the rules apply to them all. Others were not tested next to it |
| Memory | WSL gives Linux half of the computer's. The model needs about 4 GB of it |
| Windows | Whoever controls your Windows session controls this provider, keys included. It is not isolated from Windows, only jobs are isolated from it |
| It runs while | Windows runs and WSL is up. Nothing starts it after a Windows restart |

To serve another machine, add [a TLS server in front](#before-serving-another-machine). The whole path for a provider of the private network, with what each side does: [first external provider](FIRST_EXTERNAL_PROVIDER.md). **Synthetic and non-sensitive requests only, for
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

Its `consumers_file` lists the accounts it accepts. The example accepts the dev network's public account.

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
| **A firewall that lets in only the consumers you know** | Accounts are checked, but a stranger can still take your connections |
| **A private certificate authority** | Consumers trust only the one in their endpoint file |

## Limits

- **No payment.** Receipts carry no price, and no balance moves for the work.
- **No discovery and no scheduling.** Consumers must know you.
- **One runner for AI models:** [`runner.mjs`](../../mbongo-chat/runner.mjs), for a server with an OpenAI-style interface. Only llama.cpp with
  Qwen3-4B was tested. What llama.cpp alone needs is sent only to a server that says it is llama.cpp. The CV workflow uses another program: [AI inference](AI_INFERENCE.md).
