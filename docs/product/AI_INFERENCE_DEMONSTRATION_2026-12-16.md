# Technical notes: first AI inference on the private network

| | |
|---|---|
| **Status** | **INFORMATIVE.** A record of one run. It is not a software release, a benchmark or an acceptance test, and S4 is not accepted |
| **Date** | 2026-12-16, 15:45 to 15:46 UTC |
| **Network** | `mbongo-private-1`: private, experimental, test balances only |
| **Code** | Built from `dev` `7eedaab3`, whose crates are identical to the deployed commit `36888ab6`. No code was changed |

## What was shown

A real language model read a document, returned structured data, and left a receipt on the chain that the client could
check against the result.

**The workflow is document extraction:** the text of a CV in, a JSON profile out. It is not a chat application, and the
model was not used for anything else.

## How it ran

| | |
|---|---|
| Tools | `mvp_service` and `mbongo-mvp`, existing ([`MVP_HTTP_CLI.md`](MVP_HTTP_CLI.md)) |
| Profile | `mbongo-infer:v1 / kaayu-cv-extract:v3` |
| Model | Qwen3-4B-Instruct-2507, Q4_K_M, SHA-256 `3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597`, checked at start-up |
| Runtime | llama.cpp build 11669 (`620d2225c`), CPU only |
| Machine | A laptop with an Intel Core i7-8850H (6 cores) and 32 GB of memory, on Windows 11 and mains power |
| Input | The repository's synthetic CV, `crates/mbongo-compute/fixtures/synthetic-cv.txt`. No real person |
| Route | Through follower-01 to the producer, over authenticated forwarding |

## What was measured

| | |
|---|---|
| Inference | 56.9 s |
| From submission to verified result | 73.9 s, including the wait for two blocks |
| Model cold start | 4.0 s |
| Tokens | 1,161 in, 271 out |
| Result | 1,176 bytes: 3 positions, 1 degree, 2 languages, 7 skills, 1 certification, a location, a level and a summary |
| Processor | 5.98 cores on average during inference; 341 CPU-seconds in all |
| Memory, model process | 5.4 GB working set at the peak, which includes the mapped model file |
| Attempts | 1 |

## What is on the chain

| | |
|---|---|
| Task | `0x7189884902c5da956fd54f6e5d8595c85153bc3276b75ad5fd0fe0ff2e94e8f0`, block 8353 |
| Task transaction | `0xa8a202eb5388308d3ad5ba6ab47d0f2fc5fa4a353b9e836b8b23ee3a1bc8c23f` |
| Receipt transaction | `0x5abfd9a3d5cd0020e1977bff9f027017c1a368796b02e8efba252153fa64adde`, block 8366 |
| Agreement | Both blocks were read from the producer and from follower-01, and were identical |
| Privacy | A search for distinctive words of the CV found none in either block |

Mbongo Explorer, unchanged and read-only, shows both:

![The compute task in Mbongo Explorer, block 8353](images/ai-inference-2026-12-16-task.png)

![The anchored receipt in Mbongo Explorer, block 8366, with the same task id](images/ai-inference-2026-12-16-receipt.png)

## What the client checked

| Check | Result |
|---|---|
| The receipt is signed by the named executor and belongs to this task | Verified |
| The result bytes are the ones the receipt commits to | Verified |
| The result follows the expected schema | Verified |
| Injection screen | Clear. It is not an accuracy check |
| **The extracted facts are right** | **Not assessed** |

## What this does not show

- **Correctness.** A receipt proves who signed for a result and for which task, not that the result is right.
- **An independent provider.** Client and provider were two processes on one machine, run by the same operator.
- **General model support.** One model, one runtime and one task were used. Others are not supported by this profile.
- **Performance.** One run on one laptop gives no typical figure. The service keeps its state in memory, and runs one job
  at a time.
- **A security review.** The network has had no independent human audit, and its open findings are unchanged
  ([runbook, section 13.5](../runbooks/PRIVATE_NETWORK_DEPLOYMENT.md#135-status)).
