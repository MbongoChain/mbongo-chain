# Private requests: confidentiality against the gateway

| | |
|---|---|
| **Status** | **IMPLEMENTED, EXPERIMENTAL** (2026-12-17), non-consensus. Synthetic text only |
| **Claim** | The gateway relays a request and its answer, and can read neither. **Nothing here hides them from the provider or the verifier,** nor from who controls their computers |
| **Authority** | [`compute-privacy-data-plane.md`](compute-privacy-data-plane.md) wins on privacy, [RFC 0005](../rfcs/0005-compute-task-commitment-v1.md) on tasks and receipts. No locked surface changes |
| **Code** | `crates/mbongo-compute/src/private_transport.rs`, `mbongo-chat/relay.mjs`, `mbongo-chat/private.mjs` |
| **To use it** | [`PRIVATE_REQUESTS.md`](../integration/PRIVATE_REQUESTS.md) |
| **What comes next** | [`CONFIDENTIAL_EXECUTION_PLAN.md`](CONFIDENTIAL_EXECUTION_PLAN.md): the provider and the verifier |

```text
consumer's own program ══════ TLS 1.3 ══════════════════════> provider's process
   signs the task      │            gateway              │      opens it, runs the job, signs the receipt
   checks everything   │  checks an access key, relays   │
                       ╘═════════ TLS 1.3 ═══════════════╧══> verifier's process
                                                                computes it again, signs a report
```

## What existed, and what was reused

| Existing mechanism | Used here |
|---|---|
| Commitments cover the plaintext (RFC 0005 §2.4), salted by the client | As they are. So receipts, tasks and G3 verification do not change |
| TLS 1.3 with `rustls`, per-provider trust anchors, no redirect, no fallback ([P3-C](P3C_PROVIDER_TRANSPORT_DESIGN.md)) | As it is, with one thing added: **who signed the certificate.** P3-C says that nothing ties it to the executor's key |
| Signed, recipient-bound requests with durable replay protection (`mbongo-provider-http:v1`) | As they are, inside the channel |
| Accepted accounts and limits at the provider and the verifier | As they are. They now see the consumer's own account, not the gateway's |
| Signed declarations of a provider | Their pattern: exact text, a domain, a short life |
| Sealed inputs, key wrapping and attested key release ([K](compute-confidential-attestation-key-release.md)) | **Not here.** They serve a key released to an attested environment, and the wrapping is the reference implementation's own composition. The channel needs neither. They come back with attestation |
| The provider's encrypted state, its isolation, questions in memory only | As they are |

**One mechanism is new:** `encryption-identity-v1`, a signed statement. No cryptographic primitive or protocol was written.

**Why a channel and not a sealed message** (HPKE, RFC 9180, was the other candidate). TLS 1.3 was already here and tested. It gives forward secrecy with no key to rotate, it carries the existing requests without a change to any of them, and
attestation is being standardized for it. The price: the consumer stays connected while the answer is computed.

## The key exchange: X25519MLKEM768, and nothing else

**Since this version, the channel's key exchange resists a quantum computer:** a recording of today is of no use later, as long as either ML-KEM-768 or X25519 holds (RFC 10024). **Its authentication does not:** the certificate is ECDSA P-256 and the statement Ed25519. Someone with a quantum computer *at the time of the connection* could pass for the service. Recorded traffic stays closed.

