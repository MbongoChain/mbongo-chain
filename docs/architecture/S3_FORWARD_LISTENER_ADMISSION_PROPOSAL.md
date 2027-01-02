# S3: Admission to the Forward Listener Under Hostile Load (SEC-01)

| | |
|---|---|
| **Status** | **ACCEPTED** by the maintainer on 2026-12-11: C, D and E, with the limits of section 5 and the rules of section 5.1. The implementation is its own pull request, stacked on #309 |
| **Date** | 2026-12-11, against `dev` `24485c6c` and the forwarding candidate `1d3b9d01` (#309) |
| **Answers** | SEC-01 of the security review of #309 |
| **Replaces** | `docs/reviews/pr-309/FAIRNESS_PROPOSAL.md` on the branch `review/pr-309-security-package`, which this goes further than |
| **Evidence labels** | **[code]** read in this repository, **[ext]** read in another project's source or documentation, at the version or URL named, **[measured]**, **[judgement]** |

**Recommendation:** three measures together. **Persistent authenticated connections** keep a working follower
out of the competition for handshakes. **A pending budget separate from the authenticated one, and much smaller
per source,** makes the handshake stage expensive to fill. **The firewall allow-list becomes a stated
requirement,** with a rule per source in front of the node. No limit in total is raised. **None of it ends
pre-authentication starvation:** section 6 says what is left.

## 1. The problem, measured

The listener has 128 connections in all and 48 per source address, for anyone who has opened TCP. A
connection holds its slot for up to 5 s before it has to show a certificate. **[code]**

| Hostile sources, each holding all it can | Forwarded | Blocks |
|---|---|---|
| 1 or 2 | 40 of 40 | unchanged |
| 3 | **8 of 42** | unchanged |
| 6 | **0 of 42** | unchanged |

**[measured]**, Linux namespaces in CI, run 48841497183 on `1d3b9d01`. Every refusal was reported as
`not_delivered`, which is true, and forwarding came back at once. **Blocks going on does not make this
acceptable:** forwarding is the service, and it stops.

**Why it happens:** two stages share one budget. Holding a pre-authentication slot costs an attacker an idle TCP
connection. A legitimate follower needs one of those same slots **for every transaction,** because each
connection carries one request (`keep_alive(false)`). **[code]**

## 2. What this repository already has

| Component | Where | What it gives here | What it cannot do |
|---|---|---|---|
| P2P resource guard | `mbongo-network/src/resource_guard.rs` | A way to count, and the idea of a reserve, from its unmerged studies | **Nothing for TLS.** It wraps the stream muxer of libp2p connections that are already authenticated, and by design cannot refuse (`GuardMode::ObserveOnly`) **[code]** |
| libp2p connection limits | `p2p.rs`, `limits.rs` | **The pattern to copy:** pending and established connections are limited apart (32 pending, 64 established, 8 per IP, 2 per peer) **[code]** | It is a libp2p behaviour, for libp2p connections. Not reusable as code |
| `RateLimiter` | `rate_limit.rs` | Token buckets per source and in all, with a bounded table. **Reused already**, and reusable for each stage | Rates only, not occupancy |
| `Slots` | `forward_listener.rs` | Counts per key with a limit, released on drop. Reusable for each budget | One budget per instance: the split is new |
| Per-request list check | `server.rs`, `forward_router` | Already reads the list before each admission. **It makes persistent connections revocable** | |
| `Notes` | `forwarder.rs` | Bounded logging per kind | No counters. The listener has no metrics |
| Isolated test | `tests/forward_netns.rs`, `flooder` | Namespaces, hostile sources, CPU of the producer, captured traffic | No latency percentiles or peak memory yet |
| OS backlog | `tokio::net::TcpListener::bind` | Accepts up to the system backlog before the application sees anything | Nothing per source. SYN cookies act only on half-open connections **[ext]** |
| Firewall | `AUTHENTICATED_FORWARDING.md` | Advised: let in the followers only | Not required, not checked, not tested |

## 3. What mature systems do

Read for this proposal; the sources are in section 9. **[ext]**

- **Nobody reserves room before authentication by cryptographic identity**, because there is none yet. Where room
  is kept for known peers before the handshake, it is by address: go-libp2p's allow-list (IP or CIDR, the peer
  id checked afterwards), Envoy filter chains matched on source prefix, Bitcoin Core's `-whitelist`, geth's
  `NetRestrict`.
