# Mbongo Labs: strategic vision and brand architecture

| | |
|---|---|
| **Status** | **PROPOSED, NON-NORMATIVE.** A record of the owner's long-term strategic vision and a proposed corporate identity. It authorizes no implementation, adds no roadmap and changes no protocol, specification, name or code |
| **Date** | 2026-12-15, against `dev` `36888ab6` |
| **Defers to** | [`VISION_v2.md`](../VISION_v2.md) on project vision and scope, and to every other authority in [`INDEX.md`](../INDEX.md) on its own subject. Where this document and an authority disagree, the authority wins |
| **Changes nothing in** | Repository, organization, crate, package, protocol, network or token names; [`PROTOCOL_LOCK_v0.4.md`](../specs/PROTOCOL_LOCK_v0.4.md); any RFC; the MVP scopes; the private-network deployment |

## 1. Corporate identity

| Name | What it designates | Status |
|---|---|---|
| **Mbongo Labs** | The proposed corporate identity of the organization behind the project | **Proposed name only.** No legal registration, incorporation or trademark clearance is claimed or implied |
| **MbongoChain** | The blockchain protocol and its foundational technology: this repository, its node, SDK and specifications | Unchanged. It remains the protocol's name |

**Tagline (proposed):** *Infrastructure for the intelligent economy.*

**Mission (proposed):** build open, secure, verifiable and decentralized infrastructure at the intersection of
blockchain, artificial intelligence, distributed computing and post-quantum cryptography.

Adopting the corporate identity renames nothing. `MbongoChain/mbongo-chain`, the `mbongo-*` crates,
`@mbongo/sdk`, protocol strings, network names such as `mbongo-private-1` and the MBO unit keep their names.
Any future rename is a separate decision. Where it touches a locked surface, it needs an accepted RFC
([`RFC_PROCESS.md`](../RFC_PROCESS.md)).

The mission is consistent with [`VISION_v2.md`](../VISION_v2.md) §1: "infrastructure for verifiable
compute", with work executed off-chain and anchored on-chain. "Decentralized" describes the destination.
The path there is progressive and starts from a single authority
([`DIRECTION_C_PROGRESSIVE_DECENTRALIZATION.md`](../architecture/DIRECTION_C_PROGRESSIVE_DECENTRALIZATION.md)).

## 2. Long-term technological vision

Over time, the infrastructure should let humans, enterprises and autonomous AI agents access, contribute and
exchange computational resources.

VISION_v2's principles P1–P8 bound this vision and are not relaxed by it. In particular:
- the chain executes no workload and has no general-purpose VM (P1, P2);
- verification is deterministic (P3);
- the chain does not schedule (P7);
- no claim is made beyond its evidence (P5);
- protocol change happens only by RFC (P8).

Autonomous agents are clients or providers like any other. Any agent-specific protocol capability would need an
accepted RFC.

## 3. Strategic domains and where each stands

Every claim below is classified into one of four categories:

| Category | Meaning |
|---|---|
| **Implemented** | Merged on `dev` and covered by CI evidence |
| **Experimentally validated** | Exercised beyond unit CI with recorded evidence (an acceptance campaign, a lab, a single host), but not in sustained multi-host operation |
| **Approved specification or direction** | An accepted RFC or an approved direction document. Not implemented, or not fully |
| **Future research** | No approval. Recorded as a direction of interest only |

### 3.1 Layer 1 blockchain infrastructure

MbongoChain is its own base-layer chain. It is purpose-built for commitments and receipts: it is **not** a
general-purpose L1 and has no VM (VISION_v2 P2, §6).

- **Implemented:**
  - accounts and transfers;
  - persistent storage;
  - libp2p block sync;
  - receipt anchoring (RFC 0002);
  - compute-task commitment (RFC 0005, locked by `PROTOCOL_LOCK_v0.4`);
  - from RFC 0006, merged on `dev`: chain identity, configurable genesis, signed blocks and a state commitment;
  - mutually authenticated transaction forwarding from followers to the producer
    ([`S3_AUTHENTICATED_FORWARDING_PROPOSAL.md`](../architecture/S3_AUTHENTICATED_FORWARDING_PROPOSAL.md)).
- **Experimentally validated:**
  - forwarding acceptance across isolated network namespaces on one host;
  - the deployment procedure ([`PRIVATE_NETWORK_DEPLOYMENT.md`](../runbooks/PRIVATE_NETWORK_DEPLOYMENT.md)), tested on one machine, then first run on separate machines on 2026-12-15: one producer and two followers.

  That network is private and experimental. This is not sustained multi-host operation, and it is not S4 acceptance.
- **Approved specification or direction:**
  - RFC 0007 (transaction location index), accepted and not implemented;
  - the protocol lock that will freeze the RFC 0006 surfaces;
  - Direction C: researching an independent multi-operator BFT network.
- **Future research:** more open validator participation (Direction C, stage 3).

### 3.2 Verifiable distributed computation

- **Implemented:**
  - signed execution receipts;
  - the generic job contract `mbongo-job:v1`;
  - the provider service and runner;
  - runner containment on Linux;
  - the conformance suite on Linux and Windows CI;
  - secure client transport;
  - a hardware-attestation adapter for AMD SEV-SNP, without live hardware evidence yet
    ([`compute-hardware-attestation-adapter.md`](../architecture/compute-hardware-attestation-adapter.md)).
- **Experimentally validated:** the released MVP path passed its 20-job acceptance campaign on a reference host
  ([`MVP_D_ACCEPTANCE.md`](../product/MVP_D_ACCEPTANCE.md)). The `mvp-v0.1.0` release is now superseded and must
  not be deployed ([`MVP_v0.1.0_RELEASE.md`](../product/MVP_v0.1.0_RELEASE.md)).