| | Rule | Shown by |
|---|---|---|
| Version | TLS 1.3 only, both ends | Unit test; TLS 1.2 interception refused |
| Group | **X25519MLKEM768 is the only group offered, by the client and by the service** | `the_channel_offers_the_hybrid_group_and_nothing_else` |
| Checked at both ends | Each end, once the handshake is over and **before a byte of application data,** requires TLS 1.3 and X25519MLKEM768 (`require_hybrid`), and closes otherwise. The service before reading the request; the consumer before writing it. For that the consumer's program opens the tunnel and the TLS session itself, rather than leave them to an HTTP library that would not show the group. rustls also refuses a group that was not offered | `only_tls_1_3_with_the_hybrid_group_goes_on` (32 cases, one accepted). Fail-closed with a configuration that accepts a classical group: `the_consumer_closes_a_session_that_is_not_hybrid_before_the_request` (the handshake completed, the service read 0 bytes) and `the_service_closes_a_session_that_is_not_hybrid_before_reading` (nothing served). `an_honest_handshake_is_hybrid_at_both_ends`, `the_consumer_goes_through_on_a_checked_hybrid_session` |
| Classical client | Refused at the handshake | Rust: `a_classical_client_is_refused_by_the_service`. Real gateway, Node.js with OpenSSL: X25519, P-256 and a list of classical groups, each refused |
| Classical service | Refused, no byte of a request sent | `a_classical_service_is_refused_by_the_client` |
| No silent downgrade | The statement names `TLS1.3+X25519MLKEM768`. A client of the first version refuses a hybrid service, and a hybrid client refuses a classical one, **each before connecting** (`PRIVATE_IDENTITY_WRONG_PURPOSE`) | Unit test; the deployment rehearsal, both ways |
| Resumption, early data | Off at both ends: no ticket, no session cache, no 0-RTT. Every connection is a full hybrid handshake, and no request can be replayed early | Unit test |

### The dependency, exactly

| Change | Why |
|---|---|
| `rustls` gains the feature `aws_lc_rs` in `mbongo-compute` | X25519MLKEM768 exists in `rustls` only with this provider |
| New in `Cargo.lock`: `aws-lc-rs` 1.20.0, `aws-lc-sys` 0.48.0, `cmake` 0.1.58, `dunce` 1.0.5 | What that feature brings. Minimum Rust 1.71, below the workspace's 1.85. Licences ISC, Apache-2.0, MIT, BSD-3-Clause |
| Nothing else | `ring` stays everywhere else |

**Where it is used:** `private_transport::hybrid_provider()`, for the private channel's client and service. Nothing installs it as rustls's process-wide default.

**What else gets it compiled in:** Cargo merges the features of one crate across a build. So every program that links `mbongo-compute` also contains `aws-lc-rs`, `mbongo-node` included. **It is not used there.** Each TLS configuration of this workspace names its provider (`ring` for forwarding, P3-C and the tests), and so do `reqwest`, `libp2p-tls` and `quinn` in what they build. The only calls that rely on a process-wide default are in `hyper-rustls`, behind features that are not enabled, or in its tests. With two providers and no default, such a call would panic, which would be seen. Audited with `cargo tree -i rustls` and a reading of each caller.

**Builds:** Windows (MSVC), checked here; Linux, in CI. `aws-lc-sys` compiles C. On Windows it needed no NASM or CMake to be installed.

### Measured: the same program against each channel

[`examples/private_channel_bench.rs`](../../crates/mbongo-compute/examples/private_channel_bench.rs) does what a consumer does, through a relay that counts bytes: the signed identity, `CONNECT`, a **new** TLS connection and one request with a 4 KiB answer. It uses only the API that both versions have, so one file measures both. The classical baseline is #356 with the same `TCP_NODELAY` line, so that the two differ by their key exchange only. Intel Xeon 6975P-C, 4 processors, three rounds of 300 operations each, alternating (lab run 50187329618). CPU and memory measured from outside with `/usr/bin/time`.

| | Classical (X25519) | Hybrid (X25519MLKEM768) |
|---|---|---|
| Time per operation, median of each round | 27.11 to 27.21 ms | 27.18 to 27.25 ms |
| 95th percentile | 27.46 to 27.76 ms | 27.53 to 27.72 ms |
| Bytes to the service, each connection | 844 | **2,032 (+1,188)** |
| Bytes from the service | about 6,430 | **about 7,533 (+1,101)** |
| CPU for a run, 16 at once | 10.97 to 11.16 s | 11.00 to 11.11 s |
| CPU for a run, 64 at once | 18.82 to 19.28 s | 18.21 to 19.48 s |
| Peak memory, 16 / 64 at once | 27.0–27.6 / 61.4–62.1 MiB | 28.3–29.8 / 63.3–64.6 MiB |
| 16 and 64 operations at once | All answered, 0 errors | All answered, 0 errors |

