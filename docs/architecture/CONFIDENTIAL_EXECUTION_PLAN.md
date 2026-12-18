# Confidential execution: architecture, options and test plan

| | |
|---|---|
| **Status** | **PROPOSED** (2026-12-17). Nothing here is implemented beyond what it cites. Authorizes no purchase, no provisioning and no protocol change |
| **Question** | How could a consumer send data that the **operator of the provider's computer** cannot read, and the verifier's operator neither? |
| **Short answer** | A confidential virtual machine whose attestation is bound to the channel of [`GATEWAY_CONFIDENTIAL_COMPUTE.md`](GATEWAY_CONFIDENTIAL_COMPUTE.md). Most of the parts exist. **It cannot be demonstrated here: no computer we have can do it** |
| **Feasibility** | [`CONFIDENTIAL_EXECUTION_FEASIBILITY.md`](CONFIDENTIAL_EXECUTION_FEASIBILITY.md): which platforms allow it, and what remains |
| **Rests on** | [K](compute-confidential-attestation-key-release.md), attested key release, and [K-HW](compute-hardware-attestation-adapter.md), the AMD SEV-SNP verifier |

> **Today, the administrator of a provider's or a verifier's computer can read every question and answer.** Isolation protects the provider from a job, not a question from the provider. No document may say otherwise until section 5 has passed on real hardware.

## 1. The options

