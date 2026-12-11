# S3: Authenticated Transaction Forwarding Between Hosts

| | |
|---|---|
| **Status** | **ACCEPTED for the private MVP network** by the maintainer on 2026-12-11: decisions 1 to 6 of section 11, with the conditions there. Decision 7 is open. It is node architecture, and changes no protocol document |
| **Date** | 2026-12-11, against `dev` `a20193f1` |
| **Tracked in** | #207, under #209 |
| **Decides** | How a follower reaches a producer on another host, and the revision of decision D-2 of [`S1_IMPLEMENTATION_PLAN.md`](S1_IMPLEMENTATION_PLAN.md) §3a (section 8). Sections 1 to 7 are kept as they were proposed |
| **Evidence labels** | **[code]** read in this repository, **[ext]** read in another project's source or specification at the version named, **[probe]** measured in section 6, **[judgement]** an opinion |

**Recommendation, accepted:** Option B, mutual TLS 1.3 on a separate listener of the producer, which serves
two methods to an explicit list of nodes. It meets D-2 rather than replacing it, needs no RFC, and
adds no crate version to `Cargo.lock`.

## 1. The problem

Since #307 a follower sends the transactions it is given to the producer, or refuses them. It does
so only to a loopback address **[code]** (`forwarder.rs`, `loopback_rpc_url`), because:

- the producer's RPC has no authentication, accepts any origin, and serves `produce_block`
  **[code]** (`mbongo-network/src/server.rs`);
- D-2 forbids relay across machines before "the RPC authentication profile (a TLS proxy with
  mutual TLS or a token, and a method allow-list) exists".

So a private network is one machine today. Two things have to be true before that changes:

1. **The producer knows which node is calling**, and that this node may forward. The two are
   separate: proving an identity grants nothing by itself.
2. **The follower knows it reached the producer.** A transaction is signed, so nobody on the path
   can alter it. But an impostor that answers with the right hash makes a follower report an
   admission that never happened. Confidentiality matters little: transactions are public.

## 2. What exists, and what can be reused

| Component | State **[code]** | Reuse |
|---|---|---|
| `Forwarder`: one attempt, deadline, 32 in flight, 64 KiB answers, no redirect, no proxy, `chain_id` check, failure classes | Merged, #307 | **All of it.** Only its transport changes |
| `submit_forwarded_transaction`: one hop | Merged, #307 | Called by the new listener for every request, whatever the headers say |
| Producer admission | Merged | Unchanged |
| `ProviderClient::secure`: rustls, TLS 1.3 only, roots from one file, host name verified, HTTP/1.1 | Merged, P3-C1 | The client configuration, with a client certificate added |
| `provider-endpoint-v1`: strict JSON, unknown fields refused, anchors beside the file | Merged, P3-C1 | The pattern of both configuration files |
| `provider-nginx.conf.template`, network-namespace tests with nginx in CI | Merged, P3-C2, Linux | The isolated-network tests. The template, for operators who prefer a proxy |
| TLS test server and certificates built in the test | Merged, `provider_transport.rs` | The portable tests, on Windows and Linux |
| `load_node_key`: refuses a key file readable by others, on Unix | Merged | The same rule for the TLS key |
| `RateLimiter`, per source and in all | Merged, P2P only | Before the TLS handshake |
| P2P resource guard | Observes only (`GuardMode::ObserveOnly`) | **Not a control.** It refuses nothing, and it sees P2P streams only |
| P2P identity: Noise, `PeerId`, `--node-key-file`, pinned bootnodes | Merged | Option C |
| P2P peer allow-list (D-7) | **Does not exist.** Any node of the same chain may connect | Needed by Option C |
| Process tests with three nodes (`tx_forwarding.rs`) | Merged, one host | Extended |
| Two real hosts (P3-D) | Planned. **Environment and cost not approved** | Section 9 |

**Authenticated is not authorized.** Noise proves which `PeerId` a peer holds, and today that
gives it block sync and announcements. Nothing in the node gives a `PeerId` any other right, and
this proposal does not assume one.