**The hybrid key exchange costs no time or CPU that can be told apart from the noise, about 2 MiB of memory, and 2.3 KB a connection.** Bytes are exact: they are the shares of RFC 10024, plus framing.

**The benchmark found something else:** every operation took about 76 ms on both channels, because neither the service nor the relay set `TCP_NODELAY`, and small writes waited for acknowledgements. Both now set it: **27 ms instead of 76.** On a laptop on battery the same program gave timings too noisy to use; its byte counts matched exactly.

### Rehearsed: deployment and rollback, isolated

On a disposable machine with a dev chain and the real engine (same lab run): the classical version installed by its own scripts and answering; the hybrid programs put in place of the provider's and the verifier's, keys, state and configuration untouched; then back, then forward again.

| State | Consumer of the first version | Consumer of this one |
|---|---|---|
| Classical in service | Answered, reproduced | — |
| **Hybrid in place** | **Refused before connecting** (`PRIVATE_IDENTITY_WRONG_PURPOSE`), no task | Answered, reproduced |
| **Rolled back:** every file as before (same digest) | Answered, reproduced | **Refused before connecting,** no task |
| Hybrid again | — | Answered, reproduced |

**No mixed state falls back to a weaker key exchange:** it refuses, at the identity, before a byte of the question. Upgrade and rollback are: stop the two services, put the other `provider_service` and `mbongo_verifier` in place, start them.

### Acceptance with the real engine

Lab run 50187329618 at this code: independent verification V3 to V11 as before; the private question answered, verified and reproduced; **37,559 bytes relayed and 594 MiB of the gateway's memory with no trace of it, and the control found in both**; Node.js with OpenSSL refused through the real gateway with X25519, P-256, and a list of classical groups, and accepted with X25519MLKEM768; a lying gateway made the consumer send nothing; the job's connection, replayed, created no task.

### Threat model

| Adversary | Before | Now |
|---|---|---|
| A gateway, or anyone on the path, recording today and decrypting with a quantum computer later | Could read | **Cannot,** if either ML-KEM-768 or X25519 holds |
| The same, active, with a quantum computer at the time | Could pass for the service | **Still can:** authentication is classical. Needs the RFC for post-quantum signatures, and post-quantum certificates |
| A classical attacker, as before | Refused (identity, TLS, signed requests) | Unchanged |
| A peer that offers only classical groups | Accepted | **Refused at the handshake** |
| An attacker who steers the negotiation | — | Nothing to steer: one group offered at each end |

**What stays exactly as before:** the provider and the verifier read everything; the gateway sees who, when, which service and how many bytes; certificates and the statement are classical; nothing is protected during execution.

### Demonstrated, and not

| Demonstrated | Not demonstrated |
|---|---|
| The hybrid group negotiated, read at both ends | Post-quantum authentication of the service |
| Classical clients and services refused, with real connections, by two TLS implementations | Security against an adversary with a quantum computer **during** a connection |
| No silent downgrade between versions, both ways | That ML-KEM-768 is secure: that is NIST's analysis, not ours |
| A recording replayed: refused | The correctness of `aws-lc-rs`: an external, widely used library, not reviewed here |
| Neither question nor answer in the gateway's bytes, files, logs or memory, with controls | Confidentiality during execution |
| G3 answers reproduced through the hybrid channel | Anything on the private network: **not deployed there** |

## Who is at the other end

The gateway carries the certificate, so a certificate alone proves nothing. The service signs this text with its chain key, under the domain `mbongo-encryption-identity:v1`:

| Field | Refused if |
|---|---|
| `schema`, `channel` (`TLS1.3+X25519MLKEM768`), `signature_scheme` (`ed25519`) | It is not exactly what this client knows |
| `role` (`provider` or `verifier`), `address`, `chain_id` | It is for another role, service or network |
| `trust_anchor`, the certificate that vouches for the channel | TLS does not end at it, under a name made from the address |
| `issued_at`, `expires_at` | It is older than 10 minutes |

