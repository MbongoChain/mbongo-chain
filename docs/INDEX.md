# Mbongo Chain Documentation Index

> **If you need to know what Mbongo Chain currently does, read the authority
> map below and nothing else.** The rest of this file catalogues the whole
> documentation corpus, most of which predates the current protocol and
> describes designs that were never built.

---

## Authority map — what is true today

Each row names the one document that decides its subject. Where another
document disagrees with one of these, this table wins.

| Subject | Authority | Status |
|---|---|---|
| Project vision and scope | [`VISION_v2.md`](VISION_v2.md) | NORMATIVE (adopted 2026-11-03) |
| Project vision before 2026-11-03 | [`VISION_v1.md`](VISION_v1.md) | SUPERSEDED (historical record, kept intact) |
| Whether any MBO monetary policy is decided (cap, emission, burn, fees, security budget), and the gates a decision must pass | [`rfcs/0004-mbo-monetary-decision-framework.md`](rfcs/0004-mbo-monetary-decision-framework.md) §12 and §13 | NON-NORMATIVE RESEARCH (draft). Records that no decision is made |
| The first AI inference on the private network: model, timings, resources, task, receipt, and what it does not show | [`product/AI_INFERENCE_DEMONSTRATION_2026-12-16.md`](product/AI_INFERENCE_DEMONSTRATION_2026-12-16.md) | INFORMATIVE (2026-12-16). One run; not a benchmark, not S4 evidence |
| How a follower on a real machine refused a transfer while its producer, on another, was stopped (S4, AC4): what was observed, what "not retained" rests on, and what was not tested | [`product/S4_AC4_PRODUCER_STOPPED_2027-01-02.md`](product/S4_AC4_PRODUCER_STOPPED_2027-01-02.md), scripts in [`scripts/s4/`](../scripts/s4/) | INFORMATIVE (2027-01-02). One run. AC4 is accepted for this scenario; S4 is not |
| What native balances and transfers do today, and which MBO economic features do not exist (fees, staking, rewards, payment for compute) | [`product/NATIVE_BALANCES_AND_MBO_STATUS.md`](product/NATIVE_BALANCES_AND_MBO_STATUS.md) | INFORMATIVE (2026-12-16). Decides nothing; RFC 0006 §6 and RFC 0004 win |
| MBO monetary research: the baseline, policy families, the 100-year model and its studies | [`rfcs/0003-mbo-monetary-policy-security-budget.md`](rfcs/0003-mbo-monetary-policy-security-budget.md) | NON-NORMATIVE RESEARCH (draft) |
| What Mbongo launches first — the MVP: first user, workload, runtime, model, worker, privacy level, provider model, payment, client surface, exit criteria, and the frozen defer list that separates MVP BLOCKING from POST-MVP and PARALLEL RESEARCH | [`product/MVP_v0.1.md`](product/MVP_v0.1.md) | NORMATIVE (FROZEN PRODUCT SCOPE; product decision, non-consensus — every protocol and architecture row above wins on its own subject) |
| Where the project is going after the MVP: general-purpose compute direction, claims vocabulary (E, T0–T5, B, C, S), architectural boundaries, reference workloads, milestones and implementation gates | [`architecture/GENERAL_PURPOSE_COMPUTE_PROPOSAL.md`](architecture/GENERAL_PURPOSE_COMPUTE_PROPOSAL.md) | APPROVED DIRECTION (plan, non-consensus — not a description of what runs today; every other row wins on its own subject; authorises no implementation) |
| How a follower forwards transactions to a producer on another host: mutual TLS on a separate listener, with the options, threats and tests behind it (S3) | [`architecture/S3_AUTHENTICATED_FORWARDING_PROPOSAL.md`](architecture/S3_AUTHENTICATED_FORWARDING_PROPOSAL.md) | ACCEPTED for the private MVP network (2026-12-11 — node architecture; changes no protocol document; holds the revised decision D-2) |
| How a test-network wallet stores one signing key encrypted at rest: the `mbongo-keystore:v1` file format, algorithm registry (with reserved post-quantum identifiers), authenticated metadata, Argon2id bounds, passphrase policy, permissions, atomic writes, vectors and negative tests (S2 B0) | [`architecture/WALLET_KEYSTORE_V1.md`](architecture/WALLET_KEYSTORE_V1.md) | PROPOSED, NON-NORMATIVE, DEFERRED (2026-11-08 — design for review; authorizes no implementation; no protocol signature changes; deferred 2026-12-11 until a post-quantum architecture is approved) |
| Where the chain assumes Ed25519 today, what blocks cryptographic agility, and the constraints a post-quantum design must meet (POST_QUANTUM_CRYPTOGRAPHIC_ARCHITECTURE, #248) | [`architecture/POST_QUANTUM_ARCHITECTURE_FOUNDATIONS.md`](architecture/POST_QUANTUM_ARCHITECTURE_FOUNDATIONS.md) | PROPOSED, NON-NORMATIVE (2026-12-14 — baseline for a future RFC; authorizes no implementation; changes no protocol surface) |
| Which decentralization path the project researches after MVP v0.2: the three stages (single authority, multi-operator BFT research, more open participation), decentralization indicators, gates between stages, and the separation of validators from compute providers | [`architecture/DIRECTION_C_PROGRESSIVE_DECENTRALIZATION.md`](architecture/DIRECTION_C_PROGRESSIVE_DECENTRALIZATION.md) | APPROVED STRATEGIC RESEARCH DIRECTION, NON-NORMATIVE (2026-11-08 — adopts no consensus protocol, validator policy or monetary parameter; RFC 0006, the protocol lock and the MVP v0.2 scope win on their subjects) |
| The proposed corporate identity "Mbongo Labs" (MbongoChain stays the protocol), the owner's long-term strategic vision and domains, each classified as implemented, experimentally validated, approved or future research, and the owner's execution priorities | [`strategy/MBONGO_LABS_VISION.md`](strategy/MBONGO_LABS_VISION.md) | PROPOSED, NON-NORMATIVE (2026-12-15). Authorizes no implementation and renames nothing; VISION_v2 wins on vision and scope |
| What a `ComputeTask` means when it asks for the MVP inference: the `mbongo-infer:v1` `execution_spec` layout, the off-chain job spec and its canonical form and digest, runtime and model artifact identity, the `kaayu-cv-extract:v1` profile (input contract, prompt template, output schema, generation parameters), result canonicalization, the worker validation order and error taxonomy, what the receipt proves | [`product/MVP_INFERENCE_CONTRACT_v1.md`](product/MVP_INFERENCE_CONTRACT_v1.md) | NORMATIVE (APPLICATION CONTRACT, non-consensus — RFC 0005 wins on protocol; implementation in `crates/mbongo-compute/src/inference/`, vectors in `test-vectors/inference/`) |
| The MVP inference profile `kaayu-cv-extract:v2` (superseded for the MVP by v3, still resolvable and reproducible): why v1 was superseded (output larger than its own token budget), the v2 output bounds and 600-token budget, the maximal-output analysis, the v1/v2 diff, real corpus and latency evidence, and what the profile does not promise (no full CV transcription) | [`product/KAAYU_CV_EXTRACT_PROFILE_v2.md`](product/KAAYU_CV_EXTRACT_PROFILE_v2.md) | NORMATIVE (APPLICATION PROFILE, non-consensus — change control CC-1 of `MVP_v0.1.md`; the inference contract and RFC 0005 win; code in `crates/mbongo-compute/src/profiles/`) |
| The active MVP inference profile `kaayu-cv-extract:v3`: prompt-injection hardening (change control CC-2) — what changed (the prompt only), the adversarial and corpus evidence, the latency cost, what it does not promise (no immunity, no accuracy) | [`product/KAAYU_CV_EXTRACT_PROFILE_v3.md`](product/KAAYU_CV_EXTRACT_PROFILE_v3.md) | NORMATIVE (APPLICATION PROFILE, non-consensus — change control CC-2 of `MVP_v0.1.md`; the inference contract and RFC 0005 win; code in `crates/mbongo-compute/src/profiles/kaayu_v3.rs`, vector `test-vectors/inference/kaayu-cv-extract-v3.json`) |
| How the MVP worker executes `mbongo-infer:v1` on CPU: pinned llama.cpp build and model acquisition and verification, worker configuration, start-up checks, profile dispatch, the llama-server request, failure, retry and crash behaviour, privacy, measured performance, the real-model proof, CI strategy | [`product/MVP_CPU_INFERENCE_WORKER.md`](product/MVP_CPU_INFERENCE_WORKER.md) | CURRENT (MVP v0.1 implementation, non-consensus — the inference contract and RFC 0005 win; code in `crates/mbongo-compute/src/cpu_inference/`) |
| How a client uses the MVP: the loopback HTTP front's four routes over the control plane and private data plane, request signing, the `mbongo-mvp` CLI (`submit`, `status`, `result`, `verify`), the client-side verification order and its four separate results (receipt integrity, result integrity, schema conformity, business accuracy `NOT ASSESSED`), error model and exit codes, privacy, retention, the MVP-D handoff | [`product/MVP_HTTP_CLI.md`](product/MVP_HTTP_CLI.md) | CURRENT (MVP v0.1 implementation, non-consensus — RFC 0005, rpc_v0.3 and the inference contract win; code in `crates/mbongo-compute/src/mvp/`, vector in `test-vectors/mvp/`) |
| Whether the frozen MVP path is reliable, fast and private enough to proceed to launch hardening: the 20-job acceptance campaign on the reference host — environment, corpus, procedure, per-job results, reliability, latency percentiles, the recovery case, receipt and result integrity, schema conformity, privacy scans, operational observations, the decision and the MVP-E handoff | [`product/MVP_D_ACCEPTANCE.md`](product/MVP_D_ACCEPTANCE.md) | CURRENT (MVP v0.1 acceptance evidence, non-consensus — measures, never redefines, the documents above; harness `scripts/mvp-d-acceptance.mjs`, corpus `test-vectors/mvp/mvp-d-corpus-v1.json`, evidence `docs/product/evidence/mvp-d/`) |
| Whether the MVP is safe enough to launch, controlled: the threat model, prompt injection (D18 root cause, threat model, profile v3 and the injection screen, adversarial matrix), request-signing review and findings, capabilities, secret inventory, network exposure, dependency licenses and advisories, findings register, accepted risks, launch smoke, decision | [`security/MVP_LAUNCH_SECURITY_REVIEW.md`](security/MVP_LAUNCH_SECURITY_REVIEW.md) | CURRENT (MVP v0.1 launch hardening, non-consensus; test groups `mvp_launch_auth`, `mvp_prompt_injection`, `mvp_launch_ops`) |
| How to operate the controlled MVP launch: boundary, build and provenance, configuration and keys, checklist, startup, health, metrics and alerts, in-memory state, limits, shutdown, incident, key-compromise and privacy-incident procedures, backups | [`product/MVP_LAUNCH_RUNBOOK.md`](product/MVP_LAUNCH_RUNBOOK.md) | CURRENT (CONTROLLED MVP OPERATIONS, non-consensus; tooling `scripts/mvp-launch.mjs`, template `config/mvp-launch.env.example`) |
| What was released as `mvp-v0.1.0`: release identity (tag, release commit, `main`), the runtime contract, the controlled network boundary, limitations, open follow-ups, where the evidence is | [`product/MVP_v0.1.0_RELEASE.md`](product/MVP_v0.1.0_RELEASE.md) | SUPERSEDED (history; do not deploy `mvp-v0.1.0`; build from a verified `dev` commit until the next release) |
| How Kaayu workloads are observed after release (POST-MVP-O1): scope and exclusions, real-data admission, batch plan, per-observation procedure, private evidence layout, observation record, business-quality rubric, failure taxonomy and stop rules, privacy checks, the post-batch decision rule | [`product/POST_MVP_KAAYU_OBSERVATION.md`](product/POST_MVP_KAAYU_OBSERVATION.md) | NORMATIVE PROCESS (observation only, non-consensus; ready, not started; record schema `product/o1/observation-record-v1.schema.json`; agent skill `.claude/skills/mbongochain-kaayu-observation/`) |
| How to integrate with MbongoChain from outside: quickstart on a local network, API and SDK, compute consumer and provider, AI inference, receipt verification, joining a private network as an operator, and an external application | [`integration/README.md`](integration/README.md), examples in [`integration/examples/`](integration/examples/) | INFORMATIVE (2026-12-16). Run as written on Windows. No public network; consumer and provider on two machines not shown |
| Several inference providers and users: isolating the model server, joining as a provider, declared and measured capabilities, the order of work | [`architecture/SECURE_MULTI_PROVIDER_INFERENCE_PROPOSAL.md`](architecture/SECURE_MULTI_PROVIDER_INFERENCE_PROPOSAL.md) | Step 1 implemented (2026-12-16); steps 2 to 5 PROPOSED |
| Frozen protocol surfaces, versioning, and the evidence for the lock | [`specs/PROTOCOL_LOCK_v0.5.md`](specs/PROTOCOL_LOCK_v0.5.md) | NORMATIVE (FROZEN, in force since 2027-01-01; tag `v0.5-devnet-stable` @ `53e5c499`). No published SDK targets it yet |
| Protocol surfaces before RFC 0006 | [`specs/PROTOCOL_LOCK_v0.4.md`](specs/PROTOCOL_LOCK_v0.4.md) | SUPERSEDED (historical record; tag `v0.4-devnet-stable` @ `fcec8ddc`; SDK `@mbongo/sdk` 0.2.0) |
| Protocol surfaces before RFC 0005 | [`specs/PROTOCOL_LOCK_v0.3.md`](specs/PROTOCOL_LOCK_v0.3.md) | SUPERSEDED (historical record, kept intact) |
| JSON-RPC contract | [`specs/rpc_v0.4.md`](specs/rpc_v0.4.md) | NORMATIVE (FROZEN, in force since 2027-01-01 — v0.3 plus the RFC 0006 changes and `get_transaction_location`; what it does not restate is in v0.3) |
| JSON-RPC contract before RFC 0006, and what v0.4 carries over from it | [`specs/rpc_v0.3.md`](specs/rpc_v0.3.md) | SUPERSEDED (FROZEN, kept intact) |
| JSON-RPC contract before RFC 0005 | [`specs/rpc_v0.2.md`](specs/rpc_v0.2.md) | SUPERSEDED (FROZEN, kept intact) |
| Receipt v1 structure | [`specs/RECEIPT_SPEC_v0.1.md`](specs/RECEIPT_SPEC_v0.1.md) | NORMATIVE |
| Receipt anchoring consensus rules | [`rfcs/0002-receipt-anchoring-v0.3.md`](rfcs/0002-receipt-anchoring-v0.3.md) | NORMATIVE (Accepted) |
| Compute task commitment: envelope, `task_id`, rules (k)–(s), task storage | [`rfcs/0005-compute-task-commitment-v1.md`](rfcs/0005-compute-task-commitment-v1.md) | NORMATIVE (Released; locked by PROTOCOL_LOCK_v0.4, carried into v0.5) |
| How protocol changes are proposed and accepted | [`RFC_PROCESS.md`](RFC_PROCESS.md) | NORMATIVE |
| Which changes need an RFC | [`CONTRIBUTION_TIERS.md`](CONTRIBUTION_TIERS.md) | NORMATIVE |
| Contribution workflow | [`../CONTRIBUTING.md`](../CONTRIBUTING.md) | NORMATIVE |
| What counts as engineering proof | [`ENGINEERING_EVIDENCE.md`](ENGINEERING_EVIDENCE.md) | NORMATIVE |
| Receipt anchoring: data model, crypto domains, storage | [`architecture/compute-receipts.md`](architecture/compute-receipts.md) | CURRENT |
| Where customer and model data may exist across Compute; the public-chain / control-plane / private-data-plane boundary | [`architecture/compute-privacy-data-plane.md`](architecture/compute-privacy-data-plane.md) | NORMATIVE (architecture, non-consensus — RFC 0005 wins on protocol) |
| How a client, the control plane, the private data plane and a worker hand private inputs and results to one another | [`architecture/compute-private-data-plane-interface.md`](architecture/compute-private-data-plane-interface.md) | NORMATIVE (architecture, non-consensus — RFC 0005 wins on protocol) |
| What the control plane may and must do between an accepted `ComputeTask` and an anchored receipt; leases, attempts, retry, duplicate handling, receipt relay | [`architecture/compute-control-plane-worker-interface.md`](architecture/compute-control-plane-worker-interface.md) | NORMATIVE (architecture, non-consensus — RFC 0005 wins on protocol) |
| Whether a provider's worker is eligible to execute a task: provider / worker / executor identities, capability advertisements as claims, evidence levels, policy requirements and composition, the PUBLIC / VERIFIED / CONFIDENTIAL / SOVEREIGN profiles, the deterministic eligibility decision, the handoff to confidential compute (`provider-policy-v1`) | [`architecture/compute-provider-capability-policy.md`](architecture/compute-provider-capability-policy.md) | NORMATIVE (architecture, non-consensus — RFC 0005 wins on protocol; reference evaluator in `crates/mbongo-compute/src/policy.rs`) |
| What a Linux provider's runner is prevented from doing, and what stays the provider's responsibility (P2) | [`runbooks/PROVIDER_CONTAINMENT_LINUX.md`](runbooks/PROVIDER_CONTAINMENT_LINUX.md) | NORMATIVE (operations, non-consensus) |
| Provider network authentication and TLS, runner network isolation, conformance adapter, providers on separate hosts (P3) | [`architecture/P3_PROVIDER_NETWORK_PROPOSAL.md`](architecture/P3_PROVIDER_NETWORK_PROPOSAL.md) | NORMATIVE for direction (architecture approved in principle, each stage needs its own authorization) |
| How independently operated clients and providers communicate: TLS termination, trust, executor-to-endpoint mapping, failure handling (P3-C) | [`architecture/P3C_PROVIDER_TRANSPORT_DESIGN.md`](architecture/P3C_PROVIDER_TRANSPORT_DESIGN.md) | NORMATIVE for the reference design (approved; C1 and C2 each need their own authorization) |
| How a provider puts nginx and the inbound firewall in front of its service on Linux (P3-C2) | [`runbooks/PROVIDER_TLS_REFERENCE_LINUX.md`](runbooks/PROVIDER_TLS_REFERENCE_LINUX.md) | NORMATIVE (operations, non-consensus) |
| How two providers on separate hosts would be tested, and at what cost (P3-D) | [`architecture/P3D_MULTI_HOST_PLAN.md`](architecture/P3D_MULTI_HOST_PLAN.md) | APPROVED IN PRINCIPLE (environment and cost not approved, nothing provisioned) |
| How a follower forwards transactions to the producer, mempool bounds, recovery cases, operator status (S3) | [`architecture/S3_TRANSACTION_SERVICE_DESIGN.md`](architecture/S3_TRANSACTION_SERVICE_DESIGN.md) | PROPOSED in part. PRs 1 to 3 merged; forwarding between hosts and status in their own pull requests |
| Health, readiness and transaction status of a node over REST: what each answer means, and what it does not (S3) | [`architecture/NODE_STATUS_ENDPOINTS.md`](architecture/NODE_STATUS_ENDPOINTS.md) | NORMATIVE (node interface, additive; no protocol document) |
| How the producer's forward listener could keep forwarding under hostile load (SEC-01): options, research, a recommendation and acceptance criteria | [`architecture/S3_FORWARD_LISTENER_ADMISSION_PROPOSAL.md`](architecture/S3_FORWARD_LISTENER_ADMISSION_PROPOSAL.md) | ACCEPTED (2026-12-11), to be implemented in its own pull request |
| Why no existing P2P limit sees an inbound stream before protocol negotiation, the guarded-muxer design that would, and the evidence from its feasibility phase and its observe-only phase on the real node | [`architecture/p2p-resource-guard-study.md`](architecture/p2p-resource-guard-study.md); reports: [Phase 0](architecture/p2p-resource-guard-phase0-report.md), [Phase 1](architecture/p2p-resource-guard-phase1-report.md), [Phase 1B](architecture/p2p-resource-guard-phase1b-report.md), [Phase 1C](architecture/p2p-resource-guard-phase1c-report.md) | STUDY AND EVIDENCE (non-normative). The guard observes only; no limit, refusal or closure is designed in code or authorized. The reports are records, in French, with no authority of their own |
| Open P2P security items: what was observed, what is established, what would close each | [`architecture/p2p-security-backlog.md`](architecture/p2p-security-backlog.md) | CURRENT (a list, with no authority of its own) |
| How RFC 0006 would be implemented: pull requests, dependencies, protected surfaces, tests (S1) | [`architecture/S1_IMPLEMENTATION_PLAN.md`](architecture/S1_IMPLEMENTATION_PLAN.md) | ACTIVE (revised 2026-11-21). Each PR needs maintainer approval; RFC 0006 is the authority |
| What MVP v0.2 is meant to deliver: a private network with test MBO and verified compute, its stages and gates (wallets deferred 2026-12-11) | [`product/MVP_v0.2_NETWORK_READINESS.md`](product/MVP_v0.2_NETWORK_READINESS.md) | PROPOSED (overrides no normative document) |
| Chain identifier, configurable genesis, signed blocks, state commitment, state-transition invariants (protocol v0.5) | [`rfcs/0006-chain-identity-authenticated-blocks.md`](rfcs/0006-chain-identity-authenticated-blocks.md) | NORMATIVE (Accepted 2026-11-21, sole-maintainer; Released 2027-01-01 with PROTOCOL_LOCK_v0.5) |
| Resolving a transaction hash to its block height and position: a location index written with each block, storage schema 5, and the read-only `get_transaction_location` method (EXP-4B) | [`rfcs/0007-transaction-location-index.md`](rfcs/0007-transaction-location-index.md) | NORMATIVE (Accepted 2026-12-08, sole-maintainer; Released 2027-01-01 with PROTOCOL_LOCK_v0.5; the index, schema 5, the method, and its use by the SDK and the Explorer are implemented on `dev`; checked end to end on one real node, EXP-4B4, 2026-12-30) |
| What was built and verified from PR #181 to #203, what is experimental, what is deferred | [`DEVELOPMENT_HISTORY.md`](DEVELOPMENT_HISTORY.md) | CURRENT (a record, with no authority of its own) |
| How a confidential input is released to an execution environment: attestation challenge, evidence envelope, verifier boundary, trust and measurement policy, conversion into J evidence, release authorization, conditional fetch capability and content-key release (`confidential-auth-v1`, `attestation-envelope-v1`) | [`architecture/compute-confidential-attestation-key-release.md`](architecture/compute-confidential-attestation-key-release.md) | NORMATIVE (architecture, non-consensus — RFC 0005 wins on protocol; reference path in `crates/mbongo-compute/src/confidential/` is REFERENCE_ATTESTED, test only, not hardware attestation) |
| The first hardware-backed attestation adapter: AMD SEV-SNP evidence, the pinned AMD root chain, `REPORT_DATA` binding of challenge / session / executor / task / purpose / environment key, platform and TCB policy, normalization into K, the live-guest test and the exact confidentiality claim (`hardware-attestation-v1`, `snp-adapter-v1`) | [`architecture/compute-hardware-attestation-adapter.md`](architecture/compute-hardware-attestation-adapter.md) | NORMATIVE (architecture, non-consensus — RFC 0005 wins on protocol; adapter in `crates/mbongo-compute/src/confidential/snp.rs`; live SEV-SNP end-to-end run **not yet performed** — see §16 and #144) |
| How Rust dependencies are audited, and which advisories are known | [`development/rust-advisories.md`](development/rust-advisories.md) | CURRENT |
| Building, signing, anchoring, verifying receipts | [`development/compute-receipts.md`](development/compute-receipts.md) | CURRENT |
| The reference compute worker, control plane and private data plane: what runs, what is public, what is private, crash and retry | [`development/reference-worker.md`](development/reference-worker.md) | CURRENT (implementation of E and F; not protocol authority) |
| What every compute implementation must satisfy — the named conformance suite (`compute-conformance-v1`), its cases, how a future worker or data plane runs it | [`development/compute-conformance.md`](development/compute-conformance.md) | CURRENT (tests the architecture contracts; not protocol authority) |
| Devnet topology and infrastructure | [`architecture/devnet-infrastructure.md`](architecture/devnet-infrastructure.md) | CURRENT |
| Running a devnet locally | [`development/devnet.md`](development/devnet.md) | CURRENT |
| Devnet operations for protocol v0.4 and the first Compute vertical: profile, activation and reset, bootstrap, the full flow, restarts, failure runbook | [`runbooks/DEVNET_V0.4_OPERATIONS.md`](runbooks/DEVNET_V0.4_OPERATIONS.md) | CURRENT |
| Devnet operations, v0.3 PowerShell persistent deployment | [`runbooks/DEVNET_V0.3_OPERATIONS.md`](runbooks/DEVNET_V0.3_OPERATIONS.md) | SUPERSEDED for Compute; still the v0.3-pinned deployment's own runbook |
| How a follower forwards transactions to a producer on another host: certificates, configuration, replacement and withdrawal (S3) | [`runbooks/AUTHENTICATED_FORWARDING.md`](runbooks/AUTHENTICATED_FORWARDING.md) | NORMATIVE (operations, non-consensus). Not validated on separate machines |
| How to run a producer and followers of a private test network: configuration, health, transactions, limits, logs, recovery and known limits | [`runbooks/OPERATOR_GUIDE.md`](runbooks/OPERATOR_GUIDE.md) | DRAFT (2026-12-14). Describes `dev`, forwarding between machines included, for the private experimental MVP; not validated on separate machines |
| How to bring up the first private network on separate machines with existing capabilities: genesis, certificates, firewall, producer and followers, the deployment check, test transactions, compute flows and restarts | [`runbooks/PRIVATE_NETWORK_DEPLOYMENT.md`](runbooks/PRIVATE_NETWORK_DEPLOYMENT.md), scripts in [`scripts/private-network/`](../scripts/private-network/) | DRAFT (2026-12-14). First run on separate machines recorded in section 13 (2026-12-15); S4 is not accepted |
| What an external Linux compute provider and the network's operator each do, in order, before the first one is admitted | [`integration/FIRST_EXTERNAL_PROVIDER.md`](integration/FIRST_EXTERNAL_PROVIDER.md) | INFORMATIVE (2026-12-17). Nobody is admitted; not yet run between two people |
| What an answer computed again by an independent verifier shows, and what it does not: levels T0 to T5 as built, outcomes, environment, results of the acceptance criteria | [`architecture/INDEPENDENT_VERIFICATION.md`](architecture/INDEPENDENT_VERIFICATION.md), guide in [`integration/VERIFY_ANSWERS.md`](integration/VERIFY_ANSWERS.md) | IMPLEMENTED (2026-12-17), non-consensus, one operator. G3, reduced. Corrects the host class of `G3_REEXECUTION_PREREQUISITES.md` |
| Requests that the gateway relays and cannot read: the channel, the signed encryption identity, what stays visible, why the chat page cannot offer it | [`architecture/GATEWAY_CONFIDENTIAL_COMPUTE.md`](architecture/GATEWAY_CONFIDENTIAL_COMPUTE.md), guide in [`integration/PRIVATE_REQUESTS.md`](integration/PRIVATE_REQUESTS.md) | IMPLEMENTED, EXPERIMENTAL (2026-12-17), non-consensus. Against the gateway only: the provider and the verifier read everything |
| How a provider's or a verifier's operator could be kept from reading: options compared, attestation bound to the channel, test plan, missing hardware | [`architecture/CONFIDENTIAL_EXECUTION_PLAN.md`](architecture/CONFIDENTIAL_EXECUTION_PLAN.md) | PROPOSED (2026-12-17). Authorizes nothing. Not demonstrated |
| Whether DeepInfer can serve behind the same contracts | [`architecture/DEEPINFER_ASSESSMENT.md`](architecture/DEEPINFER_ASSESSMENT.md) | INFORMATIVE (2026-12-17). Read, never run. An intended backend, not a supported one |
| How the SDK is released | [`runbooks/RELEASE.md`](runbooks/RELEASE.md) | NORMATIVE |
| TypeScript SDK | [`../sdk/typescript/README.md`](../sdk/typescript/README.md) | CURRENT |

The shipped RPC surface is **six JSON-RPC methods**. Receipt anchoring travels
through the generic `submit_transaction`; there is no compute RPC, and no
lookup of a receipt by `task_id`.

---

## Status vocabulary

| Status | Meaning |
|---|---|
| **NORMATIVE** | Defines a contract or process other documents defer to. |
| **CURRENT** | Accurately describes what is implemented or operated today. |
| **HISTORICAL** | Records past work or evidence. Not current authority. |
| **SUPERSEDED** | A newer authoritative document replaces it. |
| **ASPIRATIONAL** | Describes planned or imagined behaviour that is not implemented. |

Only documents named in the authority map above, or explicitly marked in this
file, carry a status. The rest of the corpus is unclassified.

---

## Reading anything else in this directory

Most of `docs/` was written between November 2025 and February 2026, before
the protocol was locked, before RPC v0.2, and before the vision narrowed to a
verification layer for off-chain inference receipts. Those documents were
written in good faith as design material and remain useful for understanding
intent and history.

**They are not authoritative, and several describe systems that do not
exist.** Unless a document appears in the authority map above, or the sections
below mark it CURRENT or NORMATIVE, assume it records a design idea rather
than the running system, and verify against the code, the specs, or the tests
before relying on it.

Four documents are known to contradict the running system and carry a banner
saying so: [`ts_sdk_overview.md`](ts_sdk_overview.md),
[`rpc_overview.md`](rpc_overview.md),
[`openapi_reference.md`](openapi_reference.md) and
[`governance_model.md`](governance_model.md). Others may be wrong without
having been checked yet.

The economic and token documents (section 4 of the catalogue, and
[`tokenomics.md`](tokenomics.md)) carry a HISTORICAL, NON-NORMATIVE banner since
2026-11-07. **No MBO supply, emission, block-time, allocation, fee, staking or reward
figure anywhere in `docs/` is implemented or adopted**, banner or not. Where each
monetary question stands is RFC 0004 §12.

Fifteen consensus documents carry the same banner since 2026-11-08: the PoX, PoS, PoUW,
PoC and AIDA specifications, the archived consensus and block-validation documents, the
validator, guardian and verification guides, the whitepaper, `vision.md` and
`roadmap.md`. **No consensus mechanism, validator set, staking, slashing, finality rule,
block-time or epoch figure anywhere in `docs/` is implemented or adopted**, banner or
not. The runtime has one producer and no consensus protocol; the protocol is defined by
[`specs/PROTOCOL_LOCK_v0.5.md`](specs/PROTOCOL_LOCK_v0.5.md).

---

## Catalogue

Everything below is a map of the corpus, not a statement about correctness.

### Legend

- **[L1]** - High-level overviews and introductions
- **[L2]** - Detailed specifications and guides
- **[L3]** - Implementation details and advanced topics
- **[PRIMARY]** - Most complete document on the topic within this catalogue
- **[ARCHIVE]** - Older version, kept for reference

`[PRIMARY]` marks depth within the catalogue. It does **not** mean current or
authoritative; the authority map above is the only source of that.

---

## 1. Introduction & Getting Started

### 1.1 Project Overview
```
├── vision.md [L1]
│   └── Project vision, mission, and long-term goals
├── mbongo_whitepaper.md [L1]
│   └── High-level technical whitepaper
├── roadmap.md [L1] [HISTORICAL]
│   └── 2025 quarterly plan, predates the protocol lock; the live roadmap is
│       the README table and product/MVP_v0.1.md
└── faq.md [L1]
    └── Frequently asked questions
```

### 1.2 Onboarding
```
├── getting_started.md [L1]
│   └── Quick start guide for all users
├── onboarding_dev.md [L1]
│   └── Developer onboarding and first steps
└── glossary.md [L1]
    └── Terminology and definitions
```

---

## 2. Core Concepts

### 2.1 Consensus Mechanism
```
├── consensus_master_overview.md [L2] [PRIMARY]
│   └── Complete consensus specification (PoS + PoUW + PoC)
├── poc_consensus_mechanics.md [L2] [PRIMARY]
│   └── Detailed PoC scoring, compute units, reliability, decay
├── pox_formula.md [L2] [PRIMARY]
│   └── Mathematical formula: total_weight = (stake_weight × C_SR) + (√(poc_score) × C_NL)
└── archive/
    ├── consensus_overview.md [L1] [ARCHIVE]
    ├── consensus_validation.md [L2] [ARCHIVE]
    ├── consensus_validation_summary.md [L2] [ARCHIVE]
    ├── consensus_integrity_checks.md [L3] [ARCHIVE]
    └── block_validation_pipeline.md [L3] [ARCHIVE]
```

### 2.2 Verification & Security
```
├── verification_strategy.md [L2] [PRIMARY]
│   ├── Phase 1: Redundant Execution (3 validators)
│   ├── Phase 2: TEE Integration (Intel SGX / AMD SEV)
│   ├── Phase 3: ZK-ML Proofs
│   └── Fraud proofs (100-block challenge period)
├── sybil_resistance.md [L2] [PRIMARY]
│   ├── GPU fingerprinting
│   ├── Minimum stake (1,000 MBO)
│   ├── TEE attestation
│   ├── Behavioral analysis
│   └── Slashing mechanisms
└── economic_security.md [L2] [PRIMARY]
    └── Complete economic security model and attack vectors
```

### 2.3 Market & Competition
```
├── competitive_analysis.md [L2]
│   └── Comparison vs Render, Akash, io.net, Gensyn, Bittensor, RunPod
└── target_market.md [L2] [SUPERSEDED]
    └── Market analysis, customer personas, TAM estimation — superseded by
        product/MVP_v0.1.md on who the first user is
```

---

## 3. Architecture

### 3.1 System Design
```
├── architecture_master_overview.md [L2] [PRIMARY]
│   ├── Complete system architecture
│   ├── All layer interactions
│   ├── Component relationships
│   └── Data flow diagrams
├── full_system_overview.md [L2]
│   └── End-to-end system overview
├── node_architecture.md [L2]
│   └── Node types: Full, Validator, Guardian, Light
└── runtime_architecture.md [L2]
    └── Runtime execution and WebAssembly VM
```

### 3.2 Core Components
```
├── execution_engine_overview.md [L3]
│   └── Transaction execution and state transitions (S' = F(S,T))
├── transaction_structure.md [L2] [PRIMARY]
│   └── Fundamental transaction schema, serialization, signatures
├── block_structure.md [L2]
│   └── Block header/body schema, roots, and serialization
├── architecture/compute-receipts.md [L2] [PRIMARY]
│   └── Compute receipts, anchoring, cryptographic domains, validation
├── architecture/compute-privacy-data-plane.md [L2] [PRIMARY]
│   └── Compute privacy boundary: public chain, control plane, private data plane, worker
├── architecture/compute-private-data-plane-interface.md [L2] [PRIMARY]
│   └── Private data plane handoff contract: references, capabilities, fetch, result, failure windows
├── architecture/compute-control-plane-worker-interface.md [L2] [PRIMARY]
│   └── Control plane and worker coordination contract: discovery, leases, attempts, lifecycle, retry, receipt relay
├── architecture/compute-provider-capability-policy.md [L2] [PRIMARY]
│   └── Provider capability and policy model: claims vs evidence, policy composition, profiles, eligibility decision, K handoff
├── architecture/compute-confidential-attestation-key-release.md [L2] [PRIMARY]
│   └── Confidential compute: attestation challenge, verifier boundary, trust policy, release authorization, conditional key release (reference path test-only)
├── architecture/compute-hardware-attestation-adapter.md [L2] [PRIMARY]
│   └── Hardware attestation adapter: AMD SEV-SNP backend, trust chain, REPORT_DATA binding, platform/TCB policy, live-guest test, confidentiality claim
├── compute_engine_overview.md [L3]
│   └── GPU compute execution runtime
├── mempool_overview.md [L3]
│   └── Transaction pool design, priority queues, eviction
└── state_machine_validation.md [L3]
    └── State machine validation and transition logic
```

### 3.3 Data & Validation
```
└── sync_validation.md [L3]
    └── Chain synchronization and validation
```

---

## 4. Economics & Tokenomics

> Every document in this section is historical and non-normative, and carries a banner
> saying so. No figure in them is implemented or adopted: see RFC 0004 §12 and §13.

### 4.1 Token Fundamentals
```
├── token_intro.md [L1]
│   └── MBO token overview and basics
├── token_distribution.md [L2]
│   └── Distribution schedule and allocations
├── supply_schedule.md [L2]
│   └── Emission schedule around a 31,536,000 MBO figure (historical, not adopted)
└── monetary_policy.md [L2]
    └── Inflation, deflation, monetary policy rules
```

### 4.2 Economic Design
```
├── economic_security.md [L2] [PRIMARY]
│   └── Economic attack resistance and game theory
├── incentive_design.md [L2]
│   └── Incentive structures for validators, compute providers, users
├── staking_model.md [L2]
│   └── Staking mechanics, rewards, time multipliers
├── fee_model.md [L2]
│   └── Transaction fees, compute fees, gas model
└── reward_mechanics.md [L2]
    └── Reward distribution algorithms
```

### 4.3 Value & Utility
```
├── utility_value.md [L2]
│   └── Token utility analysis and value capture
├── compute_value.md [L3]
│   └── Compute value calculation: job_value × compute_units × reliability
└── vesting_model.md [L2]
    └── Vesting schedules for team, investors, community
```

### 4.4 Governance
```
├── governance_model.md [L2] [ASPIRATIONAL]
│   └── Stake-weighted on-chain DAO: proposals, voting, treasury.
│       No such mechanism exists. Repository and protocol changes are
│       governed by RFC_PROCESS.md and CONTRIBUTION_TIERS.md.
└── oracle_model.md [L3]
    └── Oracle design for external data feeds
```

### 4.5 Economic Summary
```
└── economic_summary.md [L1]
    └── High-level economic overview
```

---

## 5. Operations & Node Setup

### 5.1 Validator Operations
```
├── validator_setup.md [L2] [PRIMARY]
│   ├── Complete validator setup guide
│   ├── Hardware requirements
│   ├── Installation steps
│   ├── Configuration
│   └── Monitoring
├── setup_validation.md [L2]
│   └── Validate node setup and troubleshooting
└── guardian_status.md [L3]
    └── Guardian node operations and special privileges
```

### 5.2 Compute Provider Operations
```
└── compute_provider_setup.md [L2] [PRIMARY]
    ├── GPU compute provider setup
    ├── Hardware requirements (NVIDIA/AMD)
    ├── Driver installation
    ├── Job acceptance configuration
    └── Performance optimization
```

### 5.3 Full Node Operations
```
├── full_node_setup.md [L2] [PRIMARY]
│   └── Full node installation and configuration
└── node_setup_overview.md [L1]
    └── General node setup summary
```

---

## 6. Development

### 6.1 Developer Guides
```
├── developer_guide.md [L1]
│   └── Getting started with development
├── developer_introduction.md [L1]
│   └── Introduction for developers
├── developer_environment.md [L2]
│   ├── Environment setup (Rust, Node.js, tooling)
│   ├── Build process
│   └── Testing setup
├── developer_workflow.md [L2]
│   └── Development workflow and best practices
└── contributing_workflow.md [L2]
    └── How to contribute code and documentation
```

### 6.2 SDKs & Libraries
```
├── rust_sdk_overview.md [L2]
│   ├── Rust SDK installation
│   ├── Core types and traits
│   ├── Transaction building
│   └── Code examples
├── ts_sdk_overview.md [L2] [ASPIRATIONAL]
│   └── Wallet, ComputeClient, GovernanceClient and providers that
│       @mbongo/sdk does not implement. For the shipped package see
│       ../sdk/typescript/README.md.
├── development/compute-receipts.md [L2] [PRIMARY]
│   ├── Receipt primitives and anchoring API
│   ├── Nonce, errors and retry semantics
│   └── Testing against the shared fixtures
├── development/reference-worker.md [L2] [PRIMARY]
│   ├── The reference worker, control plane and data plane (crates/mbongo-compute)
│   ├── Lifecycle, identities, grants, trust assumptions
│   └── Crash and retry, logging, the confidential extension point
└── development/compute-conformance.md [L2] [PRIMARY]
    ├── Mbongo Compute Conformance: the Subject adapter and the case catalog
    ├── P4 / P5 / P15 / F19 traceability; what a pass does and does not mean
    └── Running it for a future CPU, GPU, AI worker or persistent data plane
```

---

## 7. APIs & CLI

### 7.1 Command Line Interface
```
├── cli_overview.md [L2] [PRIMARY]
│   └── Complete CLI command reference
├── cli_node.md [L2]
│   └── Node management: start, stop, status, logs
├── cli_wallet.md [L2]
│   └── Wallet management: create, import, send, balance
└── cli_config.md [L2]
    └── Configuration management and environment variables
```

### 7.2 APIs
```
├── specs/rpc_v0.4.md [L2] [PRIMARY]
│   └── The JSON-RPC contract the node actually serves: v0.3 plus
│       get_chain_info, get_transaction_location and the changes of
│       RFC 0006. Eight methods, no subscriptions. FROZEN with
│       protocol v0.5.
├── specs/rpc_v0.3.md [L2] [SUPERSEDED]
│   └── The contract before RFC 0006: v0.2 plus the ComputeTask payload
│       variant (RFC 0005). FROZEN and kept intact. v0.4 restates only
│       what it changes.
├── specs/rpc_v0.2.md [L2] [SUPERSEDED]
│   └── The contract before RFC 0005. FROZEN and kept intact.
├── rpc_overview.md [L2] [ASPIRATIONAL]
│   └── An Ethereum-compatible surface (eth_*, mbongo_* camelCase,
│       WebSocket subscriptions) that the node does not serve.
└── openapi_reference.md [L3] [ASPIRATIONAL]
    └── Eighteen /v1/* REST paths, none of which the node serves.
        A small REST surface does exist; see crates/mbongo-api.
```

---

## 8. Security

### 8.1 Threat Prevention
```
├── sybil_resistance.md [L2] [PRIMARY]
│   └── Multi-layer Sybil attack prevention
├── verification_strategy.md [L2] [PRIMARY]
│   └── Multi-layer compute verification
└── economic_security.md [L2] [PRIMARY]
    └── Economic attack resistance
```

---

## 9. Meta Documentation

### 9.1 Project Information
```
├── INDEX.md [L1] [PRIMARY]
│   └── Authority map and documentation catalogue (this file)
├── README.md [L1] [SUPERSEDED]
│   └── An earlier navigation hub for this directory, superseded by
│       this file. Kept for its category descriptions.
├── vision.md [L1]
│   └── Project vision and goals
├── mbongo_whitepaper.md [L1]
│   └── Technical whitepaper
└── roadmap.md [L1] [HISTORICAL]
    └── 2025 quarterly plan; see product/MVP_v0.1.md for the frozen first product
```

### 9.2 Validation & Status
```
├── spec_validation_summary.md [L3]
│   └── Specification validation status
└── final_doc_index.md [L3] [SUPERSEDED]
    └── A third documentation index from November 2025, superseded by
        this file.
```

### 9.3 Archive
```
└── archive/
    ├── consensus_overview.md
    ├── consensus_validation.md
    ├── consensus_validation_summary.md
    ├── consensus_integrity_checks.md
    └── block_validation_pipeline.md
```

---

## Document Statistics

### By Category
```
Introduction & Getting Started     7 documents
Core Concepts                      8 documents
Architecture                       8 documents
Economics & Tokenomics            14 documents
Operations & Node Setup            5 documents
Development                        7 documents
APIs & CLI                         6 documents
Security                           3 documents
Meta Documentation                 5 documents
Archive                            5 documents
─────────────────────────────────────────────
TOTAL                             68 documents
```

### By Level
```
[L1] High-level overviews         18 documents
[L2] Detailed specifications      33 documents
[L3] Implementation details       12 documents
[ARCHIVE] Archived documents       5 documents
```

### Longest documents in the catalogue

This ranks depth of coverage within the 2025 design corpus. It is not a
statement about what is current, and it is not the authority map — that is at
the top of this file. `rpc_overview.md` below is aspirational; `README.md` is
superseded by this file.

```
1.  consensus_master_overview.md
2.  poc_consensus_mechanics.md
3.  pox_formula.md
4.  verification_strategy.md
5.  sybil_resistance.md
6.  economic_security.md
7.  architecture_master_overview.md
8.  validator_setup.md
9.  compute_provider_setup.md
10. full_node_setup.md
11. cli_overview.md
12. rpc_overview.md
13. README.md (this directory)
14. INDEX.md (this file)
```

---

## Documentation Reading Paths

**Path 0 is the only one that traverses current documents.** Paths 1 to 6
below were written for the November 2025 corpus and route through design
material, including documents now known to be aspirational. They are kept
because they show how that material was meant to be read, not because they
describe the running system.

### Path 0: What Mbongo Chain currently is
```
1. ../README.md                            what runs today, how to start it
2. VISION_v2.md                            scope, and what is excluded
3. specs/PROTOCOL_LOCK_v0.5.md             which surfaces are frozen
4. specs/rpc_v0.4.md                       the RPC contract
5. architecture/compute-receipts.md        receipts on chain
6. ../sdk/typescript/README.md             the shipped SDK
7. RFC_PROCESS.md                          how any of it changes
```

### Path 1: New User (Non-Technical)
```
1. vision.md
2. mbongo_whitepaper.md
3. faq.md
4. competitive_analysis.md
5. target_market.md
```

### Path 2: Developer (Getting Started)
```
1. getting_started.md
2. developer_guide.md
3. developer_environment.md
4. rust_sdk_overview.md
5. cli_overview.md
```
For the SDK and the RPC contract this path is superseded by Path 0:
`../sdk/typescript/README.md` and `specs/rpc_v0.2.md`. The documents it
used to name here, `ts_sdk_overview.md` and `rpc_overview.md`, are
aspirational.

### Path 3: Validator (Operations)
```
1. consensus_master_overview.md
2. pox_formula.md
3. economic_security.md
4. validator_setup.md
5. setup_validation.md
6. cli_node.md
```

### Path 4: Compute Provider
```
1. poc_consensus_mechanics.md
2. compute_value.md
3. verification_strategy.md
4. compute_provider_setup.md
5. compute_engine_overview.md
```

### Path 5: Blockchain Architect (Technical Deep Dive)
```
1. architecture_master_overview.md
2. consensus_master_overview.md
3. pox_formula.md
4. verification_strategy.md
5. sybil_resistance.md
6. economic_security.md
7. execution_engine_overview.md
8. compute_engine_overview.md
9. state_machine_validation.md
```

### Path 6: Economist/Tokenomics Analyst
```
1. token_intro.md
2. supply_schedule.md
3. economic_security.md
4. staking_model.md
5. incentive_design.md
6. fee_model.md
7. governance_model.md
8. utility_value.md
```

---

## Cross-References

### Consensus → Economics
```
consensus_master_overview.md ──→ staking_model.md
poc_consensus_mechanics.md   ──→ compute_value.md
pox_formula.md               ──→ reward_mechanics.md
```

### Architecture → Implementation
```
architecture_master_overview.md ──→ execution_engine_overview.md
architecture_master_overview.md ──→ compute_engine_overview.md
node_architecture.md            ──→ validator_setup.md
```

### Security → Operations
```
verification_strategy.md ──→ compute_provider_setup.md
sybil_resistance.md      ──→ validator_setup.md
economic_security.md     ──→ staking_model.md
```

---

## Version Information

- **Documentation Version**: 1.0.0
- **Last Major Update**: December 2025
- **Total Documents**: 68
- **Primary Documents**: 14
- **Archived Documents**: 5

---

## Maintenance Notes

### Archive Policy

Documents are moved to `archive/` when:
1. Replaced by newer, more comprehensive version
2. Content is superseded by canonical document
3. Contains outdated information but kept for reference
4. Still referenced by external sources

Archived documents are NOT deleted to maintain historical context.

### Update Schedule

- **Primary documents**: Review quarterly
- **Technical specifications**: Update with protocol changes
- **Setup guides**: Update with each release
- **API references**: Auto-generate from code

---

## Contributing

To add new documentation:

1. Follow naming conventions in README.md
2. Add entry to this INDEX.md in appropriate section
3. Update README.md navigation links
4. Mark document level: [L1], [L2], or [L3]
5. Mark as [PRIMARY] if canonical for topic
6. Submit PR with documentation updates

---

**For detailed documentation standards and guidelines, see [README.md](README.md)**
