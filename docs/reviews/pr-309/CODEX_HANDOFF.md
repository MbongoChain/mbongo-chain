# Handoff: Technical Review of PR #309 by Codex

For the reviewer, an AI model that has not taken part in this work. Read this file first, then the code, and only
then the rest of the package.

| | |
|---|---|
| **Candidate** | `1d3b9d01299dff7167f98d135a538ba7fc454b19`, head of [#309](https://github.com/MbongoChain/mbongo-chain/pull/309) |
| **Baseline** | `b49a46187c5f210b2bd59db5c3717a393e90f8cc`. `dev` has moved on since, to `24485c6c`, with two test-only changes outside this code |
| **Package** | [`README.md`](README.md) beside this file |

## What this review is, and is not

- **It is a technical review,** asked for by the maintainer as additional evidence.
- **It is not the independent security review** that #309 needs before it merges. That one has to be made by a
  qualified person. Say nothing in your report that could be read as approving the merge.
- **The authors wrote the package.** Its conclusions are what you test, not what you start from.

## How to work

1. **Start from the code,** with no conclusion in mind:
   `git diff --full-index b49a4618 1d3b9d01`. The SHA-256 of that output is in the package.
2. Read the design and the rule it must meet: `docs/architecture/S3_AUTHENTICATED_FORWARDING_PROPOSAL.md`,
   sections 5, 7 and 8 (decision D-2, revised).
3. **Write down your own findings and your own threat model** before you open the package's sections 4 to 7.
4. Then compare with the package, and say where you disagree.
5. Run what you can. Section 2 of the package has the commands, and `run-controls.sh` the negative controls. Say what
   you ran, on what system, and what you did not run.

## What to look for

The maintainer's questions, which the package answers in its own way. Answer them in yours:

- Can anything reach admission without a trusted certificate **and** a place on the list? Look for differences
  between how a request is parsed for the method check and how it is processed.
- Can an admitted transaction be reported with a class that says nothing was admitted? The classes are in
  `crates/mbongo-network/src/rpc.rs`; the mapping is in `crates/mbongo-node/src/forwarder.rs`.
- Is any TLS setting weaker than the defaults of `rustls` 0.23.46? Is `Identity::verify_at` sound?
- After a follower is withdrawn, can it still have a transaction admitted, and for how long?
- What can an unauthenticated party do with a few addresses, or many? What can a listed follower do?
- Do the tests prove what their names say? Which important case has no test?
- Could a key, a certificate body or a transaction that is in no block reach a log or an error message?
- Does anything tie the TLS keys to a chain key, or add a cryptographic dependency of the chain?

**Out of scope:** consensus, storage, compute, and the SDK, unless this change reaches them. The fairness of the
listener under load is known and measured (SEC-01). A separate proposal addresses it, and you may comment on it.

## What to deliver

- The commit reviewed, the commands run, the system, and **what you did not look at**.
- Findings ordered by severity, each with a file and line, a concrete scenario, and how sure you are.
- Where you disagree with the package, and why.
- The properties you tried to break and could not, one line each.
- **A vulnerability goes to the maintainer privately,** through the repository's Security tab, not into the pull
  request.

## If the candidate changes

The review belongs to one commit. If #309 moves, the package is made again for the new commit. This is what each
part of the code invalidates:

| If this changes | Run again | Package sections to redo |
|---|---|---|
| `forward_listener.rs` | Listener tests, isolated test, controls C01, C02, C09, C10, C14, C17, C19 | 6, 7 (SEC-01 to SEC-03) |
| `forward_config.rs` | Configuration tests, controls C06 to C08, C15, C20 | 5, 7 (SEC-05) |
| `server.rs`, `forward_router` | Listener tests, controls C03 to C05, C19 | 3, 7 (SEC-02) |
| `forwarder.rs` | Forwarder and listener tests, the connection-break sweep, controls C11, C18, C21 | 7 (SEC-03, SEC-04) |
| `main.rs` | Flag tests, process tests, controls C12, C13 | 3, 4 |
| `backend.rs` admission | Backend tests, control C16 | 7 (SEC-03) |
| Logging anywhere | `tx_forwarding`, isolated test (T13), control C18 | 7 (SEC-04) |
| `Cargo.toml`, `Cargo.lock` | Advisories job, Rust 1.85 | 8 |
| Only `dev` moved, not the files above | The CI of the new merge | 1, 9 |

Every control patch is checked to apply before it runs. One that no longer applies is reported as invalid, and is
never counted as caught.