- **The consumer pins two addresses,** the provider's and the verifier's, in a file of its own. They come from those operators, **never from the gateway.** There is no trust on first use.
- **The TLS key is made when the service starts,** and is never written. Nothing is resumed and nothing is sent early.
- **If any check fails, nothing is sent:** neither the question nor its size.

## What each attack gets

[`tests/private_transport.rs`](../../crates/mbongo-compute/tests/private_transport.rs) has a gateway that attacks. [`scripts/private/acceptance.mjs`](../../scripts/private/acceptance.mjs) repeats the main cases with the real programs, engine and model.

| The gateway… | Result |
|---|---|
| keeps every byte | Neither the question, the answer, the job, the task's number, the account nor the routes are in them, as text, hex or base64. **The same search finds them in an ordinary request** |
| is searched: its files, log, arguments and **memory** | Nothing of a private request. The mark of an ordinary one is found |
| changes one bit, anywhere along an exchange, both ways | The connection ends, or the bit carried nothing. Nothing else is ever read |
| gives its own identity, changes the real one, or gives an old one or another service's | `PRIVATE_IDENTITY_BAD_SIGNATURE`, `_EXPIRED` or `_WRONG_PURPOSE`. No connection is opened |
| ends TLS itself, offers TLS 1.2, or leads to the plain port or another service | TLS is refused. It reads no request |
| sends a recorded connection again | No request is served, and no task appears. This is TLS refusing a replay. A request that the consumer sent twice inside channels is refused as before, by its signed identifier (`provider_access`, `provider_durability`) |
| names another verifier | Refused. The answer stays, marked as not verified |
| is asked to connect elsewhere | `404`. A tunnel leads only to the private address that **the gateway's operator registered** for a service (`admin.mjs provider private`), never one that the service or the consumer names |

## Run on the private network, with the classical channel

**The hybrid channel is not deployed there:** it waits for the owner. On 2026-12-17, with the version before it, on Computer A: the gateway, with the isolated provider and the verifier in WSL, Qwen3-4B and llama.cpp b11669. A consumer with an account of its own, accepted by both operators. Synthetic questions.

| | Result |
|---|---|
| An encrypted question | Answered, the receipt in the chain and its five checks passed, **reproduced** by the verifier, `original_execution: NOT_ESTABLISHED`. 74 s, verification included |
| What the gateway was sent: 55,000 bytes. Its memory: 64 MiB readable. Its files, its logs, the temporary directories | No mark of the question, the task or the account. **The control, an ordinary request, is found in the bytes and in the memory** |
| The provider's own record | It names the consumer's account, not the gateway's |
| Certificate or signature changed by the gateway | `PRIVATE_IDENTITY_BAD_SIGNATURE`, nothing sent |
| One bit of the tunnel changed | Refused |
| Another provider, or another verifier, than those pinned | Refused. The answer stays, marked unverified |
| A recorded question sent again | No task |
| A caller that the verifier did not accept | `CALLER_NOT_AUTHORIZED` |

The same cases, and the search of the gateway's memory under Linux, run in CI with the acceptance of independent verification.
**On that network, one person runs the gateway, the provider and the verifier.** This shows the mechanism, and protects nobody from that person.

## What the gateway still sees

| Visible | Why it matters |
|---|---|
| Which of its users connects, when, for how long | It can tie a person to a moment |
| Which provider and verifier | By the name in `CONNECT` |
| **How many bytes, each way** | Close to the length of the question and of the answer. There is no padding |
| How many connections | About three for a question: the declaration, the job, the verification. **The day's quota counts connections to providers,** and one connection may carry several requests: a consumer's own program can do more with one |

And the **chain**, for anybody: the consumer's account, the provider's, the time, and hashes. With the times above, **the gateway can guess which task belongs to which of its users.** An ordinary request hides the person behind the gateway's account, and a private one does not.
The hashes say nothing of the content: the question, the answer and the job each hold 32 random bytes. The job's are new (`params.blind`): without them, a schema could be guessed from its hash.

**The gateway is not told the verdict.** On a `MISMATCH`, it does not suspend the provider: the consumer is told, and may pass on the signed report, which has no content.

## Can the consumer's program be trusted?

