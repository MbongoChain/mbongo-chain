# Handoff, Increment 1: SEC-01 on Top of #309

Read [`CODEX_HANDOFF.md`](CODEX_HANDOFF.md) first. Its rules hold here: start from the code, form your own view,
then compare.

| | |
|---|---|
| **This increment** | `9a1640461aa402515d0de00e48645b104f302fe2`, the head of the SEC-01 pull request (#316) |
| **On top of** | `1d3b9d01`, the #309 candidate that the first handoff covers |
| **Its own diff** | Also in [`sec01.diff`](sec01.diff), the same bytes. |
| **Command** | `git diff --full-index 1d3b9d01 9a1640461aa402515d0de00e48645b104f302fe2`, SHA-256 `7abf77ae92288f7064668f4a974cff3019d6a9bf186edb6fbcea5072e0cabaf4` |
| **Design** | `docs/architecture/S3_FORWARD_LISTENER_ADMISSION_PROPOSAL.md`, accepted on 2026-12-11, sections 5, 5.1 and 7 |

**The review that matters is of the two together.** If both merge, the release candidate is the combination, and the
final security review has to cover it, not each piece apart.

## What changed

| Area | Before | Now |
|---|---|---|
| Connections | One request each | Kept and reused. A follower sends 2 requests at once and keeps 2 idle: about 4, and the listener allows it 8 |
| Budgets | 128 in all, 48 per source | **48 pending, 4 per source; 80 established, 8 per certificate.** Never lent to each other |
| Pre-authentication times | 5 s for the handshake | 1 s for its first byte, 3 s for its end, counted from the accept |
| The list | Read from the file for each connection and request | Read every 250 ms by one task; each request and each connection is checked against what it read |
| Withdrawal | Next request refused | Once the change is read: idle connections close; a request already running may finish, within 15 s |
| A request too slow | The connection's 15 s | 15 s per request. Past that, the connection is dropped with **no answer** |
| Age | n/a | At 10 minutes, the next answer says `Connection: close` |

## Findings of the first review that this reopens

| First package, section | Why it is open again |
|---|---|
| 6, life of a connection | Rewritten: two budgets, a transition, idle and age limits |
| 7, SEC-01 | This is the answer to it. Its measurements are in the pull request |
| 7, SEC-02, withdrawal | The guarantee changed: the list is read every 250 ms rather than per request, and open connections are closed |
| 7, SEC-03, failure classes | Reused connections bring the race of HTTP keep-alive: a request crossing the closing of its connection. Decide for yourself how each close (idle, age, withdrawal, request time limit, network cut) can meet a request in flight, and what class the follower reports |
| 5, TLS | Unchanged settings, but the handshake now starts after a `peek` of one byte |
| Controls C02, C09, C10, C14 | Their patches no longer apply to this code. Replacements C2b, C10b, C14b and C22 are listed in #316; write your own if they miss the point |
| Controls C17, C19 | Caught on this code only after changes: C19 with a new test, C17 only when three safeguards are removed together |

**Not reopened:** the TLS configuration itself, authentication, the two methods, the header, the logging rules, and
the separation from chain keys.

## Where to look first

1. `forward_listener.rs`, `serve`: the transition from pending to established, and that every path gives its places
   back.
2. `server.rs`, `handle_forward`: the request time limit, and the `abort` that drops a connection without an answer.
3. `forwarder.rs`: the connection semaphore and the pool settings. Can a failure on a reused connection be reported
   as `not_delivered` when the request had left?
4. The `list` watch: can a listed follower be refused because a read was slow? Can a withdrawn one get through for
   more than 250 ms?

## What the implementer measured

The acceptance results, the first Linux run's three harness faults and the 36 negative controls are in the #316
description. **Read them after your own analysis, not before.** They are claims to check: the controls show that the
tests notice a rule's removal, not that the rules are the right ones, and the namespaces share one machine.

## What this review is not

It is not the independent human security review, which stays required before #309 or #316 can merge. The final
review must cover the combined release candidate that would ship: #309 and #316 together, on the `dev` they merge
into, not each piece apart.
