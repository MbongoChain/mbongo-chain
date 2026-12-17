// What the gateway does with a verifier's word. The verifier itself is tested in crates/mbongo-compute/tests/replay_verification.rs.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { canonical } from "../canonical.mjs";
import { environmentDigest, recompute } from "../compute.mjs";
import { RUNNER_FILES, filesDigest, runnerDigest } from "../environment.mjs";
import { registry } from "../providers.mjs";
import { ENVIRONMENT } from "../setup.mjs";
import { createVerification } from "../verification.mjs";

const executor = "e1".repeat(32);
const evidence = { task_id: "01".repeat(32), task_height: 4, receipt_height: 6, job_spec: "7b7d", input: Buffer.from("CANARY-QUESTION").toString("hex"), output: "00" };
const signed = (outcome) => ({ outcome, reasons: [], report: { subject: { task_id: evidence.task_id, executor }, issued_at: 9 }, signed: { report: "{}", signature: "00" } });

function setting(result, verifier = { name: "V", address: "0x01", operator: null, automatic: true }) {
  const dir = mkdtempSync(path.join(os.tmpdir(), "mbongo-verification-"));
  const providers = registry(dir);
  providers.save([{ name: "A", executor: `0x${executor}` }, { name: "B", executor: "0x02" }]);
  const verification = createVerification({ dir, providers, verifier: () => verifier, recompute: async () => (typeof result === "function" ? result() : result) });
  return { dir, providers, verification };
}

test("a mismatch suspends that provider only, and keeps the signed report without any content", async () => {
  const { dir, providers, verification } = setting(signed("MISMATCH"));
  assert.equal((await verification.verify({ name: "Ada" }, evidence)).outcome, "MISMATCH");
  const [a, b] = providers.list();
  assert.deepEqual(a.suspended, { at: 9, task_id: evidence.task_id, reason: "VERIFICATION_MISMATCH" });
  assert.equal(b.suspended, undefined);
  const files = readdirSync(path.join(dir, "reports"));
  assert.equal(files.length, 1);
  for (const file of [path.join(dir, "reports", files[0]), path.join(dir, "providers.json")]) assert.ok(!readFileSync(file, "utf8").includes(evidence.input.slice(0, 12)));
  providers.suspend("A", null);
  assert.equal(providers.list()[0].suspended, undefined);
});
test("no other outcome suspends anyone", async () => {
  for (const outcome of ["REPRODUCED", "INCOMPATIBLE_ENVIRONMENT", "UNAVAILABLE"]) {
    const { providers, verification } = setting(signed(outcome));
    assert.equal((await verification.verify({ name: "Ada" }, evidence)).outcome, outcome);
    assert.ok(providers.list().every((p) => !p.suspended));
  }
});
test("a verifier that does not answer is UNAVAILABLE, with no report", async () => {
  const config = { verifier_client: path.join(os.tmpdir(), "no-such-program"), rpc_url: "", rest_url: "" };
  assert.deepEqual(await recompute(config, { url: "", address: "", client_key_file: "" }, evidence), { outcome: "UNAVAILABLE", reasons: ["VERIFIER_FAILED"], report: null, signed: null });
});
test("without a verifier, or with something else than evidence, nothing is asked", async () => {
  await assert.rejects(setting(signed("REPRODUCED"), null).verification.verify({ name: "Ada" }, evidence), { code: "not_found" });
  const { verification } = setting(() => assert.fail("asked"));
  for (const bad of [null, {}, { ...evidence, input: "zz" }, { ...evidence, task_height: "4" }, { ...evidence, more: "00" }]) {
    await assert.rejects(verification.verify({ name: "Ada" }, bad), { code: "invalid_request" });
  }
});
test("one verification at a time for each person, and one run by somebody else is never automatic", async () => {
  let finish;
  const { verification } = setting(() => new Promise((r) => { finish = () => r(signed("REPRODUCED")); }), { name: "V", operator: "Somebody", automatic: true });
  assert.equal(verification.describe().automatic, false);
  const first = verification.verify({ name: "Ada" }, evidence);
  await assert.rejects(verification.verify({ name: "Ada" }, evidence), { code: "busy" });
  finish();
  await first;
});
test("the environment in use names the runner of this repository, with all that it imports", () => {
  const here = fileURLToPath(new URL("..", import.meta.url));
  const imported = RUNNER_FILES.flatMap((file) => [...readFileSync(path.join(here, file), "utf8").matchAll(/(?:from|import)\s*\(?\s*"(\.[^"]*)"/g)].map((m) => path.basename(m[1])));
  assert.ok(imported.length >= 1, "no import was read");
  assert.deepEqual([...new Set(["runner.mjs", ...imported])].sort(), RUNNER_FILES);
  assert.deepEqual(ENVIRONMENT.runner, { contract: "mbongo-runner:v1", files_sha256: runnerDigest(here) }, "the runner changed: see environment.mjs");
});
test("environments and engines have the same digests as in Rust", () => {
  const vector = JSON.parse(readFileSync(new URL("../../test-vectors/job/replay-environment-v1.json", import.meta.url), "utf8"));
  assert.equal(vector.environments.length, 2);
  for (const e of vector.environments) {
    assert.equal(canonical(JSON.parse(e.canonical)), e.canonical);
    assert.equal(environmentDigest(JSON.parse(e.canonical)), e.digest);
  }
  assert.equal(canonical(ENVIRONMENT), vector.environments[0].canonical, "the environment in use is the one in the vector");
  const dir = mkdtempSync(path.join(os.tmpdir(), "mbongo-files-"));
  mkdirSync(path.join(dir, "sub"));
  writeFileSync(path.join(dir, "engine"), "1");
  writeFileSync(path.join(dir, "sub", "kernel"), "2");
  const sha = (t) => createHash("sha256").update(t).digest("hex");
  assert.equal(filesDigest(dir), sha(`[{"name":"engine","sha256":"${sha("1")}"},{"name":"sub/kernel","sha256":"${sha("2")}"}]`));
  rmSync(dir, { recursive: true });
});