**A page sent by the gateway cannot do this.** Whoever serves the code can change it, for one person and for one minute, and read the question before it is encrypted. Encryption in such a page would only look like protection. So the chat page has no private mode, and says who reads it.

| Risk | What is done | What is left |
|---|---|---|
| The gateway changes the program | It never delivers it. `private.mjs` and the two programs it starts come from this repository, built by the consumer | The repository, its dependencies and the compiler are trusted. There is no signed release yet |
| The gateway chooses the recipient | Addresses are pinned in the consumer's file, and an unknown field stops the program | Someone who gives the consumer a wrong address wins. Compare it over another channel |
| Other accounts of the consumer's computer | The question comes by standard input, and is written to no file or argument | The administrator of that computer reads everything |
| The answer misleads the terminal or a person | Nothing is added here | The answer is a model's text: not a command |

## Verification adds no reader that was not chosen

The verifier must read the question, as before. In a private request **the consumer** chooses it, by its address. The evidence goes through a channel of the same kind, and not through the gateway in clear. The report comes back the same way.

## Limits

- **The provider and the verifier read everything,** and so does who controls their computers. Jobs stay marked `PUBLIC`, which says exactly that. [The plan](CONFIDENTIAL_EXECUTION_PLAN.md) says what would change it.
- **On the private network of today, one person runs the gateway, the provider and the verifier.** There, this shows that the mechanism works. It protects nobody from that person.
- **The service's identity is classical** (ECDSA certificate, Ed25519 statement): someone with a quantum computer during a connection could pass for it. Recordings stay closed.
- **The gateway can refuse, delay or cut.** It cannot do so for a chosen content, which it does not see.
- **Inclusion in the chain is read from the consumer's own node.** A consumer without one believes the node it asks, for that part only: the signatures are checked anyway.
- **Each consumer needs an account** that exists on the chain, accepted by the provider and by the verifier.
- `provider-endpoint-v1`, for a provider on another computer, is not relayed yet. Such a provider must be reachable from the gateway on loopback, through a tunnel whose port its operator registers.
- **Denial of service by an accepted user:** four tunnels at once, held up to 30 minutes, by trickling a request. Sixteen at once for the gateway, of which at most four go to the verifier: verifications are not counted in a day, so they cannot fill every place. The gateway can always refuse anybody: it cannot be stopped from doing so.
- **An open tunnel outlives a change of the registry** (a removed user, a suspended provider, `private none`) until it ends, at most 30 minutes later. A new tunnel follows the registry: a suspension during the check of a provider wins over the check.
- **The relay goes only to `http://127.0.0.1:port` or `http://[::1]:port`,** checked when the address is registered and again each time it is used: a registry edited by hand with a name, another address or no port is refused (502), never resolved.
- A service stopping cuts the private requests in flight, rather than finishing them.

## Cryptographic agility statement ([RFC process](../RFC_PROCESS.md#cryptographic-agility-statement))

1. **Depends on:** TLS 1.3 with **X25519MLKEM768 only**, AES-GCM or ChaCha20-Poly1305 and ECDSA P-256 certificates, through `rustls` with **`aws-lc-rs`** for this channel (new: `aws-lc-rs`, `aws-lc-sys`, `cmake`, `dunce`), and `rcgen`. Ed25519 and BLAKE3, as elsewhere.
2. **Protects** connections and a short-lived statement. No chain record.
3. **Keys:** the TLS key belongs to one process and one run. The chain key only signs the statement, under a domain of its own. The gateway's access key opens no conversation.
4. **To replace an algorithm:** the key exchange is one group, named in the statement's `channel`: another group is another channel name, which older clients refuse. [C7](POST_QUANTUM_ARCHITECTURE_FOUNDATIONS.md) was decided for this channel only, on 2026-12-17. The statement names its channel and its signature
   scheme, so a post-quantum signature is another value there, once the RFC for tagged keys gives addresses to such keys. Until then, the statement has the limits of Ed25519.
5. **Writes no primitive,** and ties no format to one scheme.

**The order matters:** an encrypted recording can be kept for years, a forged signature must be ready today. So the key exchange moved first, before the RFC on signatures.
