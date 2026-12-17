// The gateway's own verification, with real signatures from the SDK.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { test } from "node:test";
import { pathToFileURL } from "node:url";
import { computeTaskTransactionToWire, signBoundReceipt, signComputeTaskTransaction } from "../../sdk/typescript/dist/index.js";
import { classify, executionSpec, inputCommitment, outputCommitment, readAnswer, recordsInBlock, verifyExecution } from "../compute.mjs";

const fromSdk = createRequire(new URL("../../sdk/typescript/package.json", import.meta.url));
const { ed25519 } = await import(pathToFileURL(fromSdk.resolve("@noble/curves/ed25519.js")));
const secret = (n) => new Uint8Array(32).fill(n);
const address = (n) => ed25519.getPublicKey(secret(n));
const [spec, input, output] = ["spec", "input", "output"].map((s) => Buffer.from(s));

function execution(changes = {}) {
  const task = { version: 1, submitter: address(1), executor: address(2), salt: secret(9), inputCommitment: inputCommitment(input), executionSpec: executionSpec(spec), ...changes };
  const receipt = signBoundReceipt(task, { outputCommitment: outputCommitment(output), metadata: new Uint8Array() }, secret(2));
  return { task, receipt, executor: address(2), spec, input, output };
}
const refused = (execution, reason) => assert.throws(() => verifyExecution(execution), (e) => e.code === "receipt_verification_failed" && e.message.includes(reason));

test("a genuine execution passes every check", () => assert.equal(verifyExecution(execution()).length, 5));
test("another answer is refused", () => refused({ ...execution(), output: Buffer.from("outpuT") }, "exactly these answer bytes"));
test("another question or job is refused", () => {
  refused({ ...execution(), input: Buffer.from("other") }, "for this request");
  refused({ ...execution(), spec: Buffer.from("other") }, "for this request");
});
test("another provider is refused", () => refused({ ...execution(), executor: address(3) }, "the expected provider"));
test("an altered receipt is refused", () => {
  const e = execution();
  refused({ ...e, receipt: { ...e.receipt, outputCommitment: outputCommitment(Buffer.from("x")) }, output: Buffer.from("x") }, "signed the receipt");
});
test("a genuine receipt of another task is refused", () => {
  refused({ ...execution(), receipt: execution({ salt: secret(8) }).receipt }, "is for this task");
});
test("a signed output that is not an answer is refused", () => {
  const good = { choices: [{ finish_reason: "stop", message: { content: "hi" } }], inference_ms: 5, usage: { completion_tokens: 1, prompt_tokens: 2 } };
  assert.equal(readAnswer(Buffer.from(JSON.stringify(good))).content, "hi");
  for (const bad of ["", "null", "{}", JSON.stringify({ ...good, usage: undefined }), JSON.stringify({ ...good, inference_ms: "5" }),
    JSON.stringify({ ...good, choices: [{ finish_reason: "stop", message: { content: 1 } }] }), JSON.stringify({ ...good, choices: [{ ...good.choices[0], finish_reason: "<b>" }] })]) {
    assert.throws(() => readAnswer(Buffer.from(bad)), (e) => e.code === "inference_failed");
  }
});
test("an unreadable transaction does not hide the others in its block", () => {
  const { task } = execution();
  const wire = computeTaskTransactionToWire(signComputeTaskTransaction(task, 0n, secret(1), secret(7)));
  const { tasks } = recordsInBlock({ body: { transactions: [{ payload: { ComputeTask: { version: 9 } } }, { payload: { AnchorReceipt: {} } }, wire] } });
  assert.deepEqual(tasks.map((t) => t.index), [2]);
  assert.deepEqual(tasks[0].value.salt, task.salt);
});
test("job_client's errors are sorted", () => {
  const code = (line) => classify(line).code;
  assert.equal(code("provider unavailable: connect"), "provider_unavailable");
  assert.equal(code("job failed after 1 attempt(s): JOB_LIMIT_WALL_TIME"), "timeout");
  assert.equal(code("timed out: task not included"), "timeout");
  assert.equal(code("job failed after 3 attempt(s): JOB_RUNTIME_FAILED"), "inference_failed");
  assert.equal(code("verification failed: no anchored receipt"), "receipt_verification_failed");
  assert.equal(code("chain: rpc"), "node_unavailable");
  assert.equal(code(""), "inference_failed");
});
