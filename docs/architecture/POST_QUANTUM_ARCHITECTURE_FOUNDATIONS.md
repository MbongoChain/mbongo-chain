# Post-quantum cryptographic architecture: foundations

| | |
|---|---|
| **Status** | **PROPOSED, NON-NORMATIVE.** The baseline for the workstream `POST_QUANTUM_CRYPTOGRAPHIC_ARCHITECTURE`. It authorizes no implementation and changes no protocol surface. The MVP's cryptography is unchanged |
| **Date** | 2026-12-14, against `dev` `66d0b6bd` |
| **Tracks** | #248 |
| **Leads to** | An RFC for scheme-tagged keys and signatures, under [`RFC_PROCESS.md`](../RFC_PROCESS.md). Only that RFC, once accepted, can change a locked surface |

## 1. Why foundations first

Nothing in MbongoChain is quantum-resistant today. The operator guide and section 10.1 of
[`S3_AUTHENTICATED_FORWARDING_PROPOSAL.md`](S3_AUTHENTICATED_FORWARDING_PROPOSAL.md) say so. A signature
scheme cannot simply be swapped: the formats assume Ed25519 in a dozen places. This document records those
assumptions, from the code, and the constraints any post-quantum design must meet. It chooses no algorithm.

## 2. Where the current cryptography is assumed

Every item below was read at `66d0b6bd`.

### 2.1 Chain records: consensus

| Surface | Today | Where |
|---|---|---|
| Address | The raw 32-byte Ed25519 public key. No hash, no version and no scheme tag | `mbongo-core/src/primitives.rs` (`Address(pub [u8; 32])`) |
| Transaction signature | `[u8; 64]`. It covers `"mbongo-tx:v2"` ‖ `chain_id` ‖ SCALE(fields) (RFC 0006 §2) | `primitives.rs` (`TX_SIGNING_DOMAIN`) |
| Block signature | `Block.producer_signature: [u8; 64]`. It covers BLAKE3(`"mbongo-block:v1"` ‖ `chain_id` ‖ SCALE(header)) | `primitives.rs` (`BLOCK_SIGNING_DOMAIN`) |
| Receipt signature | `[u8; 64]`, over the receipt hash, **with no domain tag and no `chain_id`** | `mbongo-core/src/receipt.rs` |
| Verification | One function, `verify_ed25519_strict(&[u8;32], &[u8], &[u8;64])`. No dispatch by scheme | `mbongo-core/src/crypto.rs` |
| Hashes | BLAKE3 throughout. Tx and block hashes are taken over the encoding **with the signature in it** | `mbongo-node/src/backend.rs`, `mbongo-core/src/*` |
| Versioning | Transactions, block headers and blocks have **no version field**. Receipts (`version: u8 = 1`) and compute tasks (`COMPUTE_TASK_VERSION = 1`) do | `primitives.rs`, `receipt.rs`, `compute_task.rs` |
| Genesis | `mbongo-genesis:v1`: exactly one authority, which must be a canonical, non-weak Ed25519 point | `mbongo-core/src/genesis.rs` |
| State | Keys are `(kind, [u8; 32])` | `mbongo-core/src/state.rs` |

### 2.2 Off-chain and transport

| Surface | Today | Note |
|---|---|---|
| P2P | libp2p noise. The peer identity is Ed25519, and the key exchange is X25519 | `mbongo-network/src/p2p.rs`, `node_key.rs` |
| Forwarding | rustls 0.23 with `ring`, TLS 1.3, mutual certificates, pins `certificate_sha256` | `mbongo-node/src/forward_config.rs`. The field name ties the file format to SHA-256 |
| Compute HTTP authentication | Signed with the executor's chain key, verified **non-strictly** | `mbongo-compute/src/identity.rs`, `mvp/auth.rs`, `provider/auth.rs` |
| Confidential compute | X25519, XChaCha20-Poly1305, BLAKE3 `derive_key` | `mbongo-compute/src/confidential/` |
| SDK | `@noble/curves` (ed25519) and `@noble/hashes` (blake3). It repeats the 32/64 sizes, and has a strict verifier of its own | `sdk/typescript/src/*` |

### 2.3 Size limits that a post-quantum signature meets

| Limit | Value | Where |
|---|---|---|
| Forward request and response | 64 KiB | `mbongo-network/src/server.rs`, `mbongo-node/src/forwarder.rs` |
| P2P frame | 16 MiB (frozen by the v0.4 lock §9) | lock |

For scale, the FIPS 204 and 205 sizes:

| Scheme | Public key (bytes) | Signature (bytes) |
|---|---|---|
| Ed25519 | 32 | 64 |
| ML-DSA-44 | 1,312 | 2,420 |
| ML-DSA-65 | 1,952 | 3,309 |
| ML-DSA-87 | 2,592 | 4,627 |
| SLH-DSA-SHA2-128s | 32 | 7,856 |