- **Trusted peers are recognised only after the handshake** in CometBFT (unconditional peers), geth (trusted
  peers) and rust-libp2p (bypass by peer id). Their pending pool is shared, so they have the weakness measured
  here.
- **Pending and established are budgeted apart** in go-libp2p (a *transient* scope of 32 next to a system scope of
  64) and rust-libp2p, whose newest connection limits cap pending connections **per source**.
- **Per-source caps on pending connections are small:** 8 per IPv4 address in go-libp2p, and a cap per source in
  rust-libp2p 0.8, against 48 here.
- **Persistent peers** (CometBFT, geth static nodes) stay connected, so they do not compete again. Nothing found
  says how open connections are closed when such a peer is revoked.
- **Cookies and puzzles** (WireGuard, QUIC Retry, a TLS client-puzzle draft that expired) prove an address. They do
  nothing against a host that completes TCP and sits idle, which is the attack measured.
- **`rustls` has no limit of its own on handshakes:** it is left to the application.

## 4. The options

| | A. Budgets in all and per source | B. Reserve for known sources | C. Persistent authenticated connections | D. Separate pending budget, small per source | E. Firewall allow-list and per-source rules |
|---|---|---|---|---|---|
| **What** | Today's design | Part of the budget kept for addresses that recently carried an authorized request | A follower keeps a few connections open and sends many requests on each | Handshakes have their own small budget, with 2 to 4 per source and a 1 s wait for the ClientHello | Only followers' addresses reach the port, and `nftables` caps connections per source |
| **Guarantee** | Bounded in all | A follower whose address worked recently gets in whatever strangers do | A connected follower is not affected by handshake saturation at all | Filling the handshake stage takes many more sources | A host outside the list costs nothing |
| **Pre-authentication** | Shared | **By IP, not identity.** Anyone at that address, or behind that NAT, shares the reserve | Not used while connected. **Reconnection competes as today** | Still shared, only harder to fill | Handled before the node |
| **Reuse** | All of it | `Slots`, `RateLimiter` | `still_listed` per request, hyper keep-alive, the forwarder's client | `Slots`, `RateLimiter` | Runbook. `nftables` is already used by the containment job **[code]** |
| **In all** | 128 | 128, split | 128 | **128, split:** 48 pending and 80 authenticated | No node limit changes |
| **Fairness** | First come | Known before unknown | Per follower, by certificate | Per source, within the pending stage | Outside the node |
| **Revocation** | Per connection | Unchanged | **Needs work:** the list is checked per request already, and open connections must also be closed when it changes, and have a maximum age, so that an expired certificate cannot live on | Unchanged | Removing an address needs the firewall too |
| **CPU and memory** | Today's | Small table, 64 entries | Fewer handshakes: less CPU. Some idle connections per follower | None added | None in the node |
| **Operations** | None | None | None | None | **A firewall to keep in step with the list** |
| **Windows, Linux** | Both | Both | Both | Both | Linux `nftables` documented. Windows Firewall to be written |
| **Rust 1.85** | Yes | Yes | Yes, no new crate | Yes, no new crate | n/a |
| **What is left** | Section 1 | A hostile host at a known address. A first connection under attack | Reconnection under attack | Enough sources | A compromised allowed host |

**Classification also changes with C.** Today each request opens a connection, so a failure to connect proves that
nothing was sent. On a reused connection, a failure can come after the request left. Such a failure has to be
reported as `outcome_unknown`, never `not_delivered`, and the tests of SEC-03 have to be run again on that path.
`hyper` retries only requests that it knows were not sent, which keeps this correct, but it must be shown, not
assumed. **[judgement]**

