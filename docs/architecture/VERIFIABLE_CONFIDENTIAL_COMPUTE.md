# Verifiable and Confidential Compute: Gap Analysis and Proposal

| | |
|---|---|
| **Status** | **PROPOSED** (2026-12-17). The audit describes what runs today. The proposal in sections 6 and 7 authorizes no implementation |
| **Scope** | One real Qwen3-4B request on the private network, from Mbongo Chat to the checked receipt |
| **Builds on** | [`VISION_v2`](../VISION_v2.md) P5, the levels T0 to T5 of the [approved direction](GENERAL_PURPOSE_COMPUTE_PROPOSAL.md), the [re-execution prerequisites](G3_REEXECUTION_PREREQUISITES.md) (G3), [`mbongo-job:v1`](compute-job-contract-v1.md), and the [confidential release](compute-confidential-attestation-key-release.md) and [SEV-SNP](compute-hardware-attestation-adapter.md) contracts (K) |
| **Protocol** | No change. Steps 1 to 3 touch no locked surface |

**In short**

1. **Today a receipt proves who signed which answer to which request. It proves nothing about how the answer was made.** We ran a provider
   with no model at all. It invented its answers and its hardware, and passed every check.
2. **The missing piece is already in the approved plan: independent re-execution (T2, gate G3).** What blocked it was the belief that a language
   model gives the same bytes only on the same processor model. We measured it: **with one engine build and one instruction set imposed, seven
   machines with four processor models gave identical answers, to the last digit.**