A block of many ML-DSA-65 transactions is about 50 times larger in signatures than today.

## 3. What blocks agility

1. **The address is the key.** A larger key cannot be an address without changing every 32-byte state key, or
   without making the address a hash of a tagged key.
2. **Fixed `[u8; 64]` signatures**, SCALE-encoded with no length and no tag, in transactions, blocks and
   receipts. The SDK and the serde helper reject any other length.
3. **No scheme identifier anywhere,** and one verifier with fixed array types.
4. **No version field** on transactions or blocks. Changes so far have used new signing domains and a clean
   version boundary, with no activation height (RFC 0006).
5. **Hashes cover signatures,** so a transaction's identity depends on its signature bytes.
6. **The receipt signature lacks a domain and a `chain_id`**: a gap of its own, worth closing in the same
   format change.
7. **Genesis has one Ed25519 authority,** checked as an Ed25519 point.
8. **Off-chain signatures reuse the chain key,** and are verified non-strictly.
9. **Size limits** are set for 64-byte signatures (64 KiB forward requests).
10. **The baseline must be locked first.** This no longer blocks: [`PROTOCOL_LOCK_v0.5.md`](../specs/PROTOCOL_LOCK_v0.5.md)
    has been in force since 2027-01-01, and a post-quantum format change would be proposed against it.
    `docs/INDEX.md` and the node's constant `PROTOCOL_AUTHORITY`, which were behind the code when this
    was written, now name v0.5.

## 4. Constraints on any design

These are requirements for the future RFC. They are not decisions taken here.

- **C1 Agility.** Every public key and every signature carries a scheme identifier from one registry.
  [`WALLET_KEYSTORE_V1.md`](WALLET_KEYSTORE_V1.md) already reserves `ml-dsa-44/65/87`, `slh-dsa-sha2-128s`
  and `hybrid-ed25519+ml-dsa-65`. The registry should be shared, not duplicated.
- **C2 One signature interface.** A single verify entry point, dispatching by identifier, with explicit maximum
  sizes per scheme. Ed25519 keeps its strict rules (canonical R, s and A, no small order), and the shared
  vector `test-vectors/signature/ed25519-strict-v1.json` keeps passing in Rust and in the SDK.
- **C3 Address compatibility.**
  - Existing 32-byte addresses stay valid, and keep meaning "this Ed25519 key".
  - A new scheme needs an address rule that is domain-separated from them. For example, a 32-byte hash of
    the scheme identifier and the key, so that state keys stay 32 bytes.
  - The RFC must state how an address reveals, or does not reveal, its scheme, and how a collision between
    the two classes is excluded.
- **C4 Protocol versioning.**
  - A new transaction or block format takes new signing domains (`mbongo-tx:v3`, `mbongo-block:v2`).
  - It is either a clean version boundary, as RFC 0006 was, or a scheme declared in a new genesis schema. It
    is never a silent reinterpretation of v2 bytes.
  - Whether old and new formats coexist on one chain is an explicit decision of the RFC.
- **C5 Migration.**
  - Moving an account from an Ed25519 key to a post-quantum key needs a signed link from old to new, made
    while Ed25519 is still trusted.
  - The design must say what happens to accounts whose owners never migrate.
  - The single genesis authority needs a rotation path.
- **C6 Sizes.** Raise or restructure the 64 KiB forward limit and the block size accounting before allowing
  large signatures, measured against S4-class hardware. A6's CPU envelope already shows that the producer
  is sensitive here: signature verification cost must be measured, not assumed.
- **C7 Transport separately.**
  - Hybrid key exchange for TLS (for example X25519MLKEM768) and post-quantum certificates are a transport
    change, independent of the chain format.
  - In this stack they need a crypto provider other than `ring` (such as `aws-lc-rs`). That is a dependency
    decision, and needs its own approval.
  - The pin field `certificate_sha256` should become a tagged digest in the next schema of those files.
- **C8 Hybrid first is an option, not a default.**
  - Hybrid Ed25519 + ML-DSA signatures keep classical security if the lattice scheme fails, at the cost of
    size.
  - The RFC weighs hybrid against pure ML-DSA, and records why.
- **C9 No home-made cryptography.** Only reviewed implementations, pinned. The RFC lists each library and its
  provenance (RFC_PROCESS cryptographic agility statement).

## 5. Work, in order

Each step needs its own authorization:

1. Lock protocol v0.5, the current format, as the baseline the RFC changes.
2. The RFC for scheme-tagged keys and signatures (C1–C5, C8, C9), with test vectors before code.
3. Measurements on S4-class hardware: verification cost and block sizes per candidate scheme (C6).
4. A transport proposal (C7), separate from the chain RFC.
5. Implementation behind the accepted RFC; then the wallet and keystore (S2), which wait for it.

## 6. Cryptographic agility statement (RFC_PROCESS)

This document introduces no cryptography and changes none. It names algorithms only to size the problem.

