# Independent verification: an answer computed again (G3, reduced)

| | |
|---|---|
| **Status** | **PROPOSED** (2026-12-17). Works, and is not merged or in service |
| **Authority** | [`G3_REEXECUTION_PREREQUISITES.md`](G3_REEXECUTION_PREREQUISITES.md), whose host class is corrected below. RFC 0005 wins on tasks and receipts |
| **Kind** | Non-consensus, off-chain. No task, receipt, job, transaction or RPC format changes |
| **Code** | `crates/mbongo-compute/src/replay/`, `mbongo_verifier`, `scripts/verification/`, `mbongo-chat/verification.mjs` |
| **To use it** | [`VERIFY_ANSWERS.md`](../integration/VERIFY_ANSWERS.md) |

A verifier takes the order, the question and the answer, reads the task and its receipt **from its own node**, computes the answer again with its own engine, compares bytes, and signs a report.

## What each level says

| Level | It shows | It does not show |
|---|---|---|
| **T0** Receipt authentic | This provider signed these bytes for this task, and the receipt is on the chain | Where the bytes come from |
| **T1** Result intact | The bytes are the receipt's, and have the type the order asked for | That anything was computed |
| **T2 Independently reproduced** | The order, in its stated environment, gives exactly these bytes: someone else did it again | **Who computed them first, on what, or that they are true** |
| T3 Several executors agree | Not built | |
| T4 Attested execution, hardware attestation | Not assessed by this verifier. No hardware for it is in service | |
| T5 Cryptographic proof of execution | Not built | |

**A copied answer passes T2, and must.** A provider that got the right bytes elsewhere gives the client the right answer, and nothing in those bytes says otherwise. Every report therefore holds
`original_execution: NOT_ESTABLISHED`, whatever its outcome, and a report that says anything else is not signed, and is refused when read. A replayed or substituted answer is seen **only when its bytes are wrong**.

## The four outcomes

| Outcome | When | Level |
|---|---|---|
| `REPRODUCED` | Computed again: same bytes | T2 |
| `MISMATCH` | Computed again **twice**: the same other bytes both times | T1 |
| `INCOMPATIBLE_ENVIRONMENT` | The order names no environment, one that nobody showed to repeat, or one this verifier does not have. Nothing is computed. The report names each field that differs | T1 |
| `UNAVAILABLE` | The engine failed, or the verifier's own two answers differ. Or no report at all: it was away, busy, or refused | T1, or no report |

- **Evidence that does not hold together gets no report.** It is refused before anything runs, with the name of the check, such as `OUTPUT_COMMITMENT` or `RECEIPT_SIGNATURE`.
- **A mismatch is a difference, not an accusation.** The environment of the first run is the provider's word, and only T4 could bind it.
- **No success without a run.** `REPRODUCED` needs a completed execution and equal commitments. Code checks it when a report is signed, and again when it is read.

## The environment

`mbongo-replay-environment:v1` holds everything outside the request that can change a byte. The order carries it, so the task on the chain commits to it.

| Bound | Where |
|---|---|
| Engine: family, revision, **digest of every file it can load**, instruction set | `environment.engine` |
| Model file | `environment.model`, and `model_sha256` |
| Tokenizer and chat template | `environment`. Here both are inside the model file, so its hash covers them |
| Context size, one request at a time, no GPU, no reuse of a previous prompt | `environment.arguments` |
| **Runner:** its contract, and the digest of its own files | `environment.runner` |
| What the runner adds to a request for this engine, by the engine's own names | `environment.request` |
| Seed, temperature, `top_p`, `top_k`, `min_p`, penalties, the order of the samplers, length limit | The order's `params` |
| Output format (JSON schema) | `params.response_schema` |
| Messages, the whole conversation included | The input, committed to by the task |

The reference is [`llama.cpp-b11669-x86-64-avx2.json`](../../mbongo-chat/environments/llama.cpp-b11669-x86-64-avx2.json): the official Linux archive of llama.cpp b11669, with its AVX2 kernels only, and Qwen3-4B Q4_K_M.

**This corrects the host class of G3 §3.** The processor's model and the number of threads are not part of it: they were measured to change nothing. The set of kernels is: left to itself, the engine takes the fastest
for each processor, and those give other answers. So a provider's installer removes the others.

**The runner is part of it.** It turns an order into a request, so two versions of it can ask the same engine for different things. It was left out at first: a provider and a verifier with different
ones looked the same, and an honest answer could have been a `MISMATCH`. Now each side measures the files of its own runner when it starts, and does not start if they are not the ones its environment names.
Two sides with different runners, or different additions, get `INCOMPATIBLE_ENVIRONMENT` with `DIFFERENT:runner.files_sha256` or `DIFFERENT:request`: nothing is computed and nobody is suspended. An order that names no runner names no environment.

**`request` belongs to one engine.** Here it holds `reasoning_format: none` for an order with a schema, which keeps llama.cpp from answering with its reasoning only. The runner sends what the order's environment says,
and the verifier compares it without knowing what it means. DeepInfer's is empty: nothing says that it knows this setting.

**A change to `runner.mjs` or `canonical.mjs` is therefore another environment.** Put the result of `node mbongo-chat/environment.mjs runner mbongo-chat` in the reference, and correct the vector: a test fails until both are done.
Then providers, verifiers and gateways change together. Until they have, answers are only signed, or `INCOMPATIBLE_ENVIRONMENT`.

**Left out of the answer:** the time the model took. It was in the signed bytes, and made every answer unique. These answers show only the total time that the gateway measured.

## Another engine