## 5. Recommendation: C, D and E together

**C. Persistent connections.**
- A follower keeps **up to 4** connections to the producer, each carrying requests one after the other.
- Every request is checked against the list, which one task reads every 250 ms (section 5.1). A request from a
  node no longer listed is refused, and its connection is closed.
- **When the list file changes, every connection whose certificate is no longer on it is closed** within 1 s.
- A connection is idle **at most 60 s,** and is told to end at **10 minutes,** in its next answer; an idle one then ends
  at the idle limit. A new connection verifies the certificate again, so an expiry takes effect within 10 minutes
  and the idle limit. A changed anchor needs a restart.
- Classification as in section 4, proved again.

**D. A pending budget of its own.**
- **48 slots for connections that have not yet completed a handshake, 4 per source.** The ClientHello must arrive
  within 1 s, and the handshake end within 3 s.
- **80 slots for authenticated connections,** with 8 per follower certificate, counted by certificate and not by
  address.
- The rate limits per source and in all stay, with the same totals.

**E. The firewall becomes a requirement,** in the runbook and the release notes: only followers' addresses reach
the forward port, with a per-source connection cap in `nftables` as a second line. The node checks nothing of it,
and says so.

**B is not recommended now:** it adds a table and a policy, and an address is not an identity. With C, a follower
needs the pending stage only to reconnect. It can be added later if measurements show that reconnection under
attack matters.

**What this does not do:** it does not authenticate before the handshake, and it does not stop a hostile host that
the firewall lets in and that has 12 or more source addresses from holding every pending slot.

### 5.1 Resource accounting, as accepted

Asked for by the maintainer before this document merges.