**Dependencies.** `rustls` 0.23.46, `tokio-rustls` 0.26.4, `hyper` 1.8.1 and `hyper-util` 0.1.18
are in `Cargo.lock` and already built into `mbongo-node`, through `mbongo-compute`, `reqwest` and
`axum` (`cargo tree -p mbongo-node`). Each declares a minimum Rust of 1.71 or less. The advisory
register lists no finding on those versions. `rcgen` 0.11, which makes certificates in tests,
pulls in `ring` 0.16.20 with open findings, so it must not reach the node.

## 3. How others do it

Read on 2026-12-11. These are observations of one version each, not endorsements.

| System | What it does **[ext]** | Lesson here |
|---|---|---|
| **Ethereum**, execution-apis at `ea956d3f4e43` | The engine API must be on a port of its own, separate from the JSON-RPC API, and authenticated by an HS256 token with a 60-second clock window. The specification says that it does **not** stop someone who can read the traffic from reading it or replaying it ([authentication.md](https://github.com/ethereum/execution-apis/blob/ea956d3f4e433b6896d5d7b23fd0e6f96aef424c/src/engine/authentication.md)) | A separate listener with few methods. A token alone is not enough between hosts |
| **geth** v1.17.11 | The authenticated server has its own module list, body limit and batch limit ([node.go L432-L456](https://github.com/ethereum/go-ethereum/blob/v1.17.11/node/node.go#L432-L456)). Tokens older than 60 s are refused ([jwt_handler.go L27, L72-L76](https://github.com/ethereum/go-ethereum/blob/v1.17.11/node/jwt_handler.go#L27-L76)) | The same |
| **CometBFT** v0.40.1 | Transactions travel by gossip over authenticated P2P ([mempool/reactor.go L102-L110](https://github.com/cometbft/cometbft/blob/v0.40.1/mempool/reactor.go#L102-L110)). Callers of its secure channel must check the peer's key themselves, or be open to impersonation ([secret_connection.go L64-L66](https://github.com/cometbft/cometbft/blob/v0.40.1/p2p/conn/secret_connection.go#L64-L66)). The RPC server can use a TLS certificate, and the option names no client authentication ([config.go L422-L437](https://github.com/cometbft/cometbft/blob/v0.40.1/config/config.go#L422-L437)) | Authentication and authorization are separate steps, even in P2P |
| **Polkadot SDK** stable2611 | Transactions are gossiped, and bad ones cost a peer its reputation ([transactions/src/lib.rs L404-L450](https://github.com/paritytech/polkadot-sdk/blob/polkadot-stable2611/substrate/client/network/transactions/src/lib.rs#L404-L450)). RPC is local by default, and its help says to use a proxy that filters methods before exposing it ([rpc_params.rs L50-L59](https://github.com/paritytech/polkadot-sdk/blob/polkadot-stable2611/substrate/client/cli/src/params/rpc_params.rs#L50-L59)) | A method allow-list, not the whole RPC |
| **Agave** v4.5.0 | Forwards to the current leader over QUIC ([forwarding_stage.rs L1-L2](https://github.com/anza-xyz/agave/blob/v4.5.0/core/src/forwarding_stage.rs#L1-L2)). TLS carries the node's Ed25519 identity in a certificate that is valid in form only ([tls_certificates.rs L45-L49](https://github.com/anza-xyz/agave/blob/v4.5.0/tls-utils/src/tls_certificates.rs#L45-L49)), accepted by a custom verifier ([skip_client_verification.rs](https://github.com/anza-xyz/agave/blob/v4.5.0/tls-utils/src/skip_client_verification.rs)). Connections are then treated by stake | The closest case to this one: one hop to the producer, over mutual TLS. Its custom verifier and its tie to the node's chain key are what **not** to copy here |
| **rust-libp2p**, as locked here | `libp2p-noise` 0.44.0 calls itself experimental, with X25519 as its only key agreement ([docs](https://docs.rs/libp2p-noise/0.44.0/libp2p_noise/)). `request-response` 0.26.3 says that after a timeout or a closed connection, it is not known whether the request was processed ([OutboundFailure](https://docs.rs/libp2p-request-response/0.26.3/libp2p_request_response/enum.OutboundFailure.html)). An allow-list behaviour exists ([allow-block-list 0.3.0](https://docs.rs/libp2p-allow-block-list/0.3.0/libp2p_allow_block_list/)) | P2P would not remove the unknown outcome |
| **rustls** v0.23.46 | Client certificates are verified by `WebPkiClientVerifier`, which requires one unless told otherwise ([client_verifier.rs](https://github.com/rustls/rustls/blob/v/0.23.46/rustls/src/webpki/client_verifier.rs)). Early data is off by default ([server_conn.rs L355-L366](https://github.com/rustls/rustls/blob/v/0.23.46/rustls/src/server/server_conn.rs#L355-L366)) | No custom verifier, and no replay through early data |
| **Envoy** v1.40.2, **nginx** 1.31.11 | Both can require a client certificate. Envoy can also pin its hash ([tls.proto L109-L111](https://github.com/envoyproxy/envoy/blob/v1.40.2/api/envoy/extensions/transport_sockets/tls/v3/tls.proto#L109-L111), [common.proto L570](https://github.com/envoyproxy/envoy/blob/v1.40.2/api/envoy/extensions/transport_sockets/tls/v3/common.proto#L570)). nginx exposes the certificate's fingerprint ([ngx_http_ssl_module.c L176, L423](https://github.com/nginx/nginx/blob/release-1.31.11/src/http/modules/ngx_http_ssl_module.c#L423)) | Option D works with standard parts. Neither knows JSON-RPC methods without extra work |

Two families appear: gossip inside an authenticated P2P network, and a separate authenticated
endpoint with few methods. Gossip serves networks with many producers. This MVP has one producer,
and excludes gossip.

## 4. Options

- **A. TLS and a scoped token.** The producer's listener has a server certificate. Each follower
  sends its own secret, or a short-lived token made from it.
- **B. Mutual TLS with explicit authorization.** Both sides present a certificate. The producer
  then checks the follower's certificate against a list. Built into the node.
- **C. The existing P2P transport.** A new chain-bound request-response protocol, accepted from
  listed `PeerId`s only.
- **D. Infrastructure.** nginx, Envoy, WireGuard or SSH between the hosts, and the node unchanged
  or nearly so.

| | A. Token | **B. Mutual TLS** | C. P2P | D. Infrastructure |
|---|---|---|---|---|
| Producer proven to the follower | Yes | Yes | Yes, with a pinned `PeerId` | Yes, if configured |
| Follower proven to the producer | By a secret it sends, which a deceived follower gives away. A signed token avoids that, and is a new scheme to design | By a key that never leaves it | By a key that never leaves it | Yes, but the node cannot tell: any local process reaches the backend |
| Authorization | A list in the node | A list in the node | A list in the node, to be built (D-7) | Outside the node |
| Method allow-list, as D-2 asks | New listener | New listener | By construction | **None with SSH or WireGuard.** nginx and Envoy would need a restricted listener behind them |
| Code reused | Forwarder, TLS client | Forwarder, TLS client, endpoint files, TLS tests | Identity and swarm. A new codec, service, queues and limits. The forwarder's HTTP part is not used | Forwarder, nginx template |
| New code, estimated **[judgement]** | About 450 lines, and 650 of tests | About 450, and 700 of tests | About 600, and 800 of tests | About 150, with a longer guide |
| Crate versions added to the lock | 0 | 0 | 0 | 0 |
| Governance | None beyond approval | None beyond approval | **An RFC.** A protocol string is a locked surface (`RFC_PROCESS.md`, #207), so at least 7 days | None for SSH only if D-2 is relaxed |
| Rust 1.85, Windows, Linux | Expected | **[probe]** 1.85 on Windows. Linux: the same TLS stack runs in CI | Same as P2P today | nginx: tested on Linux only here |
| What an operator handles | A certificate, and a secret per node | A certificate per node | One `PeerId` per node, no new port. **The simplest to operate** | Another program on each host |
| Rotation | Replace the secret on both sides | Add the new certificate, switch, remove the old one | A new `PeerId`, which also changes bootnode addresses | Depends on the tool |
| Revocation | Remove the entry | Remove the entry | Remove the entry, and close the connection | Edit and reload the proxy |
| Replay | Over TLS, not from the network | Not from the network. Early data stays off | Not from the network | Same as B |
| Failure classes kept | Yes | Yes, with the care of section 6 | Yes: the same unknown cases | Partly: a proxy adds its own errors (502, 504) |
| Pressure from strangers | Own port, refused at the token | Own port, refused at the handshake | **Shares the P2P port and limits:** strangers who fill the 64 incoming slots also stop forwarding | Own port, the proxy's limits |
| Post-quantum, section 10 | TLS libraries already offer hybrid key agreement | Same | Waits for libp2p, and an RFC | Same as B |
| Fit with many producers later | Weak | Workable: one entry per pair | **Best** | Weak |

### Why B

1. **It is what D-2 asked for.** Mutual TLS and a method allow-list, with the proxy moved into the
   node. D-2 is met, and not weakened.
2. **The producer itself knows who is calling.** With D, "authenticated" means "came from
   loopback", which any local process can claim.
3. **Nothing secret crosses the wire,** unlike A.
4. **It can start on approval.** C needs an accepted RFC first, and an allow-list that does not
   exist yet.
5. **Most of it exists:** the forwarder and its tests, the TLS client, the strict endpoint files.

**The case against B, stated plainly.** C is simpler to operate, with no certificates and no new
port, and it suits a network with several producers better. If the maintainer expects that soon, C
may be worth its RFC now. B does not block it: the forwarder's checks, classes and limits do not
depend on the transport, and only its `call` function and the listener would be replaced.

**D remains possible.** B speaks standard TLS 1.3 and HTTP/1.1, so an operator could put a proxy
on either side. That would be unsupported until it is tested.

## 5. Proposed design

```text
client ──RPC──> follower ══ TLS 1.3, both certificates ══> producer: forward listener
                  │                                            │ 1. handshake: trusted certificate
                  │                                            │ 2. certificate on the list?
                  │                                            │ 3. method: submit_transaction or get_chain_info
                  │                                            v
                  └── holds nothing                 submit_forwarded_transaction ──> admission, unchanged
```

**On the producer:** `--forward-listener <file>`, only with `--producer`.

```json
{
  "schema": "mbongo-forward-listener-v1",
  "listen": "10.0.0.1:9955",
  "certificate": "producer.pem",
  "key": "producer.key",
  "client_anchors": "followers.pem",
  "followers": [
    { "name": "follower-a", "certificate_sha256": "<64 hex characters>" }
  ]
}
```

**On a follower:** `--producer-endpoint <file>`, never together with `--producer-rpc-url`.

```json
{
  "schema": "mbongo-producer-endpoint-v1",
  "url": "https://producer.internal:9955",
  "trust_anchors": "producer.pem",
  "certificate": "follower-a.pem",
  "key": "follower-a.key"
}
```

| Rule | Detail |
|---|---|
| Separate listener | The existing RPC keeps its address and its behaviour. The new one never serves `produce_block`, a batch, or any method but the two |
| Two steps | The handshake proves the certificate. Then its SHA-256 must be on the list. The second check runs even when the first passed |
| Every request is a forwarded one | The listener calls `submit_forwarded_transaction` itself and reads no forwarding header, so a forged or missing header changes nothing |
| No loop | Only a producer opens the listener, and a producer does not forward |
| No fallback | One route, named at start. A bad file, a missing key or an empty list stops the node. Plain HTTP stays possible to loopback only |
| Certificates | Standard verification by `rustls`, with no custom verifier and no option to turn it off. TLS 1.3 only. Expiry is enforced |
| Keys | Their own files, refused on Unix if others can read them. **Never an account, authority or node key.** The algorithm is the operator's choice among those `rustls` accepts, and nothing on the chain refers to it |
| Two ways to trust | **Pinned (recommended for a few nodes):** each side holds the other's own certificate, with no authority to protect **[probe]**. **Private authority:** the same files, when there are many nodes |
| Making certificates | `openssl`, in the operator guide. The node does not generate them, because `rcgen` would bring open advisories into it |
| Revocation | The list is read again for each new connection, and an unreadable list refuses everyone. So removing a line takes effect at once, without stopping the producer. Changing certificates or anchors needs a restart |
| Limits | 128 connections, 32 per follower, 16 handshakes at once, 5 s for a handshake, one request per connection, 64 KiB per request, and the existing rate limiter per source address. **Values to be measured** |
| Logs | Follower name and fingerprint, and the class of a failure. Never a key, a certificate body or a transaction |

**One new failure class**, `not_authorized`: the producer knows the certificate, and does not accept
the node. The transaction was not admitted, and the operator has to act. The other nine keep their
meaning.

**Accidental exposure of the ordinary RPC** is a separate, existing risk: `--rpc-host 0.0.0.0` on a
producer opens `produce_block` to its network. The Docker devnet does that inside its own network,
publishing to loopback only. Proposal: outside `--dev`, a producer refuses a non-loopback
`--rpc-host`. This changes behaviour, so it is its own decision (section 11).

## 6. What the probe showed

A throwaway program outside this repository, with the `rustls`, `tokio-rustls`, `hyper`,
`hyper-util`, `axum` and `reqwest` versions of `Cargo.lock`, built with Rust 1.85.1 and run on Windows on loopback.
30 requests per case, at 600 and at 60,000 bytes.

| Case | What the client saw | Reached the handler |
|---|---|---|
| Listed certificate | Admitted, 60 of 60 | 60 |
| Trusted certificate, not on the list | HTTP 403, 60 of 60 | 0 |
| No certificate, expired, unknown authority, or a server certificate used as a client | **Never a connection failure.** A TLS alert in 192 of 240, and a lost connection in 48 | 0 |
| Server not trusted, or its name does not match | Connection failure, 120 of 120, before anything is sent | 0 |
| Pinned both ways, no authority | Admitted, 30 of 30. Another certificate with the same name: refused, 30 of 30 | 30, then 0 |

**Consequence.** In TLS 1.3 a client finishes its handshake before the server has judged its
certificate. A refusal then looks like a lost answer, which today's forwarder reports as
`outcome_unknown`. That would be safe but misleading. Two parts of the design avoid it:

- the `chain_id` check that #307 makes before the first transaction fails first, with no
  transaction sent, so the answer is `not_delivered`;
- authorization is decided above TLS, so removing a node from the list gives a clear 403.

What remains: a certificate that **expires** between the check and a later transaction can give one
`outcome_unknown`. The next attempt repeats the check and gives `not_delivered`.

**Not shown:** Linux, two hosts, load, or any node code.

## 7. Threats

| Threat | Mitigation | Residual risk | Validation |
|---|---|---|---|
| Unauthorized remote node | Handshake, then the list. Only two methods | It can still open connections until it is refused | T3, T4 |
| Compromised follower | It can do what a follower may: submit signed transactions. It cannot produce a block, sign for an account or read the producer's keys | It can flood admission within its limits, and lie to its own clients. **Not prevented** | T12, limits per follower |
| Stolen credential | Remove it from the list. Expiry bounds it | Usable until someone notices | T4, revocation without a restart |
| Expired credential | Refused in the handshake | An outage if nobody renews. The node warns at start within 30 days of expiry | T4 |
| Malicious RPC client of a follower | The follower's own checks. At most 32 forwards in flight | It can use up those 32. The follower's public RPC has no limit of its own today | Existing F7, F10 |
| Leak through logs | Names and fingerprints only. Errors cite a path, never content | Operators sharing key files | T13 |
| Forged forwarding header | Not read on this listener | None known | T5 |
| Forwarding loop | Only a producer listens, and it does not forward. The one-hop header stays on the ordinary RPC | None known | T6 |
| Replay, duplicate | TLS, with early data off. Nonces and duplicate rules of admission | A compromised follower can resend what it saw, which admission treats as the same transaction | Existing F4, T8 |
| Impostor producer | The follower trusts only the anchors in its file, and checks the name. Then `chain_id` | A stolen producer key, until it is replaced on each follower | T4 |
| Network cut after admission | `outcome_unknown`, and no automatic retry | The client has to look at the chain. The status endpoint (S3 PR 4) helps | T8 |
| Resource exhaustion | Limits and the rate limiter before the handshake. A firewall rule to known sources, in the guide | Handshakes cost CPU before authentication | T12, measured |
| Downgrade by configuration | Exclusive flags, TLS 1.3 only, loopback only for plain HTTP, no fallback | An operator can still choose the loopback route, with a tunnel, deliberately | T14 |
| Ordinary RPC exposed by accident | Loopback by default. The proposal of section 5 | Open until it is decided | T14 |

## 8. Revision of D-2

**Accepted by the maintainer on 2026-12-11,** on the condition that unauthenticated remote forwarding
stays prohibited. The former text is kept in the S1 plan.

> **D-2, revised.** Transaction relay crosses machines only through the producer's forward
> listener: TLS 1.3 with a certificate on each side, an explicit list of authorized nodes held by
> the producer, and no method but `submit_transaction` and `get_chain_info`. Plain HTTP stays
> limited to loopback. Holding a P2P identity, or a certificate that verifies, authorizes nothing by
> itself. No multi-host run before the acceptance tests of
> `S3_AUTHENTICATED_FORWARDING_PROPOSAL.md` section 9 pass in isolated networks.

## 9. Acceptance tests

**Where:** **U** in `cargo test`, on Windows and Linux. **N** on Linux in CI, with each node in its own
network namespace. **H** on separate machines. **N is not H:** one kernel, one clock and one disk
prove nothing about two machines.

| # | Shown | Where |
|---|---|---|
| T1 | Three nodes in separate networks run one chain, and the followers reach the producer only on the P2P and forward ports | N, then **H** |
| T2 | An authorized follower forwards, and the transaction is in one block on every node | U, N, **H** |
| T3 | A node with a trusted certificate that is not on the list is refused, and nothing is admitted | U, N |
| T4 | Refused: no certificate, expired, not yet valid, unknown authority, wrong use, wrong producer name, wrong producer, TLS 1.2. Removed from the list: refused on the next connection. Each with its own class, and zero requests at admission | U |
| T5 | A request with, without, or with a forged forwarding header gives the same result | U |
| T6 | A node that is not the producer refuses to open the listener, and a wrong address gives `misrouted` after one hop | U, N |
| T7 | A follower holds nothing after each failure | U |
| T8 | A connection cut after the request gives `outcome_unknown`, and sending it again gives one inclusion. The same for a `ComputeTask` and an `AnchorReceipt`, which give `already_included` (F4b) | U, N |
| T9 | One tip and one `state_root` on every node at the end | N, **H** |
| T10 | Forwarding works again after a restart of the producer, and of a follower | U, N, **H** |
| T11 | `compute_vertical`, the provider harness and the conformance suites pass unchanged | CI |
| T12 | The P2P limits and guard tests pass unchanged. A flood of unauthenticated connections to the new port does not stop block production or an authorized follower | CI, N |
| T13 | No key, certificate body or transaction in the output of any test above | U, N |
| T14 | Every bad configuration stops the node. No run ever sends a transaction over plain HTTP off loopback | U, N |
| T15 | Rust 1.85, Windows and Linux, no crate version added to the lock | CI |

**Separate machines are needed** for T1, T2, T9 and T10 to mean "several hosts": clocks that
differ, a real firewall, real names, a machine that sleeps or loses its network. That environment is
P3-D's, and its cost is not approved. Without it, the release says "tested in isolated networks on
one machine".

## 10. Boundaries

**Not changed:** consensus, transaction and block encoding, hashes, signatures, storage, tasks and
receipts, the producer's admission and its order, the one-hop rule, and the rule that a follower
holds nothing. No cryptographic primitive is written here.

**Post-quantum.** Nothing here is quantum-resistant, and nothing here settles the chain's future
cryptography. Section 10.1 states what this design uses and how each part could be replaced.

**Migration.** Nothing to migrate: new flags, no stored data. A node started without them behaves as
it does after #307.

**Rollback.** Remove the flags, and the route is loopback or none. Reverting the pull request
restores #307.

### 10.1 Cryptographic agility

Required by the maintainer's direction of 2026-12-11 for every remaining MVP architecture proposal.
It authorizes no post-quantum implementation.

**Two different things are protected.** Confusing them is the main risk.

| | Transport (this proposal) | Transactions, blocks, receipts (unchanged) |
|---|---|---|
| Protects | Which node may forward, and that the producer is the real one | Who authorized a transfer, a block or a receipt |
| For how long | One connection | As long as the chain is kept |
| If its algorithm breaks | An attacker could pose as a node until certificates are replaced. **It still cannot forge a transaction** | Transactions and history can be forged |
| Who can change it | The operators of both nodes | An accepted RFC, and every node |
| Where it is tracked | Here | #248 |

**What the design uses.** With the `ring` provider of `rustls` 0.23.46, as locked **[code]**:

| Use | Algorithms | New or reused | Broken by a large quantum computer? |
|---|---|---|---|
| Key agreement | X25519, P-256, P-384 | Reused, as in P3-C | Yes. Recorded traffic could be read later. It holds public transactions |
| Certificates and handshake signatures | ECDSA P-256 or P-384, Ed25519, RSA | **New use:** client certificates | Yes, but only by an attack made at that time |
| Record protection | AES-GCM or ChaCha20-Poly1305 | Reused | No known practical break |
| Certificate list | SHA-256 | New | No known practical break |
| Transaction and receipt checks on the follower | Ed25519, BLAKE3 | Reused from the chain, unchanged | Ed25519 yes: a chain matter |

No primitive is written here, and none is chosen that the chain would then depend on.

**Independence.** The TLS keys are files of their own. No account, authority, receipt or node key is
accepted in their place, and no chain record names them. This differs on purpose from the provider
interface, whose requests are signed with the client's chain key (`provider/auth.rs`) **[code]**: that
coupling exists today, is not changed here, and belongs in the inventory of the future workstream.

**Replacing an algorithm.**

| To replace | What it takes | What stays |
|---|---|---|
| A certificate's algorithm | New certificates on both nodes, in an overlap: add, switch, remove. No protocol change | Files, list, listener, code |
| Key agreement, to a hybrid one | The `aws-lc-rs` provider of the same `rustls`, which lists `X25519MLKEM768` **[code]** | The same |
| Certificates, to ML-DSA | The same provider lists ML-DSA-44, -65 and -87, with the code points of an **IETF draft** **[code]**. Tools that make such certificates, on both sides | The same |
| TLS itself | A new transport in the forwarder | Checks, classes, limits, admission |

So a move would change a library setting, a dependency and the operators' certificates. It would not
change a format of this project. **None of it has been tried.**

**What could get in the way.**

1. **A new dependency.** `aws-lc-rs` is not in `Cargo.lock`, and it builds C and assembly. Rust 1.85,
   Windows and the advisory check would each need evidence.
2. **An unfinished standard.** ML-DSA in TLS follows a draft, so its code points can change.
3. **Handshake size.** With ML-DSA-65 on both sides and the hybrid key agreement, about 19 KB for each
   connection, from the published sizes. The design opens one connection per transaction. Fine for a
   test network, and to be measured before anything larger.
4. **The 64 KiB request limit.** A transaction signed with the largest SLH-DSA parameter set carries
   49,856 bytes of signature, about 100 KB as hexadecimal. The limit must stay a named constant with
   a test, and not become part of a format.
5. **The digest is named in the file** (`certificate_sha256`). Another digest is a new field and a new
   schema version.

**Compared with the other options.** A and D use the same TLS, so they share this path. C would tie
the route to libp2p's identity keys and to an X25519-only handshake, both changeable only with libp2p
and an RFC. This supports B, and did not decide it.

**The chain's own blockers** are outside this proposal, and are listed so that nobody assumes B
addresses them: an address is the raw 32-byte public key, a signature is a fixed 64-byte field,
the transaction hash covers the signature, the genesis names its authority by its Ed25519 key, and
the protocol has no activation height. See #248.

**References,** read on 2026-12-11:

- NIST: ML-KEM (FIPS 203), ML-DSA (FIPS 204) and SLH-DSA (FIPS 205) are final since August 2024.
  Falcon and HQC are still being standardized. NIST intends to remove quantum-vulnerable algorithms
  from its standards by 2035, and earlier for high-risk systems
  ([project page](https://csrc.nist.gov/projects/post-quantum-cryptography), updated 2026-12-10;
  [IR 8547](https://csrc.nist.gov/pubs/ir/8547/final), final since October 2026).
- Industry: a letter of 2026-12-09 announced with 83 organizations
  ([Blockchain Association](https://theblockchainassociation.org/posts/digital-asset-organizations-commit-to-post-quantum-security-in-joint-industry-letter)),
  and a statement of 2026-12-11 listing 21
  ([Trust Wallet](https://trustwallet.com/blog/company/joint-post-quantum-readiness-statement)). Both
  express intent. **Neither page names an algorithm or a date,** so they are context here, and not a
  requirement. They create no commitment for MbongoChain. The letter's full list was not read.

## 11. Decisions for the maintainer

Decided by the maintainer on 2026-12-11.

| # | Decision | Recommended | Outcome |
|---|---|---|---|
| 1 | The option | **B** | **Approved** |
| 2 | Accept the revised D-2 of section 8 | Yes, with 1 | **Approved,** provided unauthenticated remote forwarding stays prohibited |
| 3 | Trust model for the MVP | Pinned certificates, with a private authority possible | **Approved for the private MVP network.** Exchanging certificates directly is an operational mechanism of the MVP, and not the trust architecture of a future public network |
| 4 | Add the failure class `not_authorized` | Yes | **Approved** |
| 5 | Outside `--dev`, a producer refuses a non-loopback `--rpc-host` | Yes, in the same pull request | **Approved** |
| 6 | New direct dependencies of `mbongo-node`: `rustls`, `tokio-rustls`, `hyper`, `hyper-util`, at the locked versions | Yes | **Approved** |
| 7 | Evidence for several hosts: approve two machines, or release with the limit stated | Decide before S4. It does not block the implementation | **Open.** Physical multi-host validation stays a requirement of S4 |

**Conditions on the implementation:**

- Its own pull request. Approval to implement is not approval to merge.
- **An independent, security-focused review before it merges.** Self-review and CI do not count as one.
- No post-quantum implementation, and no claim of quantum resistance from library support alone.
- If a step of revocation needs a restart, the guide says so.

## 12. Implementation

| File | Change |
|---|---|
| `crates/mbongo-network/src/server.rs` | A second router with two methods, no batch and a 64 KiB limit |
| `crates/mbongo-network/src/rpc.rs` | `not_authorized` |
| `crates/mbongo-node/src/forward_listener.rs` (new) | TLS accept loop, limits, authorization |
| `crates/mbongo-node/src/forward_config.rs` (new) | The two files of section 5 |
| `crates/mbongo-node/src/forwarder.rs` | A second transport, and the new class |
| `crates/mbongo-node/src/main.rs` | Two flags, and decision 5 |
| `crates/mbongo-node/Cargo.toml`, `Cargo.lock` | Dependency entries, no new version |
| `crates/mbongo-node/tests/`, a Linux harness | Section 9 |
| This document, the S3 design, the S1 plan | Status, and D-2 |

Tier 0 files, no locked surface: the ordinary RPC, P2P and storage are untouched. Two pull requests:
the listener and the client with **U**, then the **N** harness.

## 13. Order of the remaining work

Checked against the repository's own dependencies. It differs from the first list in two places.

| Step | Depends on | Note |
|---|---|---|
| 1. Authenticated forwarding | Section 11 | |
| 2. `/status` and transaction status (S3 PR 4) | Nothing left: PRs 1 to 3 are merged | **Can run beside step 1.** It is what settles an `outcome_unknown` |
| 3. RFC 0007: amendment 0007-A1 (#304), then schema 5 (#303) | The cooling period ends 2026-12-18T04:04:38Z, then the maintainer | **Must come before the v0.5 lock.** RFC 0007 §6 and its Rollout put schema 5 before `PROTOCOL_LOCK_v0.5`, and activation needs a decision on external schema-4 data |
| 4. Operator guide, and the binaries workflow for v0.5 | Steps 1 and 2, whose flags and files it describes | The existing workflow builds unpublished Linux x86-64 binaries, for protocol v0.4 by its own header |
| 5. `PROTOCOL_LOCK_v0.5` and `rpc_v0.4` (G4) | Steps 1 to 3 | RFC 0006's own conditions, reconnection and the submission failure rule, are met since #307 |
| 6. Release binaries | Step 5, because they are built from the locked commit | **After the lock, not before** |
| 7. S4 acceptance | All of the above. AC10 needs published artifacts and the guide. AC6 needs the supply tool, which S4 builds | AC2 and AC3 stay deferred, not met |
