# Secure Multi-Provider Inference: Proposal

| | |
|---|---|
| **Status** | **APPROVED for step 1** (2026-12-16), which is implemented: [containment runbook](../runbooks/PROVIDER_CONTAINMENT_LINUX.md), [installation](../integration/COMPUTE_PROVIDER.md#serve-a-model-on-linux). Steps 2 and 3 are implemented, with the declaration signed by the provider and the measurement made by the gateway. Step 4 is implemented in Mbongo Chat. Step 5 is open |
| **Goal** | Mbongo Chat for several authorized users, answered by several independent providers |
| **Builds on** | P2 containment, P3 transport, the planned P4 and P5 of [`G2_MBONGO_JOB_V1_PLAN.md`](G2_MBONGO_JOB_V1_PLAN.md) §10, [`provider-policy-v1`](compute-provider-capability-policy.md), and the Mbongo Chat preview (#343) |
| **Protocol** | No change. No consensus, RPC, receipt or frozen-contract change is needed for any step below |

**In short**

1. **Isolation.** The model server sits behind a Unix socket, under its own account, with no network. The runner gets one open connection
   to it, and can open no other socket of any kind. Done.
2. **Providers.** Most of onboarding exists. Missing: a list of consumers a provider accepts, a signed declaration, and a benchmark run by
   the consumer.
3. **Users.** One gateway with a key per user. It needs no new service.
4. **Order.** Five steps, one pull request each. The first needs a decision on the boundary, the last needs a Linux computer.

## 1. The isolation problem

> **What was built differs from section 1.3 in two ways,** both stricter. Option F was chosen instead of A, because abstract sockets stayed
> reachable with A: the service opens the connection and passes it, and a system call filter refuses the runner every other socket. And the
> private view of the host is made by the launcher, not by a systemd unit, so that it cannot be left out. Systemd isolates the model server.
> Sections 1.1 to 1.5 are kept as the reasoning of the decision. The runbook says what is enforced.

A provider's runner must reach a model server that stays loaded. `isolation.network = "denied"` refuses to start unless the runner
**fails** to reach loopback, so a model server on a TCP port is out of reach, by design. The preview therefore runs with isolation off.

### 1.1 What each part can do today

| Part | Account | Trusted with |
|---|---|---|
| `provider_service` | `mbongo-provider` | The executor key, the state. Not exposed to a model |
| Runner, one process per job | `mbongo-runner` | Nothing. No capability, no IP traffic, its own cgroup |
| **Model server** | **Not defined** | It parses every prompt and schema, in C++ or Python. **It is the part most exposed to hostile input** |

So the question is not only how the runner reaches the model server. It is also what a compromised model server could reach.

### 1.2 Options

| Option | Runner's reach | New privilege or code | Verdict |
|---|---|---|---|
| **A. Unix socket, access by file permission** | One socket | None in the mechanism. Checks at start-up | **Recommended** |
| B. Firewall exception for one loopback port | That port, whoever listens on it | One rule. The start-up proof would no longer mean "no loopback" | Rejected: weakens an existing control, and a port has no owner |
| C. A network namespace per job, with a virtual link | One address | `CAP_SYS_ADMIN` in the service, or a privileged helper | Rejected: already refused in P3-B for that reason |
| D. A local filtering proxy | What the proxy allows | A new component in the path, and its parser | Not now. It only adds a route filter, and the server can disable what we do not use |
| E. Call the model server from `provider_service`, with no runner | None | Puts model output in the process that holds the key | Rejected as the general path. It is how the released CV workflow works, and that stays as it is |
| F. Pass an open connection to the runner, and forbid it every socket call | Exactly one connection | Changes what runs between fork and exec, and the rule that no descriptor is inherited | Strongest. Kept as a later hardening |
| G. gVisor or a microVM | One socket, or a virtual one | A new runtime to install and maintain, and GPU pass-through to solve | For untrusted runner code, which is not supported today |

**A follows common practice.** A sandbox with no network and one Unix socket is how
[sandbox-runtime](https://github.com/anthropics/sandbox-runtime) reaches its proxy on Linux. A
[pathname socket](https://man7.org/linux/man-pages/man7/unix.7.html) needs write permission to connect to, so the kernel does the access control.

**It fits the engines.** llama.cpp serves on a path that ends in `.sock`, in the build we already pin. vLLM has `--uds`. For SGLang, no
such option was found in its server arguments: it would need a small relay or a patch, to check at the time.

### 1.3 The design

```text
 mbongo-provider            mbongo-runner                     mbongo-model
┌──────────────────┐  job  ┌───────────────────┐  socket     ┌────────────────────────┐
│ provider_service │ ────> │ runner, per job   │ ──────────> │ model server, loaded   │
│ key, state       │       │ no IP traffic     │ model.sock  │ no network at all      │
└──────────────────┘       └───────────────────┘             │ model file: read only  │
   started by systemd, with a private /run and /tmp          └────────────────────────┘
```

| Piece | Setting |
|---|---|
| Socket directory | `/run/mbongo-model`, owner `mbongo-model`, group `mbongo-runner`, mode 2710: the runner can pass through, not list or write |
| Socket | Mode 660, by the server's umask. Only the model's account and the runner's group may connect |
| Model server | A systemd unit: `PrivateNetwork=yes`, `RestrictAddressFamilies=AF_UNIX`, read-only file system, no capability, `MemoryMax`, no access to keys, state or jobs. It removes a stale socket, then restarts by itself |
| Model file | Owned by root, read-only for the model's account, unreadable for the runner. Its SHA-256 is checked before each start |
| Provider | The existing launcher, unchanged, started by a systemd unit with a private `/run`, where only the model's directory is visible |
| Runner | Accepts `unix:/run/mbongo-model/model.sock`. The TCP form stays for local tests with isolation off |

**Code to write, all of it checks:** `isolation.model_socket` in the provider's configuration, the path and the expected owner. At start-up
the service refuses, with its own codes, if the owner, the mode or a parent directory is wrong, or if a contained process cannot connect.
Every existing proof stays, the refusal of loopback first.

### 1.4 What was tested

On disposable GitHub machines (Ubuntu 24.04, kernel 7.0), from a throwaway branch whose crates and launcher are identical to `dev`:
[run 1](https://github.com/MbongoChain/mbongo-chain/actions/runs/49907354403),
[run 2](https://github.com/MbongoChain/mbongo-chain/actions/runs/49909163491) with the systemd units. The pinned llama.cpp, and a 1 MB test model.

| From inside a real contained job, network denied | Run 1: launcher only | Run 2: with a private `/run` |
|---|---|---|
| Inference through the socket, receipt verified on a dev chain | Yes | Yes, also after the model server was killed |
| Model socket | Connected | Connected |
| Node RPC and REST, the provider, SSH, an outside address | Refused | Refused |
| Keys, state, model file, listing the socket directory | Denied | Denied |
| Removing or replacing the socket | Denied | Denied |
| A socket of another service | Denied | Not visible |
| **D-Bus and the DNS resolver's socket** | **Connected** | Not visible |
| **A socket in the abstract namespace** | Not tested | **Connected** |

The model server had no interface but its own loopback and no TCP listener. From its sandbox, the node, an outside address, the keys, the
state and the jobs were refused, and the model file could not be changed. Two other accounts could not connect to its socket.

**Not tested:** a real model under these units, a GPU, vLLM, another distribution, and a start-up check that does not exist yet.

### 1.5 What stays open

| Limit | Position |
|---|---|
| **Sockets open to everyone** | Already stated in the [containment runbook](../runbooks/PROVIDER_CONTAINMENT_LINUX.md), and now measured: through them a compromised runner could talk to system services or leak by DNS. The systemd unit removes it. **The launcher used alone does not** |
| **Abstract sockets** | Still reachable. File permissions do not apply to them. Landlock can forbid them from kernel 6.12, newer than Ubuntu 24.04's first kernel. Option F removes them on any kernel |
| **One model server for all jobs** | A compromised one sees every later prompt until it restarts. Slots and prompt reuse stay off |
| **Schemas from users** | They reach the engine's grammar code. The gateway bounds their size. They can be turned off per provider |
| **Windows** | No isolation, as today. A provider that serves others must run Linux |

## 2. Joining as a provider

| Step | Exists | Missing |
|---|---|---|
| Identity | An executor key and account. Its holder signs every receipt. `provider-endpoint-v1` gives its address and its own certificate authority, out of band | A command that prints a provider's identity: today it is in `mvp_service` |
| Secure link | TLS 1.3 and signed, replay-protected requests (P3-C) | A run between two machines with this pair. The two-machine run used another program, over SSH |
| **Who may submit** | Any account that exists on the chain. The firewall is the only filter | **`allowed_submitters` in the provider's configuration.** Required before a second party is involved |
| Hardware and models | `GET /v1/capabilities`, marked `DECLARED`. Dimensions for memory, accelerator, throughput and runtime in `provider-policy-v1` | A signature and an expiry (P4). New dimensions for storage, accelerator memory and model: the policy document allows this as a minor extension |
| Benchmark | Nothing | Three fixed jobs, sent by the **consumer** |
| Availability | The same route | The consumer asks before it submits, as the gateway does today |
| Execution and receipts | Complete | Nothing |

**The shortest path for a new computer:** install, `prepare`, create the key, start the two units, send the endpoint file and the signed
declaration to the gateway's operator. The operator adds the provider to a static list, funds its account, and runs the benchmark. A
person decides every time. There is no automatic admission.

### 2.1 Declared is not measured

The policy model already has the levels. This uses the first two.

| Level | What it covers here |
|---|---|
| `CLAIM` | Everything the provider says: processor, GPU, RAM, VRAM, storage, the model's name and hash, its own timings. **A measurement the provider makes of itself is still a claim** |
| `CONTROL_PLANE_VERIFIED` | What the consumer saw for itself, with a date, an expiry and the task ids as reference: it holds its key, it answered, how long it took, its receipts verified |

**The benchmark** is three ordinary jobs at temperature 0: a short prompt, a long prompt, a long answer. Their token counts are known in
advance for the pinned model, so speed does not rest on the provider's count. It gives reading speed, writing speed, overhead, and whether
the answers match the reference. Results expire, and real requests keep them current.

**What it cannot show:** RAM, VRAM or a GPU's name, only whether the work was done at that speed. Matching answers suggest the right model
on the same engine and kind of processor. They prove nothing, and a difference can be honest. A provider could also pass the test with one
computer and serve with another. Proving the model needs attestation (K) or re-execution (G3), which stay separate.

## 3. Several users

One gateway, with one key per person, kept as a hash with a name, a limit and a way to revoke it. Each user gets a share of the queue, so
that one cannot fill it. Conversations stay in each browser.

| Question | Answer |
|---|---|
| Who signs the tasks? | The gateway's account. Users have no chain account and no wallet |
| Who can read a conversation? | The user, **the gateway's operator and the provider**. Users must be told |
| How do users reach it without a public endpoint? | An SSH tunnel, or TLS on a private network, with the names it accepts listed. It stays on loopback by default |
| And someone who does not want to trust the operator? | They run their own gateway, with their own account and node. It works that way today |

**One technical limit to lift.** The gateway runs one request at a time, for two reasons: the model server has one slot, and one account
signs one transaction at a time. Several providers therefore need **one consumer account per provider**, each with its own queue.

### 3.1 Review of the preview

| Property | Finding |
|---|---|
| Consumer and provider are separate | Yes. The gateway never talks to a model server, and treats its provider as a stranger |
| Engine independence | Yes, in the gateway. llama.cpp appears only in the launcher, `start.mjs` |
| Receipts | Checked from the node's blocks, apart from `job_client` |
| Corrected in this review | A signed output that is not an answer is now a named failure. A transaction that cannot be read no longer stops the check |
| Tests | 24, run by CI in two required checks |
| To change for remote providers | It speaks to a provider on loopback only. `job_client` already takes an endpoint file |

## 4. What else is missing

| Capability | Today | Smallest addition |
|---|---|---|
| Choosing a provider | One, fixed | A static list. Keep those that `eligible()` accepts, then take the least busy, then the fastest measured. The check goes into `job_client`, not into a second copy in JavaScript |
| A provider fails | The request fails | P5: send a **new** task to another provider, and report both |
| GPU | Nothing tested. `accelerator_class` exists | The same design, with the GPU's device files opened for the model server only. Needs a machine |
| Model storage | One file, checked at each start | A directory named by SHA-256, filled by the operator. No automatic download |
| Capacity | Not reported | Free memory, VRAM and disk in the declaration, as claims. A provider offers only a model that is loaded |
| Streaming | The answer comes whole, after its receipt | A second version of the runner contract, and a provider route that only the task's submitter can read. Text is shown as **not yet verified**, then checked against the receipt. It comes last |
| Developer API | Models, chat, JSON schema, errors, bounds | Keys per user, then streaming. Tools and embeddings wait for a need |
| Settlement in MBO | **Nothing, and nothing proposed** | It would need, in order: metering both sides accept, a price agreed before the task, an RFC. After the v0.5 lock and the post-quantum decision |

**Why not faster?** On the private network, 11 to 16 seconds of each answer were not the model's: they are mostly two 5-second blocks, one
for the task and one for the receipt. Streaming hides part of it. Nothing here shortens it.

## 5. Recommended steps

Each is one pull request, approved on its own. Each can be undone by its configuration.

| # | Step | Done when | Touches the boundary |
|---|---|---|---|
| **1** | **Model socket:** two systemd units, the model account in `prepare`, the runner's socket form, the start-up checks | The harness passes every existing case, and refuses a socket with a wrong owner, mode or parent, one that nothing answers, and a runner that can still reach D-Bus when the private view is required | **Yes.** It adds checks and removes none |
| **2** | **Accepted consumers:** `allowed_submitters` | An unlisted account is refused before its input is stored | No |
| **3** | **Declaration and benchmark (P4):** signed declaration with an expiry, `job_client` check, three-job benchmark | A forged or expired declaration is refused. Declared and measured values are never shown alike | No |
| **4** | **Gateway:** named keys, provider list, one account per provider, choice and fallback | Two local providers serve two users. One is stopped, and requests still end with a verified answer | No |
| **5** | **First independent provider:** another person's Linux computer, over TLS, with steps 1 to 4 | A chat answer verified across two networks, with isolation on | No |

Steps 2 and 3 do not depend on step 1. **No one else's data goes through a provider before step 1 is done.** Streaming and GPU follow, each with
its own decision.

## 6. Unchanged

A1, A5 and A6 at 24 sources stay unresolved, and S4 is not accepted. Nothing here opens a public endpoint, issues or moves MBO, installs an
engine, or needs a purchase. Amendment 0007-A1 (#304), the storage schema, the v0.5 lock and post-quantum governance keep their order.

## 7. Decisions

| # | Question | Recommendation |
|---|---|---|
| 1 | Build step 1? | **Approved** (2026-12-16) |
| 2 | Require the private view, or only recommend it? | **Required** |
| 3 | Is a gateway whose operator can read conversations acceptable for the first users? | **Yes, for synthetic and non-sensitive text only, and they are told** |
| 4 | Which Linux computer is the first independent provider? | Open. The producer's server must not be one |

## Sources

- Landlock and Unix sockets, with kernel versions: [landlock(7)](https://manpages.debian.org/unstable/manpages/landlock.7.en.html)
- Socket permissions: [unix(7)](https://man7.org/linux/man-pages/man7/unix.7.html). Unit settings:
  [systemd.exec](https://www.freedesktop.org/software/systemd/man/latest/systemd.exec.html), and their effect measured in run 2
- Engines: [llama.cpp](https://github.com/ggml-org/llama.cpp/blob/620d2225cc436ab0b001e3200e590e3b286ef9ab/tools/server/server-http.cpp),
  [vLLM](https://github.com/vllm-project/vllm/blob/main/vllm/entrypoints/common/cli_args.py), [vLLM security](https://docs.vllm.ai/en/latest/usage/security.html)
- Verifying remote inference is an open research subject: [VeriLLM](https://arxiv.org/abs/2509.24257), [EigenAI](https://arxiv.org/abs/2602.00182)