- **Approved specification or direction:** VISION_v2 §7, with milestones and gates in
  [`GENERAL_PURPOSE_COMPUTE_PROPOSAL.md`](../architecture/GENERAL_PURPOSE_COMPUTE_PROPOSAL.md):
  - contract-driven technical verification T0–T2;
  - capability discovery;
  - workflows;
  - attested confidential execution T4.
- **Future research:**
  - open assignment and redundancy (T3), which needs an RFC;
  - succinct proofs (T5).

### 3.3 CPU and GPU resource utilization

- **Implemented:** CPU execution: the pinned llama.cpp worker
  ([`MVP_CPU_INFERENCE_WORKER.md`](../product/MVP_CPU_INFERENCE_WORKER.md)) and the runner.
- **Approved specification or direction:** GPU execution adapters (VISION_v2 §7 step 8). Each needs its own
  approved gate. No GPU backend exists.

### 3.4 AI inference and agent infrastructure

- **Implemented:** inference under the frozen `mbongo-infer:v1` contract
  ([`MVP_INFERENCE_CONTRACT_v1.md`](../product/MVP_INFERENCE_CONTRACT_v1.md)). It uses one pinned runtime, one model
  identified by hash, and repository profiles.
- **Approved specification or direction:**
  - multi-step and agent workflows (VISION_v2 §1, §7 step 6);
  - runtime and model independence through runtime adapters (GPC §1.3, layer L2).
- **Future research:** autonomous agents as economic participants that buy and sell compute.

### 3.5 Distributed memory and RAM resources

- **Future research only.** VISION_v2's scope does not cover it. Making it part of the project's scope would need
  a separately reviewed vision amendment, and any protocol aspect would need an RFC. It is not part of any MVP.

### 3.6 Distributed storage

- **Implemented:** what the chain stores is commitments, receipts and state (VISION_v2 P4). The private data plane
  holds job inputs and results off-chain
  ([`compute-privacy-data-plane.md`](../architecture/compute-privacy-data-plane.md)).
- **Future research only:** a distributed storage network. The same conditions as §3.5 apply.

### 3.7 Post-quantum cryptographic security

- **Implemented:** none. Nothing in MbongoChain is quantum-resistant today. Signatures are Ed25519, verified under a
  strict definition (RFC 0006 §3).
- **Approved specification or direction:**
  - the post-quantum foundations
    ([`POST_QUANTUM_ARCHITECTURE_FOUNDATIONS.md`](../architecture/POST_QUANTUM_ARCHITECTURE_FOUNDATIONS.md),
    PROPOSED, #248) record where Ed25519 is assumed and the constraints a design must meet;
  - the keystore design reserves post-quantum identifiers (PROPOSED, deferred).

  The next step is an RFC for scheme-tagged keys and signatures, under the existing governance.

### 3.8 Economic coordination and settlement of computational resources

- **Implemented:** none beyond test balances. No MBO monetary policy is decided (RFC 0004 §12, §13; RFC 0003 is
  research). Metering stays in the private data plane (GPC, D14).
- **Approved specification or direction:** pricing and settlement come last in VISION_v2 §7 (step 11). They need an
  accepted RFC.
- **Future research:** open markets for compute among humans, enterprises and agents.

## 4. Strategic inspiration

[FLOP Network](https://flop.finance/intro/) is an external source of strategic inspiration for the emerging
economy of autonomous AI agents and computational resources. It is cited as inspiration only:
- this document does not describe, adopt, copy or depend on its architecture, specifications or mechanisms;
- MbongoChain's architecture remains its own, decided by the documents in [`INDEX.md`](../INDEX.md) and changed
  only through their processes.

## 5. Execution priorities

The owner's priorities, in order. They are **strategic directions, not authorization to implement new
features**. Each step still passes its own gate, and protocol changes need an accepted RFC.

1. **Operate the existing private-network MVP**
   ([`MVP_v0.2_NETWORK_READINESS.md`](../product/MVP_v0.2_NETWORK_READINESS.md),
   [`PRIVATE_NETWORK_DEPLOYMENT.md`](../runbooks/PRIVATE_NETWORK_DEPLOYMENT.md)).
2. **Execute actual transactions and Compute workloads** on that network.
3. **Progress toward post-quantum capabilities** under the existing governance process (§3.7).
4. **Evaluate Brok AI as an initial AI workload, using supported execution capabilities.** Brok AI is not defined
   in this repository. Today it fits only if it can be expressed as a model pinned by hash, run by the pinned
   llama.cpp runtime under `mbongo-infer:v1` with a profile. A different engine waits for a runtime-adapter gate
   (GPC §1.3, L2). Under the infrastructure-first scope (GPC §1.4, D15), MbongoChain builds no Brok-specific
   feature.
5. **Progressively evaluate distributed GPU, memory and storage resources:** GPU under its approved direction,
   memory and storage as research (§3.3, §3.5, §3.6).

This list orders attention. It does not replace the order in VISION_v2 §7 or the gates of the documents it cites.

## 6. What this document does not do

- It renames nothing: no repository, organization, crate, package, protocol, network or token.
- It claims no legal registration, incorporation or trademark clearance for "Mbongo Labs".
- It adds no roadmap, milestone, date or implementation gate, and authorizes no implementation.
- It changes no protocol surface, specification, RFC, code, dependency or the private-network deployment.
- It does not widen VISION_v2. Domains outside VISION_v2 (§3.5, §3.6) stay research until a separately reviewed
  vision amendment says otherwise.