| Question | Answer |
|---|---|
| **Partitioned or shared?** | **Strictly partitioned.** 48 places before authorization and 80 after, never lent to each other. 128 in all, as before |
| **What counts as which** | *Pending:* from the TCP accept until the certificate is found on the list. *Established:* from then until the connection ends. A connection that is refused, by the handshake, by the list, or because its follower's places are full, stays *pending* until it ends, at most `handshake` (3 s) |
| **The transition** | The established places, one in all and one for the certificate, are taken **first**. Only then is the pending place given back. A connection that moves therefore holds both for an instant, and is counted twice, never zero times. So the connections open can never exceed 48 + 80 |
| **Concurrency** | Each count is one integer behind a lock, checked and changed in one step. A place is given back when its holder is dropped, whatever ends the connection: an answer, an error, a time limit, a panic or a cancellation |
| **Established connections ended** | At idle (60 s, with the follower's own limit at 30 s so that it closes first). At age (10 minutes): its next answer says `Connection: close`, so no request crosses the closing. On withdrawal: at once, within the list's read interval (250 ms), a request in progress being finished within 15 s. A request that takes more than 15 s is cut, and its outcome is unknown |
| **Idle connections** | Held by followers, at most 4 each. Each costs an established place and its buffers until one of the two idle limits ends it |
| **Revocation** | The list file is read every 250 ms by one task. Every request is checked against what it read, and every connection whose certificate is gone is closed. An unreadable list removes everyone. Certificates and anchors are still read at start only: a changed anchor needs a restart, and an expired certificate is refused at the next connection, so within 10 minutes and the idle limit |
| **Monopoly by one follower** | 8 established places for one certificate, of 80. A follower opens 4, and the rest is room for those that are closing. Before authorization, 4 places for one source address, of 48 |

**Followers behind one address share its 4 pending places.** Two of them that connect at the same instant can be refused for a moment, as `not_delivered`, and succeed on the next attempt. Operators who place followers behind one address should know it.

### 5.2 Pacing refusals: a prototype, not accepted (#359)

Added on 2026-12-25 for the maintainer's decision. It is not part of what was accepted on 2026-12-11.

The rate limits bound the connections that are let in. Nothing bounded the ones refused, and refusing is where the
producer's CPU goes under a flood: 84 to 88 % of the samples at 24 sources are in the accept loop **[measured]**,
[#359](https://github.com/MbongoChain/mbongo-chain/issues/359).

| Question | Answer |
|---|---|
| **Where the limit acts** | In the accept loop, after `accept`, when the rate or the pending places refuse a connection |
| **What it saves on that connection** | **Nothing.** The kernel has done the TCP handshake, and the listener has accepted, registered and must close it |
| **What it saves after it** | After 32 refusals the loop stops accepting for 5 ms. The connections that follow stay in the kernel's queue: no `accept4`, no `epoll_ctl`, no `close`. A host that opens again only when it is closed also comes back less often. Once the queue is full (`net.core.somaxconn`, 4,096 on current Linux), the kernel drops the rest |
| **The bound** | At most 6,400 refusals a second, whatever arrives |
| **What it does not touch** | Open connections, admission, the list and its 250 ms reading. No limit in total or per source is raised |
| **What it can cost** | A follower that connects during a flood waits in the same queue, about a second when it is full, of the 2 s that it allows for a connection. A host that opens connections without waiting for their end fills that queue at a lower rate than before |

A rule per source in the firewall (measure E) is still what stops a flood before it reaches the producer's process.

## 6. How a legitimate follower gets through when the pending stage is full

1. **It is usually not asking.** A connected follower uses its open connections (C). Handshake saturation does not
   touch them.
2. **To reconnect,** after a restart of either side, a broken network or the 10-minute age, it needs a pending
   slot. With D, holding all 48 takes 12 sources, against 3 today, and each holds a slot for 1 s at most before it
   must have sent a ClientHello, and 3 s at most in all.
3. **With E,** sources outside the follower list never reach the node.
4. **If all of that fails,** the follower is refused before its handshake, knows that nothing was sent, and tries
   again with backoff. Blocks go on. That is the residual risk, which the maintainer would accept or not.

## 7. Validation

The isolated test gains a scenario table. Each runs for 60 s after a warm-up, three times, on the CI runner. Release
build.

| # | Scenario |
|---|---|
| V1 | Normal traffic: 2 followers, 10 transactions per second each |
| V2 to V4 | 1, 3 and 6 hostile sources holding idle connections |
| V5 | 12, 24 and 64 hostile sources, the last inside the firewall's allow-list on purpose |
| V6 | Slow TLS: hostile clients send their ClientHello one byte a second, or stop after it |
| V7 | A follower restarts during V4 and V5, and must reconnect |
| V8 | Connected followers during V5 |
| V9 | A follower removed from the list during V1 and V4 |
| V10 | A compute job flow on the producer during V4, as in the compute vertical |
| V11 | Recovery: the attack stops |

**Recorded each time:** transactions sent and admitted, latency p50, p95 and p99 from submission to admission, block
interval, peak resident memory and CPU of the producer, connection counts per stage, and refusals by reason.

### 7.1 The measurement, fixed before it is run

| | |
|---|---|
| **Where** | The CI job "Mbongo Forwarding, isolated networks (Linux)", on GitHub's `ubuntu-24.04` runner, in network namespaces on one machine. Not separate hosts |
| **Build** | The node and the test in release mode |
| **Traffic of a follower** | One transfer every 100 ms, sent through the follower's own RPC, one after another, each waiting for its answer |
| **Window** | 10 s of warm-up, not counted, then **60 s** measured |
| **Sample** | About 600 submissions per scenario. A scenario with fewer than 500 is reported as inconclusive, not as passed |
| **Denominator** | Submissions **started** in the window. Every answer that is not a hash counts as a failure, whatever its class |
| **Latency** | From sending to the follower's RPC to its answer, measured by `curl` in the follower's namespace. The 99th percentile is the nearest rank |
| **Hostile sources** | Addresses of one namespace, each opening as many connections as it can and sending nothing, opening again when closed |
| **Memory and CPU** | Of the producer process, from `/proc`: the peak resident size (`VmHWM`) and the CPU time over the window |
| **Runs** | One per scenario in each CI run. The criteria are judged on that run, and a failure is reported as it is |

The thresholds of section 7 are not changed after results are seen without the maintainer's approval.

**What the first implementation measures,** and what it reports as not measured: V1 to V9 and V11 are run. **V10, a
compute flow during an attack, is not:** it needs a provider in the namespaces, which is separate work. **A1's
comparison with today** needs a run of the code before this change on the same machine, and is reported as not
measured unless it is made.

### 7.2 Measured separately, at the maintainer's request

1. A connected follower's availability under saturation (V8).
2. A follower that reconnects under saturation (V7).
3. A follower that **starts** under saturation.
4. What an authorized but hostile follower can take: at most its 8 established places, and the producer's admission at
   its rate.
5. Followers that hold idle connections: 4 each, ended by the idle limits.
6. Recovery after the attack (V11).

A follower that cannot connect while the pending stage is saturated is reported as a residual limit, with its numbers.

**Acceptance criteria, proposed before any implementation:**

| | Criterion |
|---|---|
| A1 | V1: at least 99.9 % admitted, p99 under 250 ms, no worse than today by more than 10 % |
| A2 | V2 to V5 with up to 24 sources: a **connected** follower has at least 99 % admitted, p99 under 1 s |
| A3 | V7: a follower reconnects within 10 s with up to 6 hostile sources, without the firewall rule. With it, at any number |
| A4 | V6: no pending slot is held more than 3 s |
| A5 | V9: no request from the removed follower is admitted more than 1 s after the list changes, and its connections are closed within 1 s |
| A6 | Always: block interval within 10 % of normal, producer CPU under 1 core above V1, peak memory under 64 MiB above V1 |
| A7 | V10: the compute flow completes, with its time within 20 % of normal |
| A8 | V11: everything back to V1 within 5 s |
| A9 | No limit in total is higher than today's: 128 connections, the same rates |
| A10 | The 21 controls of the review package still catch, plus one for each new rule: closing on withdrawal, the maximum age, the pending budget, the per-certificate budget, and classification on a reused connection |

**Where the criteria are not met,** the result is reported as it is, and the limit is not raised to meet them.

## 8. Decisions for the maintainer

| # | Decision | Recommended |
|---|---|---|
| 1 | The architecture: C, D and E | Yes |
| 2 | The acceptance criteria of section 7 | Yes, or changed before implementation |
| 3 | Order | A pull request of its own **after #309 has been reviewed,** reviewed again itself, before S4 |
| 4 | Until then | The firewall allow-list is the protection, and the residual risk of section 6 is stated in the operator guide |
| 5 | If it is not done before S4 | A documented acceptance of the risk, as the maintainer asked |

## 9. Sources

Read on 2026-12-11. A page's absence of a claim is not taken as proof.

- Envoy overload manager, connection limits, listener filters and edge best practices: `envoyproxy.io/docs/envoy/latest/configuration/operations/overload_manager/overload_manager`, `…/listeners/network_filters/connection_limit_filter`, `…/api-v3/config/listener/v3/listener.proto`, `…/configuration/best_practices/edge`
- CometBFT v0.38.17: `config/config.go`, `node/setup.go`, `p2p/transport.go`, `p2p/switch.go`
- rust-libp2p connection limits 0.7 and 0.8: `docs.rs/libp2p-connection-limits`, `misc/connection-limits/src/lib.rs` and its changelog
- go-libp2p resource manager: `p2p/host/resource-manager/README.md`, `limit_defaults.go`, `conn_limiter.go`, `docs/allowlist.md`
- rustls `Acceptor`, and the rustls performance report of 2026-03-07 (`rustls.dev/perf`)
- nginx stream modules, HAProxy 3.2 configuration manual, Linux `ip-sysctl` documentation, nftables wiki on meters
- go-ethereum `p2p/server.go`, Bitcoin Core `src/node/eviction.cpp`, WireGuard protocol page, RFC 9000 §8, RFC 8446 §4.2.2
