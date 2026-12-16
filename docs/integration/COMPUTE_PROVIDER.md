# Compute provider

You run jobs for consumers you know. `provider_service` takes a job, starts **your** program for it, and anchors a
signed receipt for the result.

> **Tested on Windows 11 on 2026-12-16,** without isolation, for a consumer on the same machine. The isolated Linux set-up is
> tested by CI, and has not been followed by hand from this guide.

## What you need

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

## The runner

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
| **Linux, with `isolation.mode` set to `required`** | With `none`, the runner can read your executor key. `none` is for a local test only, and is all that Windows offers. [Containment runbook](../runbooks/PROVIDER_CONTAINMENT_LINUX.md) |
| **A TLS 1.3 server in front** | The service refuses to listen on anything but loopback. [TLS reference](../runbooks/PROVIDER_TLS_REFERENCE_LINUX.md) |
| **A firewall that lets in only the consumers you know** | There is no rate limit |
| **A private certificate authority** | Consumers trust only the one in their endpoint file |

## Limits

- **No payment.** Receipts carry no price, and no balance moves for the work.
- **No discovery and no scheduling.** Consumers must know you.
- **Any account that exists may submit.** The service checks signatures. Who may reach it is up to your firewall.
- **No runner for AI models is provided.** The supported AI workflow uses another program: [AI inference](AI_INFERENCE.md).
