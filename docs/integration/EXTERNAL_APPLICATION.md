# External application

How an application that is not part of MbongoChain can use the supported AI workflow. This is a concept to copy from, not
a product: synthetic data only.

```text
your application ──> mbongo-mvp ──> mvp_service (provider)
       |                 └──> your node ──> chain: task, then receipt
       └── keeps its own record: document, outcome, evidence, human decision
```

[`examples/04-document-extraction.mjs`](examples/04-document-extraction.mjs) does it in one file, with no dependency:

```bash
MBONGO_MVP_BIN=$(command -v mbongo-mvp) \
node docs/integration/examples/04-document-extraction.mjs DOC-1 crates/mbongo-compute/fixtures/synthetic-cv.txt
```

It needs the service and the variables of [AI inference](AI_INFERENCE.md). Set `MBONGO_GENESIS` for another network than
the dev one. It prints the application's own record:

```json
{ "documentId": "DOC-1", "outcome": "verified", "needsHumanReview": true, "profile": { }, "evidence": { "taskId": "…", "taskHeight": 10012, "receiptHeight": 10027 } }
```

## What belongs where

| In your application | On the chain |
|---|---|
| The document, the profile, your users, your rules, the human decision | A fingerprint of the input, a fingerprint of the result, who asked, who answered |

## Rules the example follows

1. **Use the profile only if the outcome is `verified`.** Rejected, failed and missing are different cases.
2. **Verified does not mean correct.** A person reviews each profile. Never reject or rank a candidate on it alone.
3. **Keep the task id and the heights** with your record. They are your evidence later.
4. **Call it from a server.** The key signs for your account: no browser, no mobile application.
5. **Expect about a minute per document,** one at a time. Queue on your side.
