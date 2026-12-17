# DeepInfer and independent verification: assessment

| | |
|---|---|
| **Status** | **INFORMATIVE** (2026-12-17). Read, never run here. **DeepInfer is an intended backend, not a supported one** |
| **Source** | The official repository at commit `cdd32f0ce5827ccdb817745d961d27c5353ec61e` (2026-12-16, Apache-2.0) |
| **Uses** | [`INDEPENDENT_VERIFICATION.md`](INDEPENDENT_VERIFICATION.md): its contract does not depend on an engine |

## What it offers

| Question | What the repository says |
|---|---|
| Model | DeepSeek-V4.1-Flash only |
| Hardware | NVIDIA SM100 with CUDA 13.2 or later, or Huawei Ascend 950. **We have neither** |
| Interface | A Python library that takes prompts or token ids, and returns token ids and their log probabilities. This release has no HTTP server |
| Fixed sampling | A 64-bit `seq_seed` for each request, with a random stream by token position |
| Same answer alone or in a batch | `DEEPINFER_BATCH_INVARIANT=1` with `DEEPINFER_ENABLE_MTP_VARLEN=0`. It documents identical outputs for identical input tokens and sampling parameters |
| How it tests that | 64 sequences, batched and alone, with exact token ids and log probabilities. **In one process, on one kind of hardware** |
| Replaying a claimed answer | `golden_token_ids` forces a given answer, and returns the probability the model gives to each of its tokens |

**It does not claim** that two kinds of accelerator, or two parallel layouts, give the same answer. Its examples ask to keep the checkpoint, the operators' versions and the other settings fixed.

## Compared with what we do

| | llama.cpp, today | DeepInfer, as documented |
|---|---|---|
| Shown here to repeat exactly | Yes: several processors, AVX2 kernels only | **No** |
| What must be fixed | Engine files, AVX2 kernels, model, context, one request at a time | Package and operators, accelerator, parallel layout, two variables, checkpoint, tokenizer |
| Batching | Forbidden: one request at a time | Allowed, if its switch does what it says |
| Cost of a verification | A whole second computation | Perhaps less, with `golden_token_ids`: one pass over the answer. **Not tried, and it needs its own rules: probabilities close to each other are not the same bytes** |

## What is ready for it

| Adapter contract | Where |
|---|---|
| Model, engine, tokenizer, template, arguments and variables | `mbongo-replay-environment:v1`. A directory of weights has a digest too. The accelerator is the `instruction_profile` |
| The runner, and what it adds to a request | `environment.runner` and `environment.request`. What llama.cpp is asked there is not asked of DeepInfer: its `request` is empty until someone shows what it needs |
| Token probabilities | `environment.probabilities`. Absent, because nobody showed that its numbers repeat. If they are only close, it needs a format of its own, with its own rule: nothing of llama.cpp's is required of it |
| Deterministic settings it must have | `replay::backend::DEEPINFER`: the two variables above, and no `min_p`, which it lacks |
| What runs a job | The existing `RuntimeAdapter`, through an `mbongo-runner:v1` program that calls its Python library |
| Whether it may give T2 | `Standing::Intended`: **the verifier answers `BACKEND_NOT_DEMONSTRATED`, whatever the environment says** |

Tests check that its environment fits the format, has the same digest in Rust and in Node, that a missing switch is seen, and that it reaches no level. `InferenceBackend` is not used for it: that trait belongs to the frozen CV workload.

## Before it becomes a supported backend

1. The hardware, and a decision to pay for it.
2. A runner for its library, and a provider that isolates an accelerator. The present isolation does not.
3. The same tests as for llama.cpp: 50 questions three times with restarts, then on a second machine, then in different batches and layouts.
4. Only then, `Standing::Demonstrated`, for the accelerators that were compared.

Nothing was downloaded or installed for this assessment.