3. **So the first improvement is to recompute answers and compare the bytes.** It needs no new hardware, no new cryptography and no protocol change.
4. **Confidentiality from the provider is not available today, and cannot be shown on the hardware we have.** The mechanism is written and waits for a
   machine with a hardware root of trust (#144).

## 1. One request, followed end to end

Measured on 2026-12-17: tasks in blocks 19514, 19519 and 19525, receipts in 19518, 19524 and 19530.

| # | Boundary | What crosses it | Guaranteed by cryptography | Only someone's word |
|---|---|---|---|---|
| 1 | Person → gateway | The question, a key | Nothing: loopback, then an access key | That the gateway forwards the question unchanged |
| 2 | Gateway → provider | Job spec, question, random salt | Signed by the gateway's account, for this provider, once, for two minutes | |
| 3 | Gateway → chain | `ComputeTask`: provider, hash of the job spec, hash of the question and salt | **The order cannot be changed afterwards, or moved to another provider** | |
| 4 | Provider → engine | The question, over one local connection | Nothing | **Which model, which engine, which settings, whether anything ran** |
| 5 | Provider → chain | Receipt: task, question hash, answer hash, signature | **This provider answered this task with these bytes, once.** The chain refuses a second receipt | |
| 6 | Gateway | Five checks, from its own node's blocks | Task, provider, signature, binding, exact bytes | That its node is honest. One authority signs all blocks |
| 7 | Gateway → person | The answer and the checks | Nothing more | That the gateway shows what it checked |

**What the order commits to, and what it leaves open.** The job spec holds the model's file hash, token limit, seed, temperature, top-p and schema. It does not
hold the engine build, the instruction set, the context size, or the engine's other sampling defaults. An honest provider could change them and give
another answer without breaking any commitment.

## 2. What a malicious provider can do today

Run on a disposable local network with the programs of `dev`, and a runner that never loads a model.

| Attack | Result | Evidence |
|---|---|---|
| Invent the answer, no model at all | **Accepted, 5 checks of 5** | “The capital of Canada is Toronto.”, shown as verified |
| Use another or a smaller model | **Accepted.** Same case: the model is the provider's word | Same |
| Ignore the settings | **Accepted.** 400 words for a limit of 8 tokens | Same run |
| Sign without executing | **Accepted** | Same run |
| Serve an old answer to a new question | **Accepted** | The same stolen text for two tasks |
| Lie about time and token counts | **Accepted.** 100,000 tokens in 1 ms | Same run |
| Lie about its hardware | **Accepted.** “NVIDIA H200 x8”, correctly signed | Same run |
| Change the answer after signing it | Refused | `verify.test.mjs` |
| Reuse the receipt of another task, or anchor two for one task | Refused | Same, and RFC 0005 |
| Answer in another provider's name | Refused | Same |
| Replay someone's request | Refused, after a restart too | `provider_durability` |

**The measurement of the gateway does not change this.** Three test questions with known answers show that a provider *can* answer, not that it does so later.

Four words, not to be mixed:

| | Meaning | We have |
|---|---|---|
| **Signed claim** | Someone said it, and cannot deny it | Receipts, declarations |
| **Measurement** | We observed it once, from here | Time to answer, receipts verified |
| **Attestation** | Hardware signed what it booted | The verifier, tested on a captured report. No live run |
| **Verifiable computation** | Anyone can check the result itself | **Nothing yet** |

## 3. Who can read the question and the answer

A random word was sent through the live system and searched for, as administrator, during the request and after it.

| Who | Reads it? | Detail |
|---|---|---|
| Person's browser | Yes | In the tab, until it closes or signs out |
| **Gateway's operator** | **Yes** | In memory. **And in a temporary file for the length of the request**, then deleted |
| **Provider** | **Yes** | It computes on clear text |
| **Administrator of the provider's computer** | **Yes** | In the engine's memory (25 copies) and the provider's (7 copies), **still there seconds after the answer** |
| Provider's disk | No clear text in 116 files or the system journal | The state is encrypted, but its key is on the same computer. Questions are dropped at the end, answers kept a day |
| Validators and chain observers | No | They see accounts, times, sizes of activity, and hashes. The salt prevents guessing a short question |
| Other consumers | Not by any route offered | One engine serves everyone: if it is compromised, it sees every later question |
| A job | Not the others' questions | Proven isolation: no file, key, network or other process |

| Protection | State |
|---|---|
| In transit | TLS 1.3 from one machine to another. On computer A both are on one machine, and the link is local and in clear. **TLS ends at the gateway, then at the provider. This is not end-to-end confidentiality** |
| At rest | Encrypted at the provider. Not against its administrator |
| **During execution** | **None** |

**Not searched:** Windows' page file, freed disk blocks, and the gateway's own memory.

## 4. Can the same request give the same bytes?

Qwen3-4B Q4_K_M, llama.cpp b11669, processor only, 12 questions of up to 120 tokens, eight at temperature 0 and four at 0.7 with a seed. Both texts and
token probabilities were compared with those of Computer A
([run](https://github.com/MbongoChain/mbongo-chain/actions/runs/49995794119)).

| Machines | Instruction set | Same texts | Same probabilities |
|---|---|---|---|
| Computer A (Core i7-8850H), 6 and 3 threads, restarted | AVX2 | 12 of 12 | 12 of 12 |
| 4 servers, AMD EPYC 7763, 4 and 2 threads | AVX2 | 12 of 12 | 12 of 12 |
| Intel Xeon 6973P-C, 4 and 2 threads | **AVX2 imposed** | **12 of 12** | **12 of 12** |
| Intel Xeon Platinum 8573C, 4 and 2 threads | **AVX2 imposed** | **12 of 12** | **12 of 12** |
| The same two Xeons, left to choose | AVX-512 or AMX | 2 and 1 of 12 | 0 of 12 |
| Computer A, **Windows build** of the same version | AVX2 | 3 of 12 | 0 of 12 |

**Then on real answers.** Three answers of the private network were computed again by another process: three of three identical, at temperature 0.7 too. The
control: another seed, another temperature, one token less, or one space more all gave other bytes. Top-p 0.79 for 0.80 did not, because the answer is
the same: **re-execution checks the answer, not the settings as such.**

**This corrects two earlier rules.** G3's host class named the processor's model: here it does not matter, while the exact program and the instruction set do. And the approved
direction offers no T2 for a model that samples: with a fixed seed, sampling was reproduced too.

**Limits:** one model, one engine version, 12 questions, seven machines, no concurrent request, no GPU. A count, not a proof for every question.

## 5. Established approaches

| Approach | What it gives | Trusts | Cost reported | Here |
|---|---|---|---|---|
| **Recompute and compare bytes** (ours; [Cankaya 2026](https://icml.cc/virtual/2026/78626) reports the same for GPU engines) | The answer is the one the model gives | The verifier | One more execution. 13 to 17 s here | **Demonstrated** |
| Replay with tolerance: [DiFR](https://arxiv.org/html/2511.20621v1), [TOPLOC](https://arxiv.org/abs/2501.16007), [VeriLLM](https://arxiv.org/html/2509.24257v4) | Detects another model or precision, statistically, in spite of different hardware | Verifier, thresholds | Less than generating: one pass over the text | Later, for GPUs. Needs the engine's inner values |
| Reproducible operators: [RepOps](https://arxiv.org/html/2502.19405v1), [BitExact](https://arxiv.org/abs/2612.14014) | Same bytes on different GPUs | One honest provider in the group | 60 to 98 % slower (RepOps) | No: other engines |
| Optimistic, with fraud proofs: [opML](https://arxiv.org/abs/2401.17555) | A dispute settles one step | One honest checker, and a waiting time | Cheap if nobody lies | Needs reproducibility first, and an RFC |
| **Zero-knowledge**: [zkLLM](https://arxiv.org/html/2404.16109v1), [FlashProve](https://www.anthropic.com/research/provable-inference) | A proof anyone can check | Mathematics | FlashProve: about 72 times the GPU time, on an H100; 19 MB; 17 s to check. Integer weights, no random choice, 1,024 tokens. A research prototype | No hardware for it. **Watch** |
| **Attested hardware**: SEV-SNP, TDX, [confidential GPUs](https://arxiv.org/html/2409.03992v4) | Known software, **and memory the host cannot read** | The manufacturer, and no physical access | Below 9 % on an H100 or H200 | **The only practical answer to section 3.** No such machine here |
| Encrypted computing: [FHE](https://arxiv.org/html/2601.18511v1), [MPC](https://arxiv.org/abs/2307.12533) | Nobody sees the data | Mathematics, or servers that do not collude | 33 s a token on 8 GPUs; 200 s a token with 3 servers, for a 7B model | No |

**Two cautions.**

- **Attested hardware was broken in 2025 by someone with physical access** and a device under $1,000: [TEE.fail](https://tee.fail/) forged reports that check as genuine.
  Intel and AMD consider such attacks out of scope. A provider owns its machine, so it *has* physical access. Attestation raises the cost of cheating. It does not replace re-execution.
- **Verification and confidentiality pull apart.** Whoever recomputes must see the question. So only the person, or someone they accept, may verify.

**Post-quantum.** Re-execution and BLAKE3 commitments do not rest on the mathematics a quantum computer breaks. Signatures (Ed25519) and key exchange (X25519) do. Every new
format below therefore names its algorithms. The migration itself stays with #248, after the v0.5 lock.

## 6. Proposed architecture

Four layers, each useful without the next.

```text
 4  hidden from the provider     attested machine: key released only to known software (K)      needs a machine
 3  less clear text              no temporary file, gateway that cannot read, short memory      software only
 2  checked by someone else      an independent verifier signs and anchors its verdict          needs a second person
 1  the answer is recomputed     fixed program, full order, same bytes or not                   ← first
 0  the answer is attributed     task, receipt, signatures                                      exists
```

| Guarantee asked for | Today | After | Assumes |
|---|---|---|---|
| Model identity | The provider's word | **1:** another model gives other bytes | The verifier holds the right file, checked by its hash |
| Execution integrity | None | **1:** for each answer recomputed | Same program and instruction set |
| Binding of inputs, outputs and settings | Partial | **1:** every setting that changes an answer is in the order | BLAKE3 |
| Replay resistance | Requests and receipts | **1:** an old answer to a new question gives other bytes | |
| Consumer-side verification | Attribution only | **1:** the consumer recomputes. **2:** someone else does | 2: that verifier does not collude |
| Confidentiality from outsiders | Chain and network: yes. Gateway: no | **3:** the gateway too | The browser's page is the right one |
| Confidentiality from the provider | None | **4** | The manufacturer, and no physical attack |
| Hardware claims | The provider's word | **4:** the processor only. Otherwise never claimed | |

**Layer 2 needs no protocol change.** Verifying is itself a job: an ordinary `ComputeTask` whose answer is the verdict, with its own receipt. Making the chain act on a verdict
would need an RFC, and is not proposed.

**Layer 3, smallest first:** hand the question to `job_client` without a file; encrypt it in the browser for the provider's declared key, so that the gateway carries what it cannot
read; restart the engine on a schedule to clear its memory. Until then, whoever does not trust the gateway runs their own.

**Layer 4 is written and not shown.** It needs an SEV-SNP guest. Neither computer A, as seen from its Linux side, nor the producer exposes one. Renting one costs money: a separate decision (#144).

**A GPU would be another class.** Its bytes will differ, so it needs its own verifier, or the tolerant methods. One more reason for doing the processor first.

## 7. First step: recomputed answers

**The reusable capability:** T2 for `mbongo-job:v1` jobs marked `BIT_EXACT_PINNED`. It is gate G3, narrowed to what was measured.

| Part | Change | Size |
|---|---|---|
| **The order** | Job parameters name the engine build and its file hashes, the instruction set, context size and every sampling setting. Runtime revision `replayable-1`. Determinism `BIT_EXACT_PINNED`, in place of `NON_DETERMINISTIC` | Small |
| **The answer** | Time leaves the signed bytes: today it makes every answer unique. It is shown as the provider's word | Small |
| **The provider** | The installer keeps one instruction set, AVX2. The runner refuses an order for another | Small |
| **The verifier** | A program that takes an order, a question, an answer and a receipt, makes the existing checks, computes the answer again with its own engine, and says `MATCH`, `MISMATCH` or `NOT_APPLICABLE` | The main work |
| **The gateway** | Recomputes none, some or all answers, by a setting. A mismatch suspends the provider and keeps the evidence | Medium |
| **The page** | Says “Signed by the provider”, then “Computed again by …: same answer”. Never “verified” for a signature alone | Small |

**Unchanged:** every protocol document, `mbongo-job:v1`, `mbongo-infer:v1`, the isolation, the CV profile. The present runtime revision stays until the new one is accepted.

**Cost.** One recomputed answer costs what the answer cost. With 10 % recomputed at random, a provider that always cheats passes 22 answers with a probability below 10 %, and 44 below 1 %. One
that cheats once is caught once in ten. The rate is the operator's choice, and the page says which answers were recomputed.

### Acceptance criteria, fixed before the work

| # | Test | Required |
|---|---|---|
| V1 | 50 questions, three times each, with restarts, at temperature 0 and above | 150 of 150 identical |
| V2 | The same 50 on at least two processor makers, with different thread counts | 100 % identical. **If not, the class is corrected and no T2 is claimed** |
| V3 | Real answers of the private network, recomputed on another machine than the provider's | 20 of 20 `MATCH` |
| V4 | Providers that invent the answer, ignore the settings, or serve an old one | All `MISMATCH` |
| V5 | A provider running another model, and the same model at another precision, honest otherwise. Needs two more model files | Both seen over 20 questions each, with the count of answers that stayed identical published |
| V6 | A provider that leaves the engine free to choose its instruction set | `NOT_APPLICABLE` if it says so. `MISMATCH` if it hides it |
| V7 | One byte changed in the order, the question, the answer or the receipt | Refused before anything is computed, with the name of the check |
| V8 | The verifier has another engine build, instruction set or model file | `NOT_APPLICABLE`. Never a match, never an accusation |
| V9 | Lies about time, tokens or hardware alone | **Not detected, and shown as the provider's word.** The test fails if they are shown as verified |
| V10 | 200 answers of an honest provider | No `MISMATCH` |
| V11 | A `MISMATCH` in the gateway | The provider is suspended, the answer is marked, and the evidence is enough for a third person to repeat the check |
| V12 | Every existing test: isolation, access, receipts, vectors | Unchanged, and passing |

Every comparison states how many items it expects before it compares. A verifier that crashed is a failed test, not a detection.

**What it will not prove:** that an answer is true; that the provider itself computed it, rather than obtaining the same bytes elsewhere; what it did with the question; anything
about answers that were not recomputed; or independence, when provider and verifier belong to the same person. **Today both are ours.**

### What our own hardware can show

| | Computer A | Computer B | GitHub servers | Producer |
|---|---|---|---|---|
| Recompute and compare | Yes, under Linux | No: its processor has no AVX2 | Yes, synthetic questions only | Never: it produces blocks only |
| Independent verifier | No: same owner | No | No: same owner | No |
| Attested execution | No | No | No | No |

## 8. Order of work and decisions

| # | Step | Needs | Decision |
|---|---|---|---|
| **1** | **Recomputed answers** (section 7) | Nothing new | **Approve G3 in this narrowed form, with the corrected class** |
| 2 | The gateway's temporary file, then encryption from the browser to the provider | Nothing new | After 1 |
| 3 | An independent verifier, as a job with its own receipt | A second person: the first external provider can be one | With that admission |
| 4 | Live attested run (#144), then the model inside it | A rented machine | Yours: it costs money |
| 5 | Tolerant replay for GPUs; proofs | A need, and hardware | Not now |

**When to look at proofs again:** when an open implementation proves a 4-billion model with random choices, on a machine we have, in under ten minutes an answer.

**Unchanged:** amendment 0007-A1 (#304), storage schema, v0.5 lock, then post-quantum (#248). A1, A5, A6 and S4 stay open and are not accepted. GPU, several models and resource markets are suspended.

**Already in the repository, and reused:** the levels T0 to T5, the host class, the job contract's determinism field, the policy's evidence levels, the attestation contract and its verifier.
**Not proposed again:** useful work in consensus, validators that execute, and proofs on the chain, all withdrawn by `VISION_v2`.
