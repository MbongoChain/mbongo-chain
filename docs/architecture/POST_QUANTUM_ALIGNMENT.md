# Post-quantum readiness: where each identity and record stands, measured

| | |
|---|---|
| **Status** | **PROPOSED, NON-NORMATIVE** (2026-12-17). Changes no format, no consensus rule and no dependency. Authorizes no implementation |
| **Builds on** | [`POST_QUANTUM_ARCHITECTURE_FOUNDATIONS.md`](POST_QUANTUM_ARCHITECTURE_FOUNDATIONS.md) (its constraints C1 to C9 and its order of work), research issue #248 |
| **Adds** | Measurements of the NIST standards on one computer, what they mean for this chain, the place of confidential compute, a decision for each surface; then (amended the same day) lessons from Solana, Bitcoin and Binance, crypto agility by design, and keeping public keys out of sight |

> **Nothing in MbongoChain is quantum-resistant today.** Ed25519 and X25519 are everywhere, as the foundations say. The current contracts stay in force until migrations are accepted and implemented.

## 1. The external facts

| | Status | Source |
|---|---|---|
| **FIPS 203** ML-KEM, **FIPS 204** ML-DSA, **FIPS 205** SLH-DSA | Final, 13 August 2024 | [203](https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.203.pdf), [204](https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.204.pdf), [205](https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.205.pdf) |
| FN-DSA (Falcon, FIPS 206), HQC | In development | [NIST PQC project](https://csrc.nist.gov/Projects/post-quantum-cryptography/post-quantum-cryptography-standardization) |
| **NIST IR 8547**, final, 27 October 2026 | **EdDSA, ECDSA and elliptic-curve key agreement: deprecated after 2030, disallowed after 2035.** ML-KEM-768 is the default parameter set. A hybrid key establishment can be approved if one of its parts is | [IR 8547](https://csrc.nist.gov/pubs/ir/8547/final) |
| X25519MLKEM768 in TLS 1.3 | RFC 10024, August 2026: client share 1,216 bytes, server share 1,120 | [RFC 10024](https://www.rfc-editor.org/rfc/rfc10024.html) |
| ML-DSA in X.509 | RFC 9881, October 2025 | [RFC 9881](https://www.rfc-editor.org/info/rfc9881) |
| **Binance's roadmap**, 17 December 2026 | Hybrid ML-KEM in TLS and ML-DSA in its own infrastructure (about 80 % done, the rest by end of January 2027). Cold wallets to single-use addresses by end of March 2027. **For blockchains, ML-DSA and SLH-DSA are evaluated, and no date is given.** It says that address hygiene does not replace post-quantum signatures in the protocol | [Binance](https://www.binance.com/en/blog/security/768346706624897972) |
| BNB Smart Chain, measured by its developers, May 2026 | ML-DSA-44 for transactions: about 2.5 KB a transaction instead of 110 bytes, blocks about 18 times larger at 2,000 transactions a second, 40 % fewer transactions across regions | [BNB Chain](https://www.bnbchain.org/en/blog/bsc-post-quantum-cryptography-migration-report) |

## 2. Measured here

Intel i7-8850H, on mains power, Node.js 24.14 with OpenSSL 3.5.5, one thread. The key and signature sizes match FIPS 204 and 205 exactly, which checks the tool. A changed byte was refused by each scheme. **One laptop: the ratios matter more than the times.**

| Scheme | Public key | Signature | Sign | Verify |
|---|---|---|---|---|
| Ed25519 (today) | 32 | 64 | 0.04 ms | 0.105 ms |
| ML-DSA-44 | 1,312 | 2,420 | 0.67 ms | 0.137 ms |
| ML-DSA-65 | 1,952 | 3,309 | 1.06 ms | 0.212 ms |
| ML-DSA-87 | 2,592 | 4,627 | 1.33 ms | 0.371 ms |
| SLH-DSA-SHA2-128s | 32 | 7,856 | **871 ms** | 0.85 ms |
| SLH-DSA-SHA2-128f | 32 | 17,088 | 40 ms | 2.47 ms |
| SLH-DSA-SHA2-192s | 48 | 16,224 | 1,481 ms | 1.26 ms |
| SLH-DSA-SHA2-256s | 64 | 29,792 | 1,302 ms | 1.76 ms |

eBACS reports the same order on three newer processors: verifying with Dilithium2 (the draft of ML-DSA-44) costs about as much as with Ed25519, and SPHINCS+ (the draft of SLH-DSA) 15 to 60 times more ([eBACS](https://bench.cr.yp.to/results-sign/amd64-tripwire.html)).

| Key exchange | Public key | Ciphertext | Encapsulate | Decapsulate |
|---|---|---|---|---|
| X25519 (today) | 32 | 32 | 0.08 ms with a new key | 0.03 ms |
| ML-KEM-768 | 1,184 | 1,088 | 0.03 ms | 0.05 ms |
| ML-KEM-1024 | 1,568 | 1,568 | 0.05 ms | 0.06 ms |

**A whole TLS 1.3 handshake, through a relay that counts:**

| Group | Client to server | Server to client | Handshake |
|---|---|---|---|
| X25519 | 311 bytes | 1,346 bytes | 2.7 ms |
| X25519MLKEM768 | 1,487 bytes | 2,434 bytes | 2.8 ms |

The difference is exactly the hybrid shares of RFC 10024: **1.2 KB each way, and no time that can be seen.**

## 3. What it means for this chain

A transfer is 154 bytes today, 64 of them the signature. A receipt, without metadata, is 194. Computed from the sizes above:

| Scheme | A transfer, key registered once | A transfer, key in each | A receipt | A million transfers | Transfers in one 16 MiB frame | Verifying 1,000 |
|---|---|---|---|---|---|---|
| Ed25519 | 154 B | 154 B | 194 B | 0.15 GB | 108,942 | 105 ms |
| ML-DSA-44 | 2,510 B | 3,822 B | 2,550 B | 2.5 to 3.8 GB | 4,389 | 137 ms |
| ML-DSA-65 | 3,399 B | 5,351 B | 3,439 B | 3.4 to 5.4 GB | 3,135 | 212 ms |
| SLH-DSA-128s | 7,946 B | 7,978 B | 7,986 B | 8 GB | 2,102 | 851 ms |

- **Size, not speed, is the cost.** ML-DSA verifies about as fast as Ed25519. Its signatures and keys are 16 to 35 times larger. That is storage, the producer's bandwidth, sync time, and the 16 MiB frame that the v0.4 lock freezes.
- **Whether the key travels in each transaction** is the first design choice of the RFC (C3). An address that is a hash of a tagged key keeps state keys at 32 bytes. The key must then be published once, or carried each time.
- **The block signature counts at once.** At one block a second, ML-DSA-65 block signatures alone are **104 GB a year,** against 2 GB today. The interval between blocks, or empty blocks, become part of the decision.
- **SLH-DSA cannot sign blocks every second:** 128s takes 0.87 s here. It fits rare and valuable signatures: the genesis authority, its rotation, signed releases.
- **The forwarding limit (64 KiB) holds** a post-quantum transaction easily. A6 already showed that the producer is sensitive to load: it must be measured again on the producer's own hardware with these sizes (C6).
- **Receipts are the record that must last the longest,** as evidence of past work. The foundations already ask that their next format add the domain and the chain id they lack.

## 4. Confidential compute, and the first move

**Harvest now, decrypt later is the only exposure that is active today:** a recording made now can be read when the key exchange breaks. Signatures can only be forged once it has broken. So:

| Surface | Today | Decision |
|---|---|---|
| **Private channel** (consumer to provider or verifier, through a gateway) | **X25519MLKEM768 only, both ends** (section 12) | Implemented in its own pull request, not merged, on the owner's approval of C7 for this channel alone. Its signed statement says `channel: TLS1.3+X25519MLKEM768`, which an older client refuses: no silent downgrade |
| Provider TLS endpoints (P3-C) | The same | The same change, in the same decision |
| Forwarding between nodes | TLS 1.3, mutual, `ring` | Public transactions: less urgent. With the same provider, at no extra cost |
| P2P (libp2p Noise) | X25519 | Public chain data. Last |
| Content-key wrapping (K, reference only) | X25519 and a composition of its own | Replace it by HPKE with ML-KEM when the attested path is built, not before |
| Attestation evidence (SEV-SNP) | ECDSA P-384, by AMD | **Not ours to change.** Forging it needs a quantum computer at the time of the attack |

**The private channel was built not to block this:** its key exchange is negotiated, its statement names its channel and its signature scheme, and its TLS key lives in memory for one run.

## 5. Every identity and every record

| Surface | Signature today | Agility today | Fixed size or scheme in | Who decides |
|---|---|---|---|---|
| Consumer account | Ed25519; the address **is** the key | None | `Address([u8; 32])`, the state keys | RFC (C1, C3, C5) |
| Provider (executor) | The same account key | None | The same, and receipts | RFC |
| Verifier | Ed25519 key of its own | None | Its reports, `[u8; 64]` | Off-chain contract, after the RFC sets addresses |
| Transactions | `[u8; 64]` under `mbongo-tx:v2` | None: no version field | The encoding, the transaction hash over the signature | RFC, then a lock |
| Blocks | `[u8; 64]` under `mbongo-block:v1` | None | The header, one genesis authority | RFC, then a lock |
| **Receipts** | `[u8; 64]`, no domain and no chain id | Version byte only | `Receipt.signature` | RFC |
| Signed HTTP requests, declarations, G3 reports | `[u8; 64]`, chain key, non-strict | None | `identity.rs`, `auth.rs`, `declaration.rs`, `report.rs` | Off-chain: may move with the RFC's registry |
| Private channel statement | Ed25519 | **Names its scheme and channel** | `verify_signature`, still 64 bytes | Off-chain |
| TLS: provider, private channel, forwarding | ECDHE X25519, ECDSA certificates | Negotiated | The `ring` provider | Dependency decision (C7) |

**No new classical-only dependency was added by confidential compute.** What it inherits is listed above, and moves with the rest.

## 6. ML-DSA or SLH-DSA, for the versioned signature contracts

| | ML-DSA-44 | ML-DSA-65 | SLH-DSA-128s |
|---|---|---|---|
| Rests on | Module lattices | Module lattices | Hash functions only |
| NIST category | 2 | 3 | 1 |
| Signature, public key | 2,420, 1,312 | 3,309, 1,952 | 7,856, 32 |
| Signing here | 0.67 ms | 1.06 ms | 871 ms |
| Fits | Transactions, receipts, requests | The same, with more margin | Genesis authority, its rotation, releases |

**For the RFC, not decided here:**

- **Transactions and receipts:** ML-DSA, at the level the RFC chooses. BNB Smart Chain chose 44. NIST IR 8547 says 44 is category 1 if the random generator is weaker than 192 bits.
- **The authority:** SLH-DSA, for keys that sign rarely and must last.
- **Hybrid first, or not (C8):** Ed25519 + ML-DSA, both required, keeps classical security if the lattices fail, for 64 bytes more and a second verification.
- **Malleability:** the transaction hash covers the signature, so the scheme must be strongly unforgeable, or the hash must leave the signature out (#248 §4).
- **Size limits:** the frame, the block and the forwarding limit, measured again with these sizes.

## 7. What other chains are doing, and what transfers

Read on 2026-12-17. **The Solana Foundation's post of that day could not be read here** (the site refused automated reading): what is said of it comes from press reports, and its proposals were read at their source.

| | What | Status | Fits MbongoChain? |
|---|---|---|---|
| **Solana, SIMD-0759** "Typed Transaction Signers" ([PR](https://github.com/solana-foundation/solana-improvement-documents/pull/759)) | A new transaction version in which **each signature carries a scheme byte**: Ed25519 `0x00` (65 B), ML-DSA-44 `0x01` (1 + 1,312 + 2,420 B). Each scheme has its own activation gate; an unknown or inactive one fails before execution. The address of a post-quantum signer is a hash of a domain, the scheme and the key. Users opt in **by moving funds**; existing accounts are not migrated | Merged as *Idea*, 17 December | **Yes, the pattern:** a scheme tag on every signature, an activation gate per scheme, an address that is a hash of (domain, scheme, key). Not the rest: several addresses for one key, and a fee that charges ML-DSA like Ed25519 although a reviewer measured it at twice the cost in one library |
| **Solana, SIMD-0772** "Post Quantum Consensus Safety" ([PR](https://github.com/solana-foundation/solana-improvement-documents/pull/772)) | Validators register an ML-DSA-44 key, then sign a **separate** post-quantum finality vote after the classical one, with a context string. It attests that the chain agrees, **not that transactions were authorized**. Reviewers asked for a proof of possession at registration | Draft, in review | **The idea of a post-quantum checkpoint beside the classical chain.** Its quorum rules are for many validators; MbongoChain has one authority |
| Solana's plan (press: [crypto-economy](https://crypto-economy.com/solana-accelerates-its-post-quantum-upgrade-to-feb-2027/), [Solana Compass](https://solanacompass.com/news/solana-targets-post-quantum-asset-security-on-mainnet-by-march-31-2027)) | Recovery keys under several schemes, registered as a 32-byte Merkle root, derived from the existing seed; ML-DSA-44 on mainnet in the first quarter of 2027 | Announced | **Yes: precommitted recovery keys as a Merkle root,** cheap now and decisive later |
| **Bitcoin, BIP-360** "Pay-to-Merkle-Root" ([BIP](https://raw.githubusercontent.com/bitcoin/bips/master/bip-0360.mediawiki)) | An output that commits to a Merkle root of scripts, with no public key: protects against **long exposure**, not against the seconds a transaction waits | Draft | **The principle,** for an account model: see section 9 |
| **Bitcoin, BIP-361** "Post Quantum Migration and Legacy Signature Sunset" ([BIP](https://raw.githubusercontent.com/bitcoin/bips/master/bip-0361.mediawiki)) | Phases: no new funds to vulnerable outputs, then legacy spends must also pass a "rescue" proof. Freezing was removed in April 2026 | Draft, disputed | **A warning:** retiring a scheme from an existing ledger is the hardest part, and politically. Migrating before there is a ledger to migrate is far cheaper |
| **Binance**, cold wallets ([roadmap](https://www.binance.com/en/blog/security/768346706624897972)) | Each address used once, by the end of March 2027, where a chain's addresses hide the key. It says itself that this is mitigation, not post-quantum security | Under way | **The limit it states applies here:** MbongoChain's addresses do not hide keys |

**The lesson that matters most here:** the expensive part elsewhere is migrating accounts that already exist. **MbongoChain has no token, no wallet and no public ledger yet** (the wallet is deferred until a post-quantum architecture exists). Everything below can be in its first public format, instead of being migrated into it.

## 8. Cryptographic agility by design

[NIST CSWP 39-upd1](https://csrc.nist.gov/pubs/cswp/39/upd1/considerations-for-achieving-crypto-agility/final) (final, 29 June 2026) defines crypto agility as being able to replace and adapt algorithms while preserving security and operations. It names the risks: negotiation that an attacker can steer, long-lived signatures, size growth, and resources (the hardest). It says nothing about blockchains. For a chain, agility must not become negotiation: **every node must accept exactly the same signatures at the same height.**

| Requirement | Proposal for the RFC | CSWP 39 |
|---|---|---|
| **A stable abstraction** | One entry point, `verify(scheme, key, domain, message, signature)`, in `mbongo-core`, used by consensus and off-chain alike. A **closed table** compiled into the node, not plugins: a scheme exists only if the code of that version has it | §4, crypto APIs and providers |
| **Versioned identifiers, canonical encodings** | A one-byte scheme identifier from one registry (the keystore already reserves `ml-dsa-44/65/87`, `slh-dsa-sha2-128s`, `hybrid-ed25519+ml-dsa-65`). Fixed sizes per scheme, so no length field and one encoding per signature. The scheme is **inside the signed bytes**, in the domain: a signature cannot be read as another scheme's | §3.1, identifiers; §6.2, no fixed sizes |
| **Activation and retirement by consensus** | Per scheme, in the chain's own configuration: an activation height, a height after which new signatures are refused, and none after which old ones stop verifying. Part of the genesis or of a protocol version, so of the chain id: **a node with another table is on another chain**, and an operator cannot switch one on alone | §3.2, transitions; §5.2, machine-readable policy |
| **Hybrid, with a stated policy** | An account's policy is `one(scheme)` or `all_of(a, b)`: both signatures required. **Never `any_of`:** that is only as strong as the weaker | §3.2.4, hybrids |
| **Rotation, revocation, recovery** | A stable account id, separate from its key (section 9). A transaction that replaces the key commitment, signed by the current key; a recovery key that can do the same after a delay that the owner can cancel | §3.2, key expiry and revocation |
| **Emergency retirement** | A scheme can be refused from a height, by a protocol version that nodes adopt. With one authority today, this is that authority's decision, and must say so. It cannot be a remote switch: that would be a key able to stop all accounts | §3.2.1 |
| **Old signatures, checkpoints** | Once Ed25519 breaks, old block signatures prove nothing. Blocks are chained by BLAKE3, so **one post-quantum signature on a recent block hash** (SLH-DSA, by the authority, per release) authenticates the whole history behind it. A new node checks the chain of hashes up to it, not each old signature | §5.1, documents already signed |
| **Mixed versions** | Unknown scheme: the transaction is invalid, as is any not yet active. A scheme is activated only at a height after the release that knows it | §3.2 |
| **No downgrade** | No negotiation in consensus at all. An account whose policy names a post-quantum scheme refuses an Ed25519 signature, whatever the sender offers. Transport channels name their channel in a signed statement, as the private channel does | §3.2.3, integrity of negotiation |
| **Resources per scheme** | A size and a verification weight per scheme, from measurements (section 2), counted against a block budget; sizes checked **before** verifying; SLH-DSA weighted for its slow verification. Mempool and forwarding check the scheme's size first | §6.1, resources |
| **Tests** | Vectors per scheme in Rust and the SDK; on a dev chain, a scheme activated, used, then retired, the history checked again; and the same run replayed from a checkpoint | §6.5, tier 3, tested practices |

**What may differ between operators:** only what is outside consensus. Transport channels are agile by negotiation within a signed policy (TLS 1.3, X25519MLKEM768 only on the private channel). Consensus is not.

## 9. Keeping public keys out of sight

**Today every MbongoChain account exposes its key for ever:** the address *is* the Ed25519 key, the worst case of Bitcoin's P2PK. Minimizing exposure buys time against a quantum computer. **It is not post-quantum security:** a key revealed to spend can still be attacked while the transaction waits, and a revealed Ed25519 key can be broken later.

| Measure | What it protects | Cost here | Fits the account model? |
|---|---|---|---|
| **Address = hash of (domain, scheme, key)** | The key is unknown until the account first signs | A hash per verification. Measured: 6 µs for SHA-256 of an ML-DSA-44 key; BLAKE3 in Rust is of the same order (82 µs in a JavaScript library, an upper bound) | Yes, and it keeps state keys at 32 bytes (C3). Balances and nonces stay under the address |
| **A stable account id, separate from the signing key** | Rotation without moving funds, losing history or changing what receipts name | 32 bytes of state per account | **Yes, and it is the base of the rest.** The id is the hash of the first commitment |
| **A new signing key for each transaction**, the next one committed in the current one | **Each key is seen once:** only while its transaction waits, never again | +32 bytes per transaction for the next commitment. Keys from one seed and the nonce: measured, **the same seed gives the same ML-DSA-44 key** (OpenSSL 3.5.5, FIPS 204 key generation from a 32-byte seed) | **Yes, and better than in Bitcoin:** the nonce already numbers the keys, and the chain refuses an old nonce, so the wallet keeps no state of its own. A transaction that never lands is sent again with the same key, which is safe for ML-DSA (stateless) and would not be for a one-time scheme such as Winternitz |
| **One-time receiving addresses** | Who receives | A new account each time | Poor: an account carries state. Not needed if keys are hidden until spending |
| **Precommitted post-quantum recovery keys** | Accounts if their main scheme breaks without warning | 32 bytes: a Merkle root over keys of several schemes. Measured: a proof for 65,536 keys is 512 bytes and verifies in 71 µs | **Yes, from the first public version:** a root registered at creation costs nothing later. Used once, after a delay the owner can cancel |
| **Merkle commitments to many keys** (XMSS-like) | Many one-time keys under one root | Statefulness: SP 800-208 says such schemes are "not suitable for general use" | Only through the nonce, as above. **Not with one-time signatures** |
| **Zero-knowledge proof of the seed** | Accounts whose key already leaked, if the seed is still secret | One published prototype: about 55 s to prove, 1.7 MB of proof, 1.8 s to verify ([bitcoin-dev](https://groups.google.com/g/bitcoindev/c/Q06piCEJhkI)) | **Only as a rescue,** never routine. Avoidable: no legacy accounts need it if the format comes before mainnet |
| **Exposure in transit** | Keys while a transaction is forwarded and gossiped | Forwarding is TLS (classical today, hybrid on approval); gossip and blocks are public | The window is the time to a block: one second here. Seconds of exposure, not years |

**Risks that stay**

- **Keys already disclosed:** every account of today's test networks. They migrate or are abandoned. There is no value on them.
- **Reuse:** a wallet that does not rotate is back to permanent exposure. Rotation must be the default, not an option.
- **Recovery keys** are exposed when used: each is used once.
- **Extended public keys:** a key from which others are derived publicly exposes them all. With seed-derived ML-DSA keys there is none to publish, and none must be invented.
- **Service identities do not fit this.** An executor or a verifier signs many receipts and reports under one known key, and receipts must be checkable for years. **They need native post-quantum signatures** (ML-DSA, with rotation recorded on the chain), not hiding.
- **Receipts last longest.** A receipt must name its signature's scheme and key epoch, so that it can be checked after a rotation or a retirement.

## 10. The alternatives, compared

Sizes from section 2. Exposure: how long a quantum attacker would have.

| Account design | Signature data per transfer | Key exposed | If Ed25519 breaks | If ML-DSA breaks | Migration | For the user |
|---|---|---|---|---|---|---|
| **Today:** address = Ed25519 key | 64 B | Always | **Lost** | — | — | Simple |
| Hashed address, Ed25519 kept | 64 + 32 B | From the first spend | Lost after first spend | — | Format change | Simple |
| Hashed address, ML-DSA-44, one key | 2,420 + 1,312 B | From the first spend | Safe | Lost after first spend | Format change | Simple |
| **Hashed address, ML-DSA-44, new key per transaction, recovery root** | 2,420 + 1,312 + 32 B | Seconds, once per key | Safe | **Recovery under another scheme** | Format change before mainnet | One seed, as today |
| The same, hybrid `all_of(Ed25519, ML-DSA-44)` | + 64 + 32 B | Seconds | Safe | Safe while Ed25519 holds | Format change | One seed |
| SLH-DSA-128s accounts | 7,856 + 32 B | From the first spend | Safe | Safe | Format change | 0.87 s to sign: poor |

**Proposal for the RFC, to weigh rather than to adopt here:** hashed addresses with a stable account id; ML-DSA-44 or 65 with a new key per transaction; `all_of` with Ed25519 during a transition; a recovery root under SLH-DSA and another lattice parameter, registered at creation; native ML-DSA with recorded rotation for executors and verifiers; SLH-DSA for the authority and checkpoints. **All of it in the first public format,** since no account has value yet.

## 11. Keys over their life, failures, recovery and limits

Design rules for the RFC, at research stage. Each part weighs alternatives before it proposes one. Figures are those of section 2.

### 11.1 The life of an account's keys

An account holds: a **stable id** (the hash of its first commitment), a **policy** (`one(scheme)` or `all_of(a, b)`), the **commitment of its current key** (the hash of domain, scheme and key), the **commitment of its next key**, a **recovery root**, a **recovery delay**, an **epoch** counting rotations, and a **state**.

| From | Event, signed by | Checked | To | Effect |
|---|---|---|---|---|
| — | Creation, by the funder | Commitments are 32 bytes; the policy's schemes are active | **Active** | Id fixed for ever |
| Active | A transaction, by the current key | The key matches the commitment; the scheme is active at this height; the nonce is the next one | Active | The next commitment becomes current; the transaction names a new next one; nonce + 1 |
| Active | **Rotation**, by the current key | As above | Active | Both commitments replaced (a new seed, a new policy); epoch + 1 |
| Active | **Recovery start**, by a recovery key, with its Merkle proof | The leaf is under the root; its scheme is active; no recovery pending | **Recovering** until height *h* + delay | Nothing moves yet. The account still spends |
| Recovering | **Cancel**, by the current key | Before the delay ends | Active | The recovery leaf is spent: it cannot start again |
| Recovering | The delay passes | — | Active | Commitments replaced by those named at the start; epoch + 1; the leaf is spent |
| any | Its scheme becomes **refused for new signatures** | By the chain's own schedule (section 8) | **Must migrate** | Only rotation or recovery to an active scheme is accepted |

- **No transition depends on time read from a clock:** only on heights, so every node decides the same.
- **A recovery leaf serves once.** Starting and cancelling uses it up, so a thief holding the current key cannot keep cancelling with no cost: each attempt by the owner needs another leaf, and the root holds several.
- **What recovery does not do:** a thief who has the current key can spend at once. Recovery is for a broken scheme or a lost key, not for a key already stolen. That limit is stated, not solved.

### 11.2 Keys numbered by the nonce: where reuse can happen

Proposal: `seedₙ = KDF(account seed, "mbongo-key:v1" ‖ scheme ‖ account id ‖ n)`, then the scheme's key generation from that seed (FIPS 204 allows it; measured reproducible).

| Case | What happens to key *n* | Risk with ML-DSA | Risk with a one-time scheme |
|---|---|---|---|
| A transaction is never included, and is sent again changed | Key *n* signs two messages | **None for forgery:** ML-DSA is stateless and signs many messages | Forgery possible: **why one-time schemes are refused for this** |
| Two devices send with the same nonce | Same key, same next commitment (deterministic), one included | None | Forgery possible |
| A block with the transaction is undone, then the user signs again | Same key, perhaps another message | None | Forgery possible |
| A wallet restored from the seed | It reads the account's nonce from the chain, and derives key *n* | A transaction waiting in a mempool, unknown to it, may be signed again differently: harmless | Forgery possible |
| Key *n*'s public key, once revealed | Visible from broadcast until nonce *n* is used, then in history for ever | **A window of seconds,** while it waits. After that, key *n* authorizes nothing | — |

- **The KDF binds the scheme and the account,** so one seed gives unrelated keys across schemes and accounts.
- **A wallet that cannot read the chain must not sign:** it would not know *n*.
- **Mistakes that this rule removes:** a counter kept by the wallet, out of step with the chain. The chain's nonce is the only counter.

### 11.3 Recovery keys must not share the fate of the main seed

| Option | If the main seed leaks | If the main scheme breaks | Cost to the user | Verdict |
|---|---|---|---|---|
| No recovery | Lost | Lost, or a rescue (11.5) | None | Refused |
| Recovery keys from the same seed | **Lost:** the thief has both | Saved | None | Refused: one failure loses all |
| The same seed with a second secret | Saved if the second secret is strong | Saved | A second secret to keep | Weak: people choose weak secrets |
| **An independent recovery seed, kept apart** | Saved from algorithm failure, not from theft (11.1) | Saved | A second backup, offline | **Proposed** |
| Several holders, *k* of *n* | Saved | Saved | Holders to choose and keep | Later option, for valuable accounts |
| Zero-knowledge proof of the seed | — | Saved, if the seed was never exposed | Minutes of proving, megabytes (section 9) | Last resort only |

### 11.4 Recovery under other families of mathematics

The recovery root is a Merkle tree over `hash(scheme ‖ key)` leaves from **different families**, so that one mathematical break does not take everything:

| Leaf | Family | Why | Size when used |
|---|---|---|---|
| SLH-DSA-SHA2-128s | Hash functions only | The most conservative assumption that NIST standardized | Signature 7,856 B; signing 0.87 s here, acceptable once |
| ML-DSA-65 | Module lattices | Faster, standardized, another family than the hash | 3,309 B |
| Later: FN-DSA (Falcon) | NTRU lattices | When FIPS 206 is final | — |

- **Hiding:** a leaf is a hash; the keys stay unknown until used. The root is 32 bytes.
- **A leaf can be used only if its scheme is still active** at that height: a broken family cannot serve as recovery.
- **Measured:** a proof for 65,536 leaves is 512 bytes and verifies in 71 µs. Two to eight leaves are enough for a person.

### 11.5 Emergency migration, without trusting what broke

| Account | Path if its scheme breaks | Relies on the broken scheme? |
|---|---|---|
| With a recovery root | Recovery under another family (11.4) | **No** |
| Hashed key never revealed, no root | **Commit, then reveal:** first a commitment to the migration, from an account that is safe, then the key and signature. A forger who sees the key arrives too late | Only at reveal, when the commitment already binds the outcome |
| Key already revealed, no root | A zero-knowledge proof of the seed, or the account is frozen | Not with a proof. A freeze is a governance decision, not a technical one |
| **Today's test accounts** (address = Ed25519 key) | Abandoned: they hold nothing of value | — |

- **The switch itself must not rely on what broke.** A scheme is refused from a height set by a protocol release. That release, and the producer's blocks after it, need a signature that still holds: **the authority's key must be hybrid or post-quantum before any emergency,** not during one.
- **No remote kill switch:** a key able to stop all accounts would be a target worse than the break.

### 11.6 Post-quantum checkpoints: what they guarantee, and what not

A checkpoint is the authority's SLH-DSA signature over `(chain id, height, block hash, state root)`, published with releases.

**Guaranteed,** if BLAKE3 resists collisions and SLH-DSA holds: every block, transaction and receipt up to that height is the one the authority checkpointed. A forged history would need a hash collision. A new node checks the hash chain back from the checkpoint, and does not rely on old Ed25519 signatures.

**Not guaranteed:**

- **That the history was honest.** It is the history the authority signed. A stolen authority key certifies a thief's chain.
- **That nothing was forged before the checkpoint.** If Ed25519 broke before it was made, forged transactions could be inside. Checkpoints must be made regularly **before** any break, and their schedule is part of the design.
- **Blocks after the last checkpoint** rest on classical signatures until the next one.
- **Where a new node gets the checkpoint.** It must come with the release, or from a source it already trusts: weak subjectivity, stated.
- **The correctness of state transitions.** Nodes still re-execute; a checkpoint fixes bytes, not their meaning.

**Receipts:** after a break, a receipt's own Ed25519 signature proves nothing. What still proves it is its **inclusion under a checkpointed block** (RFC 0007 locates transactions).

### 11.7 Costs that are bounded and the same on every node

| Rule | Why |
|---|---|
| A **weight per scheme**, from measured verification on reference hardware, with margin. In units of one Ed25519 verification: ML-DSA-44 ≈ 1.3, ML-DSA-65 ≈ 2, SLH-DSA-128s ≈ 8, SLH-DSA-128f ≈ 24 (this laptop's ratios; to be measured on the producer's class) | Deterministic: the weight depends on the scheme only, never on the data |
| A **block budget** in units | At one block a second, a 200 ms budget is about 1,450 ML-DSA-44 transactions, or 235 SLH-DSA-128s signatures |
| **Sizes checked before any work:** scheme known and active, exact signature and key sizes, proof depth ≤ 16 | An invalid transaction costs a length check |
| **At most two signatures** per transaction (`all_of`), and SLH-DSA only for recovery and the authority | Bounds the worst case per transaction |
| The same checks at the **mempool and forwarding** as at block validation, with a per-sender cap | Denial of service stops at the edge |
| Nothing found later is **retried with another scheme** | No hidden extra work, and no downgrade |

### 11.8 The choices, provisionally

| Question | Alternatives weighed | Provisional choice | Main reason |
|---|---|---|---|
| Account keys | Static hashed key; **a key per nonce**; stateful hash-based keys (XMSS); script trees as in BIP-360 | **A key per nonce, ML-DSA**, hashed | Exposure of seconds, no wallet state, no one-time scheme |
| Recovery | None; same seed; **independent seed**; *k* of *n*; zero-knowledge | **Independent seed**, *k* of *n* later | One failure does not take everything |
| Recovery families | One; **two or more** | SLH-DSA and ML-DSA | One mathematical break does not take everything |
| Emergency | Freeze; commit-reveal; zero-knowledge; **precommitted recovery** | **Recovery first,** commit-reveal second | Neither relies on the broken scheme |
| History | Signatures alone; **authority checkpoints**; post-quantum finality votes (SIMD-0772) | **SLH-DSA checkpoints** | One authority today; votes need many validators |
| Costs | Fees only; **weights and a block budget** | **Weights** | Deterministic, and refuses before work |

Every one of these is for the RFC to accept or change, after the v0.5 freeze. None is implemented.

## 12. The post-quantum channel, implemented and not merged

On 2026-12-17 the owner approved C7 for the private channel only. In its pull request, not merged, the channel offers X25519MLKEM768 and nothing else, at both ends, and refuses classical peers at the handshake. Its authentication stays classical: the certificate and the statement are ECDSA and Ed25519. **This protects recordings, not identities.** Results are in the transport's pull request.

## 13. The order of work

The foundations fix it, and this document changes only its first step's urgency:

1. **Implemented for the private channel, not merged** (section 12). Provider endpoints and forwarding would follow by the same decision, each approved on its own.
2. Finish what is open: #303 and amendment #304 (RFC 0007), the storage schema they bring, and the RFC 0006 implementation. **Then lock protocol v0.5** and the RPC that goes with it, as the baseline.
3. The RFC for tagged keys and signatures (C1 to C5, C8, C9), with vectors before code, against v0.5. **Sections 8 to 11 are its starting material:** the scheme registry, activation by height, stable account ids, hashed addresses, per-transaction keys, recovery roots and checkpoints.
4. Measurements on the producer's class of hardware (C6), with the sizes of section 3.
5. Implementation behind the accepted RFC, then a lock, then the wallet (S2).

**Nothing here may jump that order.** A post-quantum change to a transaction, a block, a receipt or an address before step 3 is a change to a locked surface without an RFC.

## Cryptographic agility statement

This document introduces no cryptography. The measurements used OpenSSL 3.5.5 through Node.js, outside the repository, which gains no dependency. Steps 1 and 3 each name their libraries when proposed.
