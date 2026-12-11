# Security Review Package: Authenticated Forwarding (PR #309)

For a reviewer who did not take part in this work. It states what was built, what is claimed, how each
claim can be checked, and what is known to be weak.

| | |
|---|---|
| **Review candidate** | `1d3b9d01299dff7167f98d135a538ba7fc454b19` |
| **Baseline** | `dev` at `b49a46187c5f210b2bd59db5c3717a393e90f8cc` |
| **Pull request** | [#309](https://github.com/MbongoChain/mbongo-chain/pull/309), draft. **Not authorized for merge** |
| **Difference** | [`implementation.diff`](implementation.diff), SHA-256 `e93d7451ac2deee198d734dbe496d5db5e1c391b77077b8b4ce417191ca80b36` |
| **Prepared** | 2026-12-11, by the agent that wrote the code |

If the head of #309 is not the commit above, this package describes other code. Ask for a new one.

**Status of the review: none has been made by a person who is independent of this work.** Section 11 says
what was done and why it does not count.

## 1. What to decide

Whether #309 may merge into `dev`, for use in **isolated test networks on one machine**, and later on
separate private machines once S4 has been passed. It is not for a public network.

The questions that matter most:

1. Can anything reach the producer's admission without a trusted certificate **and** a place on the list?
2. Can a forwarded transaction that was admitted be reported as not admitted?
3. Is the limit of section 7 (SEC-01) acceptable, or must the proposal beside this file come first?
4. Is anything weaker than the defaults of `rustls`?

## 2. Reproduce

```bash
git clone https://github.com/MbongoChain/mbongo-chain && cd mbongo-chain
git checkout 1d3b9d01299dff7167f98d135a538ba7fc454b19
git diff --full-index b49a46187c5f210b2bd59db5c3717a393e90f8cc 1d3b9d01299dff7167f98d135a538ba7fc454b19 | sha256sum   # equals the value above

# Unit and process tests. Rust 1.94.0; Node is not needed.
cargo test --locked -p mbongo-network -p mbongo-node -p mbongo-api

# Isolated networks. Linux, root, and: iproute2 nftables tcpdump curl openssl
cargo test --locked -p mbongo-node --test forward_netns --no-run
sudo -E env "PATH=$PATH" cargo test --locked -p mbongo-node --test forward_netns -- \
  --ignored --exact isolated_networks --nocapture
```

The negative controls are in `controls/`, one patch each. From a clean checkout of the candidate:

```bash
bash <this directory>/run-controls.sh           # all of them
bash <this directory>/run-controls.sh C01 C19   # some of them
```

Each patch breaks one protection. The script applies it, runs the tests, requires at least one failure,
and removes it. `controls/expected.tsv` names the tests that failed when the authors ran them.

## 3. What was built

A follower hands a transaction to the block producer on another host. Design and alternatives:
[`S3_AUTHENTICATED_FORWARDING_PROPOSAL.md`](../../architecture/S3_AUTHENTICATED_FORWARDING_PROPOSAL.md),
accepted by the maintainer on 2026-12-11. What differs from it: section 14.2 of
`S3_TRANSACTION_SERVICE_DESIGN.md`, in the candidate.

```text
client ──RPC, loopback──> follower ══ TLS 1.3, two certificates ══> producer: forward listener
                             │                                        1. limits by source address
                             │                                        2. handshake: a trusted certificate
                             │                                        3. on the list?
                             │                                        4. the whole request, at most 64 KiB
                             │                                        5. one of two methods?
                             │                                        6. still on the list?
                             └── keeps no transaction                 7. ordinary admission
```

**The rule it has to meet** (decision D-2, revised on 2026-12-11):

> Transaction relay crosses machines only through the producer's forward listener: TLS 1.3 with a
> certificate on each side, an explicit list of authorized nodes held by the producer, and no method but
> `submit_transaction` and `get_chain_info`. Plain HTTP stays limited to loopback. Holding a P2P identity,
> or a certificate that verifies, authorizes nothing by itself. No multi-host run before the acceptance
> tests of `S3_AUTHENTICATED_FORWARDING_PROPOSAL.md` section 9 pass in isolated networks.

| File | Role |
|---|---|
| `crates/mbongo-node/src/forward_config.rs` | The two files, certificates, TLS configuration |
| `crates/mbongo-node/src/forward_listener.rs` | Limits, handshake, list, life of a connection |
| `crates/mbongo-network/src/server.rs` (`forward_router`, `handle_forward`) | Two methods, last check of the list |
| `crates/mbongo-node/src/forwarder.rs` | The follower's side, and the class of each failure |
| `crates/mbongo-node/src/main.rs` | Flags, order of start, the rule on `--rpc-host` |
| `crates/mbongo-node/src/backend.rs` | **One change to admission:** the stored transaction is looked up again once the writer is held |

## 4. Trust model

**Two steps, never merged into one.** *Authentication:* `rustls` verifies the client's certificate against the
anchors in `client_anchors`, with its standard verifier. *Authorization:* the SHA-256 of that certificate has
to be in `followers`. A certificate that verifies and is not listed gets HTTP 403 and `not_authorized`. One of
the tests uses a certificate that a *listed* follower made with its own key, which the anchors accept: it is
refused.

**The follower** trusts only the anchors in its own file, and checks the host name. Then it asks for the
`chain_id` before the first transaction.

**Who can do what:**

| Holder of | Can | Cannot |
|---|---|---|
| Nothing | Open connections, within the limits | Reach any method |
| A trusted certificate, not listed | Pass the handshake, and hold a connection for 5 s | Reach any method |
| A listed follower's key | Submit signed transactions, and ask which chain it is | Produce a block, sign for an account, read the producer's keys, call another method |
| The producer's TLS key | Pose as the producer to followers until each one removes the certificate. **Expiry does not stop this** | Forge a transaction or a block |
| Write access to `listener.json` | Decide who may forward | |

## 5. TLS configuration

| Setting | Value | Where |
|---|---|---|
| Versions | TLS 1.3 only, both sides | `forward_config.rs`, `with_protocol_versions` |
| Provider | `ring`, the defaults of `rustls` 0.23.46 for suites and groups | `ring::default_provider()` |
| Client certificate | Mandatory. `WebPkiClientVerifier`, no custom verifier anywhere | `ListenerConfig::from_file` |
| Server certificate | Standard verification of chain, dates, use and name | `with_root_certificates` |
| Early data | Off: `max_early_data_size = 0`, `enable_early_data = false` | Both |
| Resumption | Off: no tickets, `NoServerSessionStorage`, `Resumption::disabled()` | Both |
| Revocation lists, OCSP | None. The list is the only mechanism | Documented |
| HTTP | HTTP/1.1, one request per connection, `keep_alive(false)`. No redirect, proxy or pool on the client | `forward_listener.rs`, `forwarder.rs` |

`Identity::verify_at` deserves attention. At start, a node checks **its own** certificate with the standard
verifier, and takes `UnknownIssuer`, `BadSignature` and the name errors as success. The reason: `webpki`
checks dates and use before it looks for an issuer, and the node may not hold its issuer. It is never applied
to a peer.

## 6. Life of a connection

| Step | Limit | What the follower can conclude if it stops here |
|---|---|---|
| TCP accept, rate of new connections | 64 per second per source after 128. 256 per second in all after 512 | Not sent |
| Open connections | 48 per source, 128 in all | Not sent |
| Handshake | 5 s | Not sent, or unknown: in TLS 1.3 a client finishes before the server has judged its certificate |
| List read | 5 s. A list that cannot be read accepts no one | Not authorized |
| Request | 64 KiB. Headers within 5 s | Unknown |
| List read again, then admission | 40 connections per follower | Its answer, or unknown if the answer is lost |
| Whole exchange | 15 s. 5 s for a refused node | Unknown |

A *source* is an IPv4 address or an IPv6 /64 network. Largest memory held for connections: 128 times the
request limit and the TLS and HTTP buffers, some 15 MB **[calculated, not measured]**.

## 7. Answers to the maintainer's questions

### SEC-01: exhaustion from several sources. **Confirmed. Bounded, and not solved**

Measured in CI on Linux, with each source holding every connection it can, and sending nothing:

| Hostile sources | Forwarded | Refused, as `not_delivered` | Blocks in 11 s | Producer CPU |
|---|---|---|---|---|
| 1 | 40 of 40 | 0 | 11 | 0.11 cores |
| 2 | 40 of 40 | 0 | 11 | 0.13 cores |
| **3** | **8 of 42** | 34 | 11 | 0.09 cores |
| **6** | **0 of 42** | 42 | 11 | 0.17 cores |

- **The cause is arithmetic:** three times 48 is more than 128. Four sources can also spend the common rate
  of new connections without holding any.
- **It is cheap for an attacker:** idle TCP connections, about 30 new ones per second.
- **What holds:** total resources stay bounded, blocks go on, every refusal is told as what it is, and
  forwarding is back at once when the attack ends.
- **What it needs:** source addresses that the firewall lets through. The runbook tells operators to let in
  the followers only. Then the attacker is a compromised allowed machine.
- **The P2P Resource Guard cannot be reused.** It observes streams of authenticated libp2p connections, and by
  design has no way to refuse (`resource_guard.rs`, `GuardMode::ObserveOnly`). Its later studies, which are not
  merged, use one idea that fits: a reserve for known peers.
- **Reused already:** the P2P layer's `RateLimiter`.

**Proposed, not implemented:** [`FAIRNESS_PROPOSAL.md`](FAIRNESS_PROPOSAL.md). It keeps the same totals, and
needs the maintainer's decision, because it changes how the listener shares them.

### SEC-02: withdrawal. **One gap found, and closed**

Before, the list was read when a connection was accepted, and a node withdrawn after that could still send
its one request, for up to 15 s. The list is now read again when the request is complete.

| Case | Result | Test |
|---|---|---|
| A connection already open when the node is withdrawn | Refused, nothing admitted | `an_open_connection_does_not_outlive_the_withdrawal` |
| A new connection | Refused | `the_list_is_read_for_each_connection` |
| Withdrawn while six senders submit without pause | Nothing admitted 200 ms after the change | `nothing_is_admitted_after_a_withdrawal_under_load` |
| List unreadable, empty or missing | No one accepted | Both of the first two |
| Session resumption | Never: three full handshakes, no ticket | `a_session_is_never_resumed` |
| Certificate that expires on an open connection | That connection may carry its one request, for 20 s at most. The next is refused | `a_certificate_that_expires_on_an_open_connection_is_refused_at_the_next` |
| Second request on a connection | Not read | `a_second_request_on_a_connection_is_not_served` |

**Guarantee:** a request that is not complete when the list changes is refused. One that had passed the last
check goes on, a matter of milliseconds. What was admitted before stays. Changing anchors or certificates
needs a restart.

### SEC-03: failure classes. **No false "not delivered" found**

`not_delivered`, `not_authorized`, `rejected`, `invalid`, `no_route`, `misrouted` and `producer_error` say that
nothing was admitted. `outcome_unknown` and `bad_response` say that nobody can tell.

| Case | Result | Test |
|---|---|---|
| The connection breaks at 72 points of a submission, going up and coming down | Never reported as not delivered when admission had seen it. 17 not delivered, 17 unknown of which 6 had been admitted, 38 accepted | `wherever_the_connection_breaks_no_admission_is_denied` |
| Answer lost after admission | Unknown, then one inclusion when sent again | `an_answer_lost_after_admission_…`, and T8 of the isolated run with a firewall rule |
| The producer dies after admission | Unknown. Sent again after its restart: one inclusion | `a_producer_that_dies_after_admission_leaves_an_unknown_outcome` |
| Sent again while its own block is being committed | Included, and not refused | `a_resend_that_waits_for_its_own_block_is_told_that_it_is_included` |
| The same transaction 20 times at once, from two followers | 20 equal answers, one inclusion | `one_transaction_sent_many_times_at_once_is_included_once` |
| Refused by the list | Not authorized, and admission saw nothing | `a_trusted_certificate_that_is_not_listed_is_not_authorized` |
| Certificate refused after the network check | Unknown once, then not delivered. Nothing admitted | `a_certificate_refused_after_the_check_…` |

**A limit of `rejected`:** it is about the attempt that got the answer. A client that had `outcome_unknown` before
keeps that doubt. The runbook and the status endpoint (#311) say so.

### SEC-04: logs. **No credential or uncommitted transaction found**

| Kind | Where it can appear | Judgement |
|---|---|---|
| Committed blocks and their transactions | One line of `mbongo-network/src/p2p.rs`, `debug` level: the blocks that a peer serves | Public data. Older than this change |
| TLS private keys | Nowhere. A malformed key file used to be printed in a startup error: fixed | Tested on every log of the process tests and of the isolated run |
| Transactions in no block | Nowhere in the runs made | Tested with four that were refused, with no exemption |
| Names, addresses, certificate fingerprints, TLS reasons | The listener's and the forwarder's warnings | Operational. Not secret |
| Volume | Each kind of refusal at most once every 10 s | Tested by reading, not by load |

The test's exemption is one line, matched by level, module and first words, and it applies only to
transactions that are in blocks. `only_the_synced_block_line_is_left_out` tests the match itself.

**Recorded apart, and not changed here:** at the `debug` level that line can be very large, since a frame of
16 MiB becomes some 77 MB of text **[calculated]**. A second point about what the node logs from peers was
given to the maintainer privately, as `SECURITY.md` asks. Neither belongs to this pull request.

### SEC-05: separation from the chain's keys. **Confirmed**

- The TLS keys are files named only by the two configuration files. No block, transaction, receipt, genesis or
  stored record refers to them, and no chain format names a TLS algorithm.
- A TLS key that is also the network's authority, or the node's P2P identity, is refused at start. **An account
  key cannot be recognised:** the runbook forbids it, and the node cannot check.
- The tests use ECDSA P-256 and Ed25519 certificates, pinned and issued, with no difference in the code.
- No primitive is written here. Nothing is quantum-resistant, and nothing claims to be. Section 10.1 of the
  proposal says what a change of algorithm would take, as the governance of 2026-12-11 requires.
- The existing provider interface signs its requests with a chain key. It is not changed, and is noted for
  the future workstream.

## 8. Dependencies

`mbongo-node` names four crates that its tree already held, at the same versions. `Cargo.lock` gains four
lines and **no crate or version**.

| Crate | Version | Used for | Features asked for |
|---|---|---|---|
| `rustls` | 0.23.46 | TLS on both sides | `ring`, `std` |
| `tokio-rustls` | 0.26.4 | The listener's sockets | `ring` |
| `hyper` | 1.8.1 | HTTP/1.1 on those sockets | `http1`, `server` |
| `hyper-util` | 0.1.18 | Adapters | `service`, `tokio` |

Beneath them: `rustls-webpki` 0.103.16, `rustls-pki-types` 1.13.2, `ring` 0.17.14. `reqwest` 0.12.26 gains one
feature, `rustls-tls-manual-roots`.

**The node serves TLS for the first time,** so advisories that were judged for a client have to be judged for
a server. In the repository's register of 52 open findings, none names the versions of `rustls`,
`tokio-rustls`, `hyper`, `rustls-webpki` 0.103.16 or `ring` 0.17 used here. Two are in crates on this path:

| Advisory | Crate | Here |
|---|---|---|
| RUSTSEC-2026-0007 | `bytes` 1.11.0, overflow in `BytesMut::reserve` | The listener bounds a request at 64 KiB and its buffer at 16 KiB. The ordinary RPC used the same crate before. **Not assessed further** |
| RUSTSEC-2026-0386 | `tokio` 1.48.0, `AsyncFd` | Not used by this code |

The absence of an advisory is not proof of safety.

## 9. Evidence so far

| What | Result |
|---|---|
| Pull request CI on the candidate | 14 jobs passed, the 6 required ones included. Two did not run: Devnet Convergence, which runs on push only, and SEV-SNP, which needs hardware |
| Network, node and API suites, Windows, on the candidate | 701 passed, 0 failed, 10 ignored |
| Isolated networks, Linux CI, on the candidate (run 48841497183) | Passed: T1 to T4, T8 to T10, T12 to T14, and the measurement of SEC-01 |
| T12, 180,152 connections in 20 s from one machine that may not forward | 31 of 31 transactions forwarded, 18 blocks, producer at 0.25 cores |
| T14, 2,507,356 packets captured on the forward port | No JSON-RPC readable. A marker sent in clear elsewhere was found, so the capture works |
| Devnet convergence, run locally on the candidate | Passed |
| Rust 1.85, clippy, replay, compute vertical, advisories | Passed, in the CI of the candidate |
| Negative controls, on the candidate | 21 of 21 caught |

`controls/` holds the 21 negative controls: the 18 that were reported with the first version, and 3
for what was added since.

## 10. Known limits

1. SEC-01, above.
2. Adding or replacing a certificate needs a restart of the producer, except behind a private authority.
3. A stolen producer key works until every follower has removed the certificate, whatever its date.
4. On Windows, the permissions of key files are not checked. On no system are those of `listener.json`.
5. Followers behind one source share its limits. On IPv6 a source is a /64 network.
6. `tcpdump` evidence shows that no JSON-RPC crossed in clear. It is not a proof about the cryptography.
7. The limits are constants, and were measured on one CI machine, in a debug build.

## 11. What the earlier reviews were, and were not

| When | Who | Counts as the required review? |
|---|---|---|
| During the work | The agent that wrote the code | No |
| After the first version | Another agent in the same work, reading the code only. It found no way around the checks, and nine smaller points | **No.** It is an AI-assisted check, not a person, and was arranged by the author |
| Required | A qualified person who did not take part | **Not arranged.** The repository has one collaborator, the maintainer. Nobody has been asked |

**Defects found and corrected on the way:**

| Defect | Where | Fixed by |
|---|---|---|
| A key file without line breaks was printed in the startup error | This change | A fixed text for every PEM error. Control C15 |
| A transaction sent again while its own block was committed was answered `rejected` | Older than this change | The stored transaction is looked up again. Control C16 |
| A withdrawn node could use a connection it had open, for up to 15 s | This change | The list is read again. Control C19 |
| One stranger could hide an important log line. Reading the list had no time limit | This change | One log limit for each kind, and a time limit |
| The planned limit of 16 handshakes could be held by one idle source | The proposal | Left out, for limits per source |

## 12. What only separate machines can show

Required in S4, and not done: T1, T2, T9 and T10 of the proposal on at least two physical or virtual hosts,
with clocks that differ, a real firewall, real names, and a machine that loses its network. Namespaces share
one kernel, one clock and one disk. That environment, and its cost, are not approved (decision 7).

## 13. For the report

Please name the commit you reviewed, what you ran, what you did not look at, and each finding with a scenario.
A vulnerability goes through GitHub's private reporting, as `.github/SECURITY.md` says, and not into the pull
request.
