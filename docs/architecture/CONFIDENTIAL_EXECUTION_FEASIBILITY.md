# Confidential execution for the provider and the verifier: feasibility

| | |
|---|---|
| **Status** | **RESEARCH** (2026-12-17). Assesses; implements nothing. Authorizes no purchase, no provisioning, no protocol change |
| **Question** | Can the provider and the independent verifier run so that **whoever controls their computer** cannot read a consumer's question and answer, and can the consumer check that before it sends? |
| **Short answer** | **Feasible in part, on hardware we do not have.** A confidential VM can keep a software-only host operator out, within the vendor's threat model. **No platform keeps out an operator with physical access to the memory bus.** Only some clouds let the guest obtain a fresh hardware report with data it chooses, which is what binding the channel needs |
| **Next phase** | [`CONFIDENTIAL_EXECUTION_SNP_PHASE.md`](CONFIDENTIAL_EXECUTION_SNP_PHASE.md): SEV-SNP evidence for both roles, VCEK and VLEK, the verifier inside an attested guest |
| **Builds on** | [`CONFIDENTIAL_EXECUTION_PLAN.md`](CONFIDENTIAL_EXECUTION_PLAN.md) (options, consumer checks, test plan CE-1 to CE-12), [`GATEWAY_CONFIDENTIAL_COMPUTE.md`](GATEWAY_CONFIDENTIAL_COMPUTE.md) (the channel), [K-HW](compute-hardware-attestation-adapter.md) (the SEV-SNP verifier) |

Facts below come from the cited pages, read on 2026-12-17. Prices change; they are given to size a trial, not to budget one. Where a source could only be seen as a search excerpt, it says so.

## 1. What both roles need

The provider and the verifier run the same engine and model, and both see the plaintext. **Protecting one and not the other protects nothing:** a verification sends the same question to the verifier. So everything below applies to both, with one addition for the verifier: its independence. An independent verifier on the **same hardware family** as the provider shares its breaks; on another family (SEV-SNP for one, TDX for the other) a single hardware flaw does not expose both.

Each needs:

1. A guest that obtains, on demand, a **hardware-signed report carrying 64 bytes it chooses** (`REPORT_DATA`), so that the report can name this channel.
2. A measurement that tells the consumer **which software** runs, compared with a value it can compute again.
3. A **root of trust that is the processor vendor alone,** not a service of the host's operator.
4. About 12 GB of memory for the guest (the model, its cache, the engine).

## 2. The platforms

