# Post-quantum readiness: where each identity and record stands, measured

| | |
|---|---|
| **Status** | **PROPOSED, NON-NORMATIVE** (2026-12-17). Changes no format, no consensus rule and no dependency. Authorizes no implementation |
| **Builds on** | [`POST_QUANTUM_ARCHITECTURE_FOUNDATIONS.md`](POST_QUANTUM_ARCHITECTURE_FOUNDATIONS.md) (its constraints C1 to C9 and its order of work), research issue #248 |
| **Adds** | Measurements of the NIST standards on one computer, what they mean for this chain, the place of confidential compute, and a decision for each surface |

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
| **Private channel** (consumer to provider or verifier, through a gateway) | TLS 1.3, X25519, `ring` | **First to move.** X25519MLKEM768 costs 1.2 KB each way and no time. It needs `rustls` with `aws-lc-rs`: the dependency decision that C7 reserves, which needs its own approval. Once taken, the channel requires the hybrid group, and its signed statement says `channel: TLS1.3+X25519MLKEM768`, which an older client refuses: no silent downgrade |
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

## 7. The order of work

The foundations fix it, and this document changes only its first step's urgency:

1. **Now, needing only a dependency decision:** hybrid ML-KEM for the private channel and the provider endpoints (C7). No format or consensus change. **Recommended first,** because it is the only exposure that is active.
2. Finish what is open: #303 and amendment #304 (RFC 0007), the storage schema they bring, and the RFC 0006 implementation. **Then lock protocol v0.5** and the RPC that goes with it, as the baseline.
3. The RFC for tagged keys and signatures (C1 to C5, C8, C9), with vectors before code, against v0.5.
4. Measurements on the producer's class of hardware (C6), with the sizes of section 3.
5. Implementation behind the accepted RFC, then a lock, then the wallet (S2).

**Nothing here may jump that order.** A post-quantum change to a transaction, a block, a receipt or an address before step 3 is a change to a locked surface without an RFC.

## Cryptographic agility statement

This document introduces no cryptography. The measurements used OpenSSL 3.5.5 through Node.js, outside the repository, which gains no dependency. Steps 1 and 3 each name their libraries when proposed.