The contract names no engine. Three parts exist for one: a [`RuntimeAdapter`](../../crates/mbongo-compute/src/job/runtime.rs) or an `mbongo-runner:v1` program to run it, an environment to name it, and a line in
[`replay/backend.rs`](../../crates/mbongo-compute/src/replay/backend.rs) that says which settings it needs and **whether anyone showed that it repeats**. An engine that is only intended gets `BACKEND_NOT_DEMONSTRATED`.
DeepInfer is there as intended: see its [assessment](DEEPINFER_ASSESSMENT.md).

## Who verifies

| | |
|---|---|
| Identity | A key of its own, never a provider's. The gateway's operator chooses the verifier, by its address. A report by anyone else is refused |
| Callers | Only listed accounts, with the same signed requests as a provider, on loopback |
| Independence | Another account, process, engine copy and key. **When the same person runs both, it is another environment and not another witness.** The page says which |
| What it shares with the provider | The same program for the engine, and the same runner. **An error in them is repeated, not found** |

**Privacy.** A verifier must read the question. So one that somebody else runs is asked only when a person asks for it, after the page says who will read the conversation. One of the same operator can be automatic: it adds no reader.
The verifier keeps questions and answers in memory, and its reports hold neither. Nothing here hides a conversation from the gateway's operator, the provider or the verifier.

## What the gateway does

It asks for replayable answers from the providers that declare the reference environment, and gives the person the evidence of each answer. It keeps no copy. On `MISMATCH` it suspends the provider until its operator resumes it. It keeps the signed report, which has no content.

## Acceptance criteria

> **These figures are from before the runner was named in the environment.** A request without a schema is the same as then. The acceptance in CI runs again with the present environment, and adds answers with a schema;
> the comparison of 900 answers on six machines does not.

Fixed before the work, in the proposal. Run on 2026-12-17, with llama.cpp b11669 and Qwen3-4B, on disposable GitHub machines and a laptop. Every comparison first checks how many items it has.

| # | Required | Found | |
|---|---|---|---|
| V1 | 150 of 150 identical, with restarts | **900 of 900:** 50 questions, three runs on each of six machines | Met |
| V2 | The same on two processor makers, other thread counts | One digest on all six: AMD EPYC 7763 and 9V74, Intel Xeon 6975P-C, 1 to 4 threads | Met |
| V3 | 20 answers **of the private network**, on another machine | 20 of 20 on each of three machines, **but the answers come from a local test chain** made on an Intel laptop | **Not met** |
| V4 | Invented, other settings, stale: all `MISMATCH` | 8 of 8 false answers | Met |
| V5 | Another model and another precision seen, over 20 questions each | Qwen2.5 1.5B: 20 seen. The same model in Q5_K_M: 18 seen, **2 gave the same bytes** | Met |
| V6 | Another instruction set: incompatible if said, `MISMATCH` if hidden | Said: yes. Hidden: 15 of 20 seen, **5 gave the same bytes** | **Partly met** |
| V7 | Any changed evidence refused, with the check's name, before computing | Ten cases, and nothing computed | Met |
| V8 | Another build, instruction set or model at the verifier: never a match, never an accusation | Ten cases, the field named each time | Met |
| V9 | Lies about time, tokens or hardware not shown as verified | Hardware: not seen, and not shown. Time: no longer signed. **Tokens: seen,** because they are in the signed bytes | Met, better than expected for tokens |
| V10 | 200 honest answers, no `MISMATCH` | 200 of 200 reproduced | Met |
| V11 | Provider suspended, answer marked, evidence that others can check again | Yes, and checked again from the evidence file alone | Met, by the same person |
| V12 | Every existing test unchanged and passing | All pass. One existing assertion lists the gateway's status, and gained the new `verifier` field | Met, with that change |

**V3** needs the private network, which the laptop could not reach that day. **V6** cannot be met as it was written: an answer that another computation also gives is the right answer, and nothing in it shows how it was made.
One verification is therefore weak evidence about a provider's set-up, and many are strong. With 15 of 20 seen, four answers verified at random leave a hidden instruction set less than 1 % unseen.

Also tested: a verifier or its engine killed while it computes (`UNAVAILABLE`, and both come back), a caller nobody accepted, a forged report, a report by another verifier or about another task.

**Plaintext.** A question with a random mark was searched for, as text, hex and base64, in temporary files, both services' directories, the journal, and every process's arguments and environment: continuously while it was answered and
while it was verified, and once after each. Nothing was found. Memory was not searched: the question is there while it is needed.

### What it costs

| | Answer, as the gateway sees it | Verification |
|---|---|---|
| Laptop, Intel i7-8850H, 20 answers of up to 120 tokens | 17.3 s | 11.8 s |
| GitHub, 4 virtual processors, 200 answers of up to 70 tokens | 7.6 s | 5.3 s |

Medians. A mismatch takes twice as long. The verifier needs about 3 GB of memory of its own, and the model file. Waiting for blocks is part of an answer's time, not of a verification's.

## Limits

- **Everything here was run by one person.** No independent operator has verified an answer yet.
- **The runner is measured when a service starts,** like the engine, and not again for each job. Node.js, which runs it, is not named: no difference between its versions was looked for.
- **AVX2 only.** A provider or verifier without it cannot take part. One engine, one model, one request at a time.
- **An answer that was not computed again is only signed.** Nothing follows for it from the others.
- **A liar is not seen when another computation gives the same bytes.** The table above says how often.
- **Verifying costs as much as answering,** and twice that for a mismatch.
- **The engine's own faults** are repeated faithfully, like the model's mistakes and any instruction hidden in the question.
