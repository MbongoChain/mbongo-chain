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

## Who is at the other end

The gateway carries the certificate, so a certificate alone proves nothing. The service signs this text with its chain key, under the domain `mbongo-encryption-identity:v1`:

| Field | Refused if |
|---|---|
| `schema`, `channel` (`TLS1.3`), `signature_scheme` (`ed25519`) | It is not exactly what this client knows |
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

## Run on the private network

On 2026-12-17, on Computer A: the gateway, with the isolated provider and the verifier in WSL, Qwen3-4B and llama.cpp b11669. A consumer with an account of its own, accepted by both operators. Synthetic questions.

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
- **A recording could be opened by a future quantum computer:** the key exchange is X25519. See below.
- **The gateway can refuse, delay or cut.** It cannot do so for a chosen content, which it does not see.
- **Inclusion in the chain is read from the consumer's own node.** A consumer without one believes the node it asks, for that part only: the signatures are checked anyway.
- **Each consumer needs an account** that exists on the chain, accepted by the provider and by the verifier.
- `provider-endpoint-v1`, for a provider on another computer, is not relayed yet. Such a provider must be reachable from the gateway on loopback, through a tunnel whose port its operator registers.
- **Denial of service by an accepted user:** four tunnels at once, held up to 30 minutes, by trickling a request. Sixteen at once for the gateway, of which at most four go to the verifier: verifications are not counted in a day, so they cannot fill every place. The gateway can always refuse anybody: it cannot be stopped from doing so.
- **An open tunnel outlives a change of the registry** (a removed user, a suspended provider, `private none`) until it ends, at most 30 minutes later. A new tunnel follows the registry: a suspension during the check of a provider wins over the check.
- **The relay goes only to `http://127.0.0.1:port` or `http://[::1]:port`,** checked when the address is registered and again each time it is used: a registry edited by hand with a name, another address or no port is refused (502), never resolved.
- A service stopping cuts the private requests in flight, rather than finishing them.

## Cryptographic agility statement ([RFC process](../RFC_PROCESS.md#cryptographic-agility-statement))

1. **Depends on:** TLS 1.3 with X25519, AES-GCM or ChaCha20-Poly1305 and ECDSA P-256 certificates, through `rustls` with `ring`, and `rcgen`. Ed25519 and BLAKE3, as elsewhere. **No crate is new in the lock file.**
2. **Protects** connections and a short-lived statement. No chain record.
3. **Keys:** the TLS key belongs to one process and one run. The chain key only signs the statement, under a domain of its own. The gateway's access key opens no conversation.
4. **To replace an algorithm:** the key exchange is negotiated by TLS. X25519MLKEM768 needs `rustls` with `aws-lc-rs`, a dependency decision that [C7](POST_QUANTUM_ARCHITECTURE_FOUNDATIONS.md) reserves. No format changes for it. The statement names its channel and its signature
   scheme, so a post-quantum signature is another value there, once the RFC for tagged keys gives addresses to such keys. Until then, the statement has the limits of Ed25519.
5. **Writes no primitive,** and ties no format to one scheme.

**The order matters:** an encrypted recording can be kept for years, a forged signature must be ready today. So the key exchange is the first thing to move, and it does not wait for the RFC on signatures. It needs its own approval.