| Platform | Guest obtains a fresh report with its own `REPORT_DATA` | What the hardware measurement covers | Root beyond the vendor | Smallest with ≥ 12 GB, on demand | Usable with our verifier today |
|---|---|---|---|---|---|
| **AWS EC2, SEV-SNP** (m6a, c6a, r6a; [AWS](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/sev-snp.html)) | **Yes** ([AWS](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/snp-attestation.html)) | AWS's firmware only; it can be rebuilt reproducibly ([aws/uefi](https://github.com/aws/uefi)). **Kernel and application are not in it** | None for the report | r6a.large, 2 vCPU / 16 GiB, about $0.11/h ([Vantage](https://instances.vantage.sh/aws/ec2/r6a.large), region not stated); +10 % on shared tenancy | **No on shared tenancy:** reports there are signed by a **VLEK**, which our verifier does not accept (it refuses them: safe, unusable). Dedicated hosts use the VCEK |
| **Google Cloud N2D, SEV-SNP** ([Google](https://docs.cloud.google.com/confidential-computing/confidential-vm/docs/supported-configurations)) | Yes, through go-sev-guest ([Google](https://docs.cloud.google.com/confidential-computing/confidential-vm/docs/attestation)); how `REPORT_DATA` is passed is not documented there | Firmware only. Kernel and boot loader go to a vTPM **managed by the host hypervisor** ([Google](https://docs.cloud.google.com/confidential-computing/confidential-vm/docs/attestation-overview)) | **The hypervisor, for anything past firmware** | n2d-standard-4, 4 vCPU / 16 GB, about $0.17–0.22/h by region ([gcloud-compute](https://gcloud-compute.com/n2d-standard-4.html)) + about $0.017/h for SNP ([Google](https://cloud.google.com/confidential-computing/confidential-vm/pricing)) | Chain yes; software identity no, unless we boot our own measured kernel |
| **Google Cloud C3, Intel TDX** | Yes (TDX quote) | Firmware, then kernel and command line in RTMRs, **in hardware, without a vTPM** (same page) | None for the quote | c3-standard-4; base price not found; TDX adds about $0.003 per vCPU-hour | **No: we have no TDX verifier** |
| **Azure confidential VMs** (DCasv5/v6 SNP, DCesv6 TDX; [Microsoft](https://learn.microsoft.com/en-us/azure/confidential-computing/virtual-machine-options)) | **No.** The guest talks to a Microsoft paravisor and a vTPM; Microsoft's guide says the guest cannot generate arbitrary SNP reports ([Azure sample](https://github.com/Azure/confidential-computing-cvm-guest-attestation/blob/main/cvm-guest-attestation.md)) | The paravisor and firmware; the OS only through vTPM PCRs ([Microsoft](https://learn.microsoft.com/en-us/azure/confidential-computing/guest-attestation-confidential-virtual-machines-design)) | **Microsoft's paravisor and its attestation-key CA** | DC4as_v5 4 vCPU / 16 GiB, $0.17–0.21/h ([Azure prices](https://prices.azure.com/api/retail/prices?$filter=armSkuName%20eq%20'Standard_DC4as_v5')) | No: binding needs TPM quote → key → report, which we have not built, and adds Microsoft as a root |
| **IONOS, SEV-SNP**, EU only ([IONOS](https://docs.ionos.com/cloud/compute-services/compute-engine/confidential-computing-vm/confidential-vm-faq)) | Very likely (its tutorial uses the raw report: [IONOS](https://docs.ionos.com/cloud/tutorials/compute-services/confidential-computing-vm/deploy-confidential-vm-with-snpguard)) | **Firmware, kernel, initrd and kernel parameters** | None for the report | Prices on request; no live migration | Chain yes, if VCEK-signed (not confirmed) |
| **OVHcloud** | Not established: its pages say SEV, **not** SEV-SNP ([OVHcloud](https://www.ovhcloud.com/en/bare-metal/uc-confidential-computing/)) | — | — | — | Unknown |
| **A machine we operate,** EPYC Milan or later, QEMU with measured direct boot ([QEMU](https://qemu.googlesource.com/qemu/+/c1996992cc882b00139f78067d6a64e2ec9cb0d8)) | Yes (`/dev/sev-guest`) | Firmware, kernel, initrd, command line | None | Hardware not owned | Yes: the case the verifier was written for |

**What this changes:**

- **Azure is out** for this design, as is any platform where a service of the cloud stands between the guest and the hardware report. It is not a judgement on Azure's security: it adds a root we would have to trust, and removes the binding we rely on.
- **Google's SNP measures only firmware in hardware.** The rest is attested by a vTPM that the host's hypervisor runs, which is the operator we want to exclude. Usable only with a kernel and initrd that we boot ourselves and that the launch measurement covers, which the page does not offer.
- **Google's TDX measures the kernel in hardware.** It is the best placed rented option, and it needs a TDX verifier: new work, of the same size as K-HW.
- **AWS needs VLEK support,** and measures only its firmware: a kernel we choose is not in the report. A dedicated host avoids the VLEK and costs a whole host.
- **IONOS, or hardware we run, match the design best.** Prices are not public; the hardware is not owned.

## 3. Knowing which software runs

| Way | What the consumer compares | Trust beyond the vendor | Verdict |
|---|---|---|---|
| Firmware measurement only | Nothing about the application | — | Not enough |
| Firmware + vTPM measured boot | PCRs, through a vTPM | **Whoever runs the vTPM:** the hypervisor on Google SNP, the paravisor on Azure | Not against the host operator |
| **Measured direct boot** (SNP) or **RTMRs** (TDX) | One launch digest over firmware, kernel, initrd and command line | None | **Proposed** |
| Confidential containers (CoCo): policy in `HOSTDATA` / `MRCONFIGID` ([FOSDEM 2025](https://fosdem.org/2025/events/attachments/fosdem-2025-4558-measurement-and-attestation-schemes-for-container-sandboxes/slides/237375/Measureme_iu8X1FV.pdf)) | A policy and image digests, through an agent inside | Kata's agent and its policy | Heavier than one service needs. Considered later, if several workloads share a machine |
| Google Confidential Space | An image digest in a token from Google's or Intel's attestation service ([Google](https://docs.cloud.google.com/confidential-computing/confidential-space/docs/confidential-space-overview)) | **That service** | No: the service is the root |
| Constellation | — | — | **Archived** 2026-01-22 ([GitHub](https://github.com/edgelesssys/constellation)) |

**Proposed:** one minimal image (kernel, initrd with the service, engine and runner, a command line that names the model's SHA-256), **built reproducibly by two people to the same digest** (CE-5 of the plan), booted directly so the digest covers it. The model file, 2.5 GB, is checked against its hash by the initrd before use, rather than measured. No shell, no SSH, no debug; the policy refuses `DEBUG` and migration.

## 4. Binding the channel to the evidence

The consumer must know that **this TLS connection** ends inside **that measured guest.**

| Alternative | What `REPORT_DATA` holds | Weakness |
|---|---|---|
| A. The certificate's hash, once at boot (classic RA-TLS, [Gramine](https://gramine.readthedocs.io/en/stable/attestation.html)) | `H(certificate)` | The evidence is the same for every connection. Whoever extracts the key once can present it anywhere: the relay of CVE-2026-33697 against CoCoS attested TLS, as the IETF analysis describes it ([draft-sardar-rats-sec-cons](https://www.ietf.org/archive/id/draft-sardar-rats-sec-cons-04.html)) |
| B. The certificate's hash and a nonce from the consumer | `H(certificate ‖ nonce)` | Fresh, but bound to the key rather than to this connection: the same relay with an extracted key |
| **C. After the handshake, the TLS exporter of this connection** ([RFC 8446 §7.5](https://www.rfc-editor.org/rfc/rfc8446#section-7.5), as in [RFC 9266](https://www.rfc-editor.org/rfc/rfc9266)) | `H(domain ‖ exporter ‖ address ‖ role ‖ chain id)` | One report per connection. The host can slow the guest's access to the security processor ([Google](https://docs.cloud.google.com/confidential-computing/confidential-vm/docs/supported-configurations)): availability, not confidentiality |
| D. Evidence inside the handshake (IETF SEAT) | Defined by drafts | **Not stable:** the use cases are adopted ([draft-ietf-seat-use-cases](https://datatracker.ietf.org/doc/draft-ietf-seat-use-cases/)); the early-attestation draft is individual ([-05](https://www.ietf.org/archive/id/draft-fossati-seat-early-attestation-05.html)). A wire format we would have to change later |

**Proposed: C.** The exporter is derived from this connection's secrets, which X25519MLKEM768 already protects; it does not depend on the key-exchange group. A relay that ends the TLS connection has another exporter; one that does not end it reads nothing. The order matches what the channel does today: **the consumer asks for the evidence over the open channel, checks it, and only then sends the question.** The service already refuses to read before the group check; the consumer would refuse to write before the evidence check. When SEAT is a standard, it can replace C behind the same check.

The address, role and chain id in the report tie the guest to the chain key's signed statement, so the same evidence cannot be presented for another provider. The chain key's statement stays: it says **whose** service it is; the report says **what** runs and **where** the channel ends.

## 5. What a host operator can still do

| Risk | Example | Vendor's position | Effect on a claim here |
|---|---|---|---|
| **Physical memory interposer** | TEE.fail on DDR5, under $1,000, extracted keys including attestation keys from TDX and from SNP ([report](https://thehackernews.com/2025/10/new-teefail-side-channel-attack.html)); Battering RAM on DDR4, under $50 ([report](https://thehackernews.com/2025/10/50-battering-ram-attack-breaks-intel.html)); BadRAM ([report](https://www.theregister.com/2024/12/10/amd_secure_vm_tech_undone/)); DDRop, 2026, forged TDX attestation ([report](https://thehackernews.com/2026/09/new-ddrop-attack-breaks-intel-tdx-and.html)) | **Out of scope** for AMD ([SB-3040](https://www.amd.com/en/resources/product-security/bulletin/amd-sb-3040.html), seen as an excerpt) and Intel | **No claim against anyone with physical access.** For a machine in someone's home or office, that is its operator |
| Malicious hypervisor | Heckler and WeSee, interrupt injection ([arXiv](https://arxiv.org/abs/2404.03387), [arXiv](https://arxiv.org/abs/2404.03526)); CacheWarp, fixed at a minimum TCB ([SB-3005](https://www.amd.com/en/resources/product-security/bulletin/amd-sb-3005.html)); RMPocalypse, attestation forgery, mitigated by firmware ([site](https://rmpocalypse.github.io)) | Fixed by microcode, firmware and guest kernels, case by case | **The policy's minimum TCB must follow the bulletins;** a report below it is refused. A guest kernel with the fixes is part of the image |
| Availability | Stop, pause, slow, throttle the security processor | Not protected ([threat model](https://docs.enclaive.cloud/confidential-cloud/technology-in-depth/amd-sev/technology/threat-model)) | Confidentiality is not availability. Stated |
| Metadata | Timing, sizes, which consumer at what hour | Not protected | Stated, as for the gateway |
| Attestation service as the root | Azure's paravisor and CA; Google's hypervisor vTPM; Confidential Space tokens | A design choice of each cloud | Avoided by section 2's choice |
| The chain key outside the guest | The operator signs a statement for an endpoint of its own | — | The consumer requires the evidence as well; a statement without matching evidence is refused (CE-2) |
| **Renting moves the operator** | The cloud's staff are the host operator | Cloud physical controls: no statement on interposers found | A rented guest keeps out **the provider's operator** (who has no host access), and leaves the cloud |

**The claim that can be made, if all of this is built:** *the provider's and the verifier's operators, and the gateway's, cannot read a consumer's question or answer by software means, within the vendor's threat model, on a rented confidential VM whose measured image the consumer recomputed.* **Not:** against the cloud's staff with physical access, against a hardware break, or for availability.

## 6. Cost in speed

Published overheads: 2 % to about 12 % on Turin under SEV-SNP (Phoronix, seen as an excerpt: [link](https://www.phoronix.com/review/amd-epyc-9005-sev-snp)); 8 % CPU-bound and 2 % memory-bound on Genoa ([Microsoft](https://techcommunity.microsoft.com/blog/azureconfidentialcomputingblog/-/4468989)); averages of 7.29 % for SNP and 4.06 % for TDX ([Misono et al.](https://portal.fis.tum.de/en/publications/confidential-vms-explained-an-empirical-analysis-of-amd-sev-snp-a/)); under 10 % throughput for Llama 2 on TDX with AMX ([arXiv](https://arxiv.org/abs/2509.18886)). **No llama.cpp CPU figure under SEV-SNP was found.** The plan's CE tests measure it before any claim.

Determinism: the G3 replay environment pins the engine's instruction set. A guest must expose the same set (AVX2) to reproduce byte for byte; a report includes the CPUID policy only where the platform sets it. To check in the trial.

## 7. A trial, sized and not approved

Two guests, one per role, on **different families** if possible: Google C3 TDX for one (needs the TDX verifier) and N2D SNP or IONOS for the other; or both SNP to start, with that independence gap stated. At about $0.20/h each, **a four-hour trial is about $2;** a week left running about $70. **Paid infrastructure is not authorized.** Nothing is provisioned.

## 8. Order of work

1. **Channel binding by exporter (section 4, C),** tested with the reference verifier: CE-1 to CE-4 extended. **No hardware.**
2. **The consumer's refusal to write before the evidence check,** with no weaker mode (CE-2).
3. **A reproducible minimal image** and its launch digest computed offline (CE-5). No hardware to build.
4. **Policy minimums** from the AMD bulletins, refused below them (CE-3).
5. Decide **VLEK** support (for AWS shared tenancy) or exclude it: proposed in the [SNP phase plan](CONFIDENTIAL_EXECUTION_SNP_PHASE.md#2-vcek-and-vlek), off by default.
6. A **TDX verifier,** for the second family and Google C3. Same size as K-HW.
7. **The live trial** (CE-6 to CE-12, the plan's hardware tests), with owner approval of the cost.

## 9. Gaps, stated

| Gap | Needs hardware |
|---|---|
| No live guest has ever answered a challenge here (#144) | Yes |
| No channel binding to evidence yet; the channel today proves the operator's chain key only | No |
| No reproducible image, no launch digest computed | No |
| VLEK-signed reports refused; the report's signing-key field not read. Also found since: the VEK certificate's TCB and hardware ID are not compared with the report ([SNP phase plan](CONFIDENTIAL_EXECUTION_SNP_PHASE.md#1-what-the-verifier-checks-today-and-what-it-does-not), F1 to F5) | No |
| No TDX verifier | No to write, yes to run |
| No llama.cpp overhead figure under SNP or TDX | Yes |
| Whether a guest keeps the AVX2 replay environment, and G3 reproducibility inside it | Yes |
| Provider state on disk with a key in a file (plan §3) | No |
| A second operator for the verifier, on another family | People and hardware |
| Physical attacks: no mitigation exists in these products | — |
| Not found: Azure `/dev/sev-guest` in IaaS guests; Google's `REPORT_DATA` interface; AWS vTPM coverage; C3 base price; OVHcloud SNP; any cloud's stance on interposers; full text of AMD SB-3040, SB-3059, SB-3064 | — |

Absence of a source proves nothing about any of these; each is listed because it was looked for and not found.
