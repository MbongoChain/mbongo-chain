# Next phase: SEV-SNP attestation of the provider and the verifier

| | |
|---|---|
| **Status** | **PLAN** (2026-12-18). Prepares work; implements nothing. Authorizes no purchase, no provisioning, no protocol change, no merge |
| **Scope** | SEV-SNP evidence for **both** roles: the chain and the report as our verifier checks them today, **VCEK and VLEK** endorsement, and the **independent verifier running inside an attested guest**. Not in scope: GPU or other accelerators, storage, marketplace, TDX (a later phase, [feasibility §8](CONFIDENTIAL_EXECUTION_FEASIBILITY.md#8-order-of-work) item 6) |
| **Builds on** | [`CONFIDENTIAL_EXECUTION_FEASIBILITY.md`](CONFIDENTIAL_EXECUTION_FEASIBILITY.md) (platforms, binding choice C, residual risks), [`compute-hardware-attestation-adapter.md`](compute-hardware-attestation-adapter.md) and `crates/mbongo-compute/src/confidential/snp.rs` (the verifier), [`GATEWAY_CONFIDENTIAL_COMPUTE.md`](GATEWAY_CONFIDENTIAL_COMPUTE.md) (the hybrid channel the evidence will be bound to) |
| **Governance** | No consensus, genesis, RPC or wallet change. The normalized evidence (`hardware-attestation-v1`) is a non-consensus contract; any field added to it gets a new contract version, stated in its PR. The v0.5 freeze, the RFC sequence and #304 are untouched. Crypto-agility rules of `POST_QUANTUM_ALIGNMENT.md` §11 (#355, not merged) apply: every algorithm is named, nothing falls back silently, verification cost is bounded before any work |

Claims below about our code come from reading it at `0a31639`. Claims about the `sev` crate come from reading `sev 8.0.0` as locked (`src/certs/snp/chain.rs`, `src/firmware/guest/types/snp.rs`). Claims about AMD's formats come from AMD's VCEK/VLEK certificate and KDS specification (57230) and the SEV-SNP firmware ABI as summarized in those sources; **each one is re-read against the AMD document before the code that depends on it is written.**

## 1. What the verifier checks today, and what it does not

`verify_chain_and_signature` (stage 1) then `check_platform_policy` (stage 2):

| Checked | How |
|---|---|
| ARK pinned per product (Milan, Genoa, Turin), named in the K trust policy by digest, revocable there | `snp.rs`, `trust.live_anchor` and `ark_digest` |
| ARK → ASK → VEK signatures; VEK → report signature (ECDSA P-384, SHA-384) | `sev` crate, `Chain::verify` and `(&Chain, &AttestationReport)::verify` |
| `REPORT_DATA` = SHA-512 over the K challenge and the environment key | `report_data_binding` |
| Debug, migration, SMT, VMPL, report version, guest SVN, chip denylist, measurement allowlist and revocation, minimum TCB on `reported_tcb` and `current_tcb`, validity window, VEK X.509 validity | stage 2 |

**Findings, from that reading:**

| # | Finding | Consequence | Severity for a live trial |
|---|---|---|---|
| F1 | **The VEK certificate's TCB is not compared with the report's `reported_tcb`.** The `sev` crate checks signatures only; it does not read the certificate's extensions, and neither do we | The minimum-TCB check reads a value **signed by a key whose own TCB is never checked.** Should a VCEK private key of an older, vulnerable TCB ever be extracted (the class of RMPocalypse-type firmware breaks, feasibility §5), it could sign a report claiming a current TCB and pass. AMD derives a distinct VCEK per TCB precisely so that this comparison can be made | **Blocking.** Fix before any live guest |
| F2 | **The certificate's hardware ID is not compared with the report's `chip_id`** | The chip denylist reads a claim, not the certified identity. Same precondition as F1 | **Blocking**, with F1 |
| F3 | **The report's `SIGNING_KEY` field (VCEK, VLEK or none) is not read** | Today a VLEK report fails the chain (no ASVK pinned) and a report with `MASK_CHIP_KEY` has a zero signature and fails: **refused, safe.** Once VLEK exists, the field must agree with the certificate type, or a mix-up becomes possible | Must accompany VLEK (§2) |
| F4 | **No certificate revocation list.** AMD publishes CRLs for ASK and ASVK; only revoking the whole ARK in the K trust policy exists | A revoked ASK, or a revoked VLEK, would still be accepted | Should be fixed before a trial; offline CRL, no network in the verifier |
| F5 | **No size bound on `vcek_der` before decoding** (the envelope's own limit applies, not one for the certificate) | Bounded only by the envelope; §11.7 of the PQ design asks for sizes checked before any work | Low; one constant |
| F6 | The report signature, the VEK and the AMD roots are **ECDSA P-384: classical.** Attestation is not post-quantum | A quantum adversary **at the time of the check** could forge evidence. Recorded traffic stays protected by the hybrid channel, not by attestation | Stated, not fixable by us: AMD's choice. The normalized evidence will name the algorithm (§5) |

**Test vectors without hardware:** the `sev` crate's own test data includes a real Milan report and its VCEK (`tests/certs_data/report_milan.hex`, `vcek_milan.der`, Apache-2.0). F1, F2, F3 and F5 can be tested offline against real bytes, including negative controls (a VCEK of another TCB or chip, made by changing the extension and re-signing under a test root in a test-only verifier, never the production one).

## 2. VCEK and VLEK

| | VCEK | VLEK |
|---|---|---|
| Derived from | The chip's secret and its TCB | A key AMD issues to a cloud provider, loaded into the security processor wrapped ("hashstick") |
| Chain | ARK → ASK → VCEK | ARK → **ASVK** → VLEK |
| Identifies the chip | **Yes** (hardware ID in the certificate, `chip_id` in the report) | **No.** The certificate names the cloud, not a chip; the report's chip ID can be masked |
| Who can obtain a certificate | Anyone, from AMD's key distribution service, by chip ID and TCB | The cloud provider |
| Where it is the only choice | — | AWS shared tenancy (feasibility §2) |

**Alternatives:**

| | What | For | Against |
|---|---|---|---|
| A | VCEK only, VLEK refused (today) | Simplest; chip identity always known | AWS shared tenancy unusable |
| **B** | **VCEK, and VLEK only where a policy allows it**, off by default; the field F3 must agree with the certificate; separate pinned ASVK per product with its own trust-anchor id; the normalized evidence records which key signed | Opens AWS shared tenancy for a workload that accepts it; the consumer's policy (J) decides | One more root per product; no chip identity under VLEK |
| C | VLEK only | — | Excludes owned hardware and every other cloud |

**Proposed: B,** with VLEK disabled by default and never accepted for the **independent verifier's independence check** (§3): under VLEK with a masked chip ID, nothing shows that the provider and the verifier ran on different chips.

## 3. The independent verifier inside an attested guest

Today (G3) the verifier re-executes a job and signs a report with its chain key; its independence is a second operator. Running it in a confidential guest adds **what** ran and **where**, under the same rules as the provider.

**How a verdict is tied to the guest:**

| Alternative | Holds | Weakness |
|---|---|---|
| A. The chain key lives in the guest | The operator cannot sign outside it | The chain key is then lost with the guest: rotation and recovery collide with PQ §11's key lifecycle |
| **B. The chain key stays with the operator; the guest makes a verdict key at boot, and the attested report carries its hash in `REPORT_DATA`; the chain key signs a statement naming it** (as the encryption identity does today) | Verdicts checkable later by anyone, from the report and the evidence kept beside them | Evidence must be stored with each verdict (a report of 1,184 bytes and a certificate of about 1.4 KB) |
| C. Only the live channel is attested (exporter binding, feasibility §4 C) | The consumer knows where its question went | A third party reading the verdict later has nothing to check |

**Proposed: B for verdicts, and C for the consumer's channel,** both. The verdict key is named with its scheme (Ed25519 today), so that a post-quantum scheme can follow under §11 of the PQ design.

**Independence, stated as a rule the consumer and G3 check:**

1. Provider and verifier evidence both pass the strict policy.
2. **Different chips, shown:** both VCEK-signed with different hardware IDs, **or** different families (SNP and, later, TDX). A VLEK on either side does not satisfy this.
3. Different operators, as today.
4. Each measurement equals the reproducibly built image for its role (CE-5).
5. The verifier's guest keeps the G3 replay environment (AVX2 pinned); whether the platform exposes the same CPUID set is checked in the trial, not assumed.

## 4. Work items

Ordered; each names its test and whether it needs hardware.

| # | Item | Test | Hardware |
|---|---|---|---|
| S1 | **F1, F2:** read the VEK's TCB and hardware-ID extensions; require equality with `reported_tcb` and `chip_id` (VCEK) | Real Milan vectors pass; a changed TCB or chip ID fails; negative-control verifier that skips the check is caught | No |
| S2 | **F3:** read `SIGNING_KEY`; VCEK field with a VCEK certificate only; `NONE` and reserved refused | Vectors; mutated field | No |
| S3 | **F5:** bound the certificate size before decoding | Oversized input refused before parsing | No |
| S4 | **F4:** offline CRL per product, pinned in the trust policy with a dated update procedure; no network access in the verifier | A revoked serial is refused | No |
| S5 | **VLEK (option B),** default off: ASVK pins, `allow_vlek`, the key type in the normalized evidence (new contract version) | Chain and field checks with test roots; the default refuses | No to write; AWS to run |
| S6 | **Exporter binding** for both roles (feasibility §4 C); the consumer refuses to write before the evidence check | Reference verifier; a relay that ends TLS is refused | No |
| S7 | **Verdict key in `REPORT_DATA`** (§3 B) and the independence rule | Reference verifier; same-chip and VLEK cases refused | No |
| S8 | **Reproducible image** for each role and its launch digest (CE-5) | Two builds, one digest | No |
| S9 | **Live trial** (CE-6 to CE-12): two guests, one per role | Plan's hardware tests | **Yes; owner approval of the cost** (about $2 for four hours, feasibility §7) |

S1 to S3 are small and close real gaps in code already merged; they can go first, in one PR, under the K-HW workstream (#144). S4 to S8 follow; none needs hardware or paid infrastructure.

## 5. Cost and agility

- **Bounded verification:** one report of exactly 1,184 bytes, a certificate under a fixed size (S3), two certificate signatures and one report signature, all ECDSA P-384. Fixed cost, checked sizes first (PQ design §11.7).
- **Named algorithms:** the normalized evidence will carry the report's signature scheme (`ecdsa-p384-sha384`) and the endorsement key type (VCEK or VLEK). A future scheme is a new name, never a silent fallback.
- **Not post-quantum:** attestation authenticity stays classical (F6). The claim made for the hybrid channel (recorded traffic) does not extend to attestation.

## 6. Gaps after this phase, if all of it is built

| Gap | Note |
|---|---|
| No live guest has answered a challenge (#144) | S9 |
| No TDX verifier; the second family | Later phase |
| Physical attacks (interposers) | No mitigation exists in these products; no claim (feasibility §5) |
| The cloud's staff remain host operators when renting | Stated (feasibility §5) |
| Attestation is classical (F6) | AMD's choice |
| AMD's specification read through summaries in this plan | Each format detail re-read against AMD 57230 and the firmware ABI before S1, S2, S4, S5 |

Absence of a source proves nothing; where this plan relies on a summary, it says so.
