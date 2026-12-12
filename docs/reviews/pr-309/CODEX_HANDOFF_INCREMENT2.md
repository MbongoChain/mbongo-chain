# Handoff, Increment 2: the combined candidate

Read [`CODEX_HANDOFF.md`](CODEX_HANDOFF.md), then [`CODEX_HANDOFF_SEC01.md`](CODEX_HANDOFF_SEC01.md). Their rules hold:
start from the code, form your own view, then compare.

| | |
|---|---|
| **Candidate** | `4f249bd99304c0fe6f9905e767abd24c9cb39e7d`, head of #316 |
| **Authoritative baseline** | `dev` at `d29444ed8731aca2d7f922662e1d0c289a5f3183` |
| **What would ship** | [`combined.diff`](combined.diff): `git diff --full-index d29444ed 4f249bd9`, 52 files, SHA-256 `ec2bef707b9252cb647c5231eea20c11e89c03e1abbff4eb8646def5bcc22cfd`. It holds #309, SEC-01 and this increment together |
| **Since increment 1** | [`increment2.diff`](increment2.diff): `git diff --full-index 9a164046 4f249bd9`, without the five paths the `dev` merge brought (`crates/mbongo-compute/`, `crates/mbongo-node/tests/genesis_startup.rs`, `docs/INDEX.md`, the SEC-01 design, `docs/development/compute-conformance.md`). 8 files, SHA-256 `1f53febc57cc4575cf0b01ec99751c9d7209ec814c6e276721ae5be212aa24b4` |
| **Dev's paths** | The four of those five other than `docs/INDEX.md` have the same blobs at the candidate as at `d29444ed`. `docs/INDEX.md` gains #309's runbook row |
| **Dependencies** | No manifest or lock change since `1d3b9d01`. #309's own lock change makes four crates that were already in the lock direct dependencies |

**Review the candidate, not its pieces.** The final security review covers this SHA. A later change to #316
makes a new candidate, and earlier results then describe something else.

## What this increment changes

It answers the first review's findings MB-309-02, -03 and -04 on top of SEC-01. MB-309-01 is SEC-01 itself.

| Area | Change |
|---|---|
| Authorization per request | The list as last read, and the certificate's dates by the TLS clock (`forward_listener.rs`, `authorized`) |
| A request waiting for admission | Stopped when its node stops being authorized, and refused (`server.rs`, `withdrawn`). Admission itself is unchanged |
| The list | One reader task; a file over 1 MiB is refused; past 1 s without a completed read, no node is accepted |
| Windows | No code. The runbook gives the permissions to set and check, section 2.1 |

## Revalidate

Decide for yourself, from the code, whether each of these holds. The implementer's claims are listed so that
you can test them, not as a substitute:

1. **The admission boundary.** The claim: producer admission (`backend.rs`, `submit_transaction`) pauses
   only while waiting for its two locks, and runs without a pause after it holds them. Dropping its future
   therefore admits nothing, and answering `not_authorized` is true. Check every await point, and whether
   the router's `select!` can drop the future after admission.
2. **Expiry on an open connection,** with the handshake's time provider, and what a failed check logs.
3. **The stale-list rule:** fail closed, bounded work, recovery, and whether a slow but completing read can
   still let a withdrawn node in for longer than the poll interval and the read.
4. **Concurrent list changes,** and a file replaced while it is being read.
5. **The 1 MiB bound,** which applies to every configuration file read through `read_json`.
6. Everything in increment 1's list again, on this SHA: budgets, transitions, idle, age, request time limits,
   delivery classes on reused connections, one hop, follower non-retention, the TLS profile, no fallback.

## What was measured

Results are in the #316 description, bound to this SHA: CI, local suites, the acceptance experiments, and the
negative controls. **Read them after your own analysis.** The isolated networks share one machine; no
physical multi-host run exists.

## What this review is not

Not the independent human security review, which stays required before #309 or #316 can merge. Not an owner
merge authorization.