| Approach | Hides the data from the computer's operator | Qwen3-4B with it | Here | Decision |
|---|---|---|---|---|
| **Confidential VM on CPU** (AMD SEV-SNP, Intel TDX) | Yes, within the vendor's threat model: **not against someone with access to the machine's memory bus** | The same engine, unchanged. Cost to be measured | No such processor. The SNP verifier exists, proven on captured reports only | **First** |
| **Confidential GPU** (NVIDIA Hopper, Blackwell) | Yes, **and only with a confidential VM** beside it, whose evidence it needs | A study of Hopper reports less than 7 % of overhead for most requests [[1]](#sources). NVIDIA reports up to 98 % of the ordinary speed on Blackwell [[2]](#sources) | No such GPU (Quadro P2000). GPUs are out of scope now | Second, over the same contract |
| **Enclave processes** (Intel SGX) | Yes, same kind of limits | The engine would need a port, and the laptop's processor generation is not one to build on | Not pursued | No |
| **Zero-knowledge proofs** | **No.** Whoever makes the proof sees the data. They would show that the computation was the right one: another property, T5 of [G3](INDEPENDENT_VERIFICATION.md#what-each-level-says) | Proofs of transformer models stay expensive, and the memory of large GPUs is a limit, says a 2026 review that measured six systems [[3]](#sources) | Not for this engine | Watch, for verification |
| **Homomorphic encryption** | Yes, by mathematics, with no hardware to trust | 33 s **per token** for a 7-billion-parameter model on eight RTX 4090, with only the last 128 tokens of the prompt encrypted [[4]](#sources) | Not for this engine | No, for now |
| **Secure multiparty computation** | Yes, if the parties do not join. It needs operators who are independent, and there is one today | Costly for long answers, which are made one token at a time. A review of 58 cryptographic systems lists security concerns in five [[5]](#sources) | Not for this engine | No, for now |

These figures are as their authors report them, for their models and computers. Nothing was measured here.

**Nothing here protects from everything.** In 2025, researchers read keys of SEV-SNP and TDX machines with an interposer on DDR5 memory that costs under 1,000 dollars. With attestation keys obtained so, a machine that protects nothing can pass for one that does, confidential GPUs included [[7]](#sources).
AMD answered that physical attacks are outside its threat model, and plans no mitigation [[6]](#sources).
So for this design:

- an operator **with the machine in its room** is not excluded by attestation alone;
- what a consumer may rely on is **attestation and a place it trusts,** such as a provider whose premises are controlled by someone else. The policy must say which chips and which places it accepts;
- claims must name this limit, whatever the test says.

## 2. What the consumer checks before it sends anything

The channel exists already. What is missing is the proof of where it ends. The service would add **attestation evidence that holds the channel's own certificate**:

```text
1. consumer → gateway → service      a fresh nonce
2. inside the confidential VM        REPORT_DATA = hash(domain, nonce, chain id, role, address, trust anchor of the TLS channel)
3. service → consumer                encryption-identity, signed by the chain key  +  the platform's report and its certificate chain
4. consumer's own program            the report's chain to the pinned vendor root, REPORT_DATA, measurement, no debug, no migration, TCB, chip
5. only then                         TLS to that trust anchor, and the question
```

| Question of the consumer | Answered by |
|---|---|
| Is it the provider I chose? | The chain key's signature over the statement (exists) |
| Is it a protected machine? | The report's chain to the vendor's root, pinned (exists: `SnpVerifier`) |
| **Which software is in it?** | The measurement, compared with a value that the consumer **can compute again** from the public source: a reproducible image. **Missing: the hardest part that needs no hardware** |
| Does my channel end inside it? | The channel's certificate is in `REPORT_DATA`, and its key was made inside and never leaves (the key exists in memory only, already) |
| Is it now, and not a recording? | The nonce |
| Is it a relay to another machine that is honest? | The address, the role and the certificate are in the same report. A relay ends at the certificate of the honest machine, and reads nothing |

- **The consumer verifies by itself.** Neither the gateway nor the provider says whether evidence is good.
- **Attestation before the channel, for now.** The IETF works on attestation inside TLS itself ([SEAT](https://datatracker.ietf.org/wg/seat/about/)). When it is a standard that `rustls` has, it replaces steps 1 to 4. Binding the certificate is the part that fits both.
- **K's challenge, trust policy and measurement policy are reused.** Its `environment_key` is an X25519 key. Here what is bound is a certificate's digest: a new purpose in K's vocabulary, with its own domain, and not a reinterpretation of the old one.
- **If the policy asks for attestation and there is none, nothing is sent.** There is no weaker mode to fall back to. K already works so.

## 3. The whole path, and the verifier

**The verifier gets the same plaintext, so it needs the same protection.** A protected provider with an ordinary verifier protects nothing.

| Where the plaintext is | Today | Needed inside the protected machine |
|---|---|---|
| The end of the channel | In the service's process | The service |
| The job's runner and the model server | Other processes, over a Unix socket | Both. **The boundary is the machine, not one process** |
| The provider's state: inputs for an hour, results for a day, encrypted with a key **in a file** | On the disk of the same computer | A key released only to the measured machine, or no state for confidential jobs. The second is simpler, and loses the recovery after a crash |
| Journal, core dumps, swap | Off, or without content | The same, inside, and no shell, no SSH and no debug |
| The verifier's process, runner and engine | As the provider's | **The same machine image contract,** another key, another operator |
| The report it signs | Hashes only | Unchanged |

- **The role is in the evidence** (`provider` or `verifier`), so one cannot stand in for the other.
- **The consumer's policy applies to both, and to the stricter of the two.** With no acceptable verifier, the answer stays unverified. It is not sent to a weaker one.
- **G3 needs the same numbers from the protected machine.** SEV-SNP guests have AVX2, so the pinned environment should fit. That is a test, not an assumption (CE-9).
- **`original_execution` could then change,** from `NOT_ESTABLISHED` to a level that names the attestation: T4 of G3, with its own review.

## 4. What is missing

| | Needs hardware | State |
|---|---|---|
| SEV-SNP evidence verified: chain, signature, policy | No | Done, on captured real reports |
| A guest that answers a live challenge | **Yes** | Written (`snp_live_test`), never run: [K-HW §16.3](compute-hardware-attestation-adapter.md#163-what-has-not-been-run-the-live-guest), #144 |
| Binding the channel's certificate into the evidence, and the consumer's check of it | No, with the reference verifier, **as a test only** | To do: CE-1 to CE-4 |
| A minimal guest image that anybody can build to the same measurement | No to build, yes to check its measurement against the platform's | To do. The largest piece |
| Confidential jobs without state on disk | No | To do |
| The same for the verifier | No | To do, with the same code |
| Persistent record of used challenges | No | K's known gap |
| Key exchange that resists a recording | No | A dependency decision: [C7](POST_QUANTUM_ARCHITECTURE_FOUNDATIONS.md) |

**Hardware that we do not have**

| Needed | For | What we have |
|---|---|---|
| AMD EPYC Milan or later with SEV-SNP on in the firmware, a kernel with `/dev/sev-guest` in the guest, 12 GB of memory or more for the guest and 8 for the host | Everything in section 5 marked **H** | Laptop: Intel i7-8850H, with none of it. The producer's server and GitHub's machines: no guest device that we can use |
| A second such machine, **of another operator** | The verifier, and any claim of independence | Nobody yet |
| NVIDIA Hopper or Blackwell with confidential computing, beside such a processor | Confidential GPU | Quadro P2000 |

A rented confidential VM would be enough for the tests marked **H**. Renting one is a purchase, and needs its own decision. **Its landlord is then the host that the test must distrust.**

## 5. Test plan

**H** needs the hardware. A test without it, on the reference verifier, shows the logic and **never** the protection: its result is named `REFERENCE_ATTESTED`.

| # | Test | Passes if | |
|---|---|---|---|
| CE-1 | Evidence with another certificate, role, address, network or nonce | Refused, each with its reason, and the service receives nothing | |
| CE-2 | No evidence, or evidence of a kind the policy does not accept | Nothing is sent. No weaker mode | |
| CE-3 | Wrong measurement, debug on, migration allowed, old TCB, chip refused | Refused, each with its reason | |
| CE-4 | An honest protected machine, reached through a relay that also runs a service of its own | The relay reads nothing, and cannot use the machine's evidence for itself | |
| CE-5 | The image, built by two people on two computers | The same measurement | |
| CE-6 | The measurement of the running guest | The one that CE-5 computed | **H** |
| CE-7 | A live challenge, then a question through the channel | Answered, with a receipt. `snp_live_test` passes first | **H** |
| CE-8 | **The host looks for a marked question:** guest memory from the hypervisor, disks, devices, logs, network, a snapshot | Not found. **Control: the same search, on the same machine with an ordinary VM, finds it** | **H** |
| CE-9 | G3: 20 answers of the protected machine, computed again elsewhere | 20 of 20, digests of probabilities included | **H** |
| CE-10 | The verifier in a protected machine: CE-1 to CE-8 again | The same | **H** |
| CE-11 | The host stops, restarts, rolls back or copies the guest | No plaintext, no second use of a challenge, no old state accepted | **H** |
| CE-12 | What it costs: time and memory for 20 answers, against an ordinary VM | Measured, and published as it is | **H** |

**Even if all pass, the claim is:** *the operator of the host cannot read the question by software, on this platform and version, if AMD's threat model holds.* It does not cover physical access, side channels, flaws of the platform, the model's or the engine's own faults, or metadata.

## 6. Order of work

1. CE-1 to CE-4 on the reference verifier, with the statement's `attestation` member. No new hardware, no claim.
2. The image, and CE-5.
3. **A decision by the owner:** a machine for the tests marked **H**.
4. CE-6 to CE-12, then a review of what may be claimed.
5. Only then: confidential jobs offered to anyone, with synthetic data first.

**Governance.** All of it is off-chain, where the lock leaves attestation open. An attestation on the chain, or a new field in a task or a receipt, would need an RFC first, and nothing here needs one.

## Cryptographic agility statement

This plan adds no algorithm. It would reuse TLS 1.3, and the vendor's signature on its evidence (ECDSA P-384 for SEV-SNP), which **is not resistant to a quantum computer and cannot be replaced by us.** Forging evidence needs that computer at the time of the attack. Reading a recording does not: the channel's key exchange comes first.

## Sources

Read on 2026-12-17: abstracts, and the passages that hold the figures.

1. [Confidential Computing on NVIDIA Hopper GPUs: A Performance Benchmark Study](https://arxiv.org/html/2409.03992v4)
2. [NVIDIA: Hardware-rooted AI security that won't slow you down](https://developer.nvidia.com/blog/hardware-rooted-ai-security-that-wont-slow-you-down/)
3. [Infrastructure for Verifiable AI: Where Proof Costs Go and How Hardware Can Help](https://arxiv.org/pdf/2611.17042)
4. [Scaling up Privacy-Preserving ML](https://arxiv.org/html/2601.18511v1)
5. [ePrint 2026/2005](https://eprint.iacr.org/2026/2005), a systematization of 58 private transformer systems
6. [AMD-SB-3040](https://www.amd.com/en/resources/product-security/bulletin/amd-sb-3040.html)
7. [The Hacker News on the DDR5 attack](https://thehackernews.com/2025/10/new-teefail-side-channel-attack.html), a press account that quotes the researchers
