// Which provider answers, and what happens when one does not.
import assert from "node:assert/strict";
import { test } from "node:test";
import { ComputeError } from "../compute.mjs";
import { createPool, measure } from "../providers.mjs";

const model = { id: "m", name: "M", sha256: "ab".repeat(32) };
const user = { name: "Ada" };
const never = new AbortController().signal;
const answer = (provider) => ({ content: provider, finishReason: "stop", usage: {}, mbongo: { status: "verified" } });

/** Providers by name: { latency, state, serves, infer }. */
function pool(providers, now = { at: 0 }) {
  const calls = [];
  const names = Object.keys(providers);
  const entries = () => names.filter((n) => !providers[n].removed).map((name) => ({
    name, executor: name, url: name, client_key_file: name,
    ...(providers[name].suspended && { suspended: providers[name].suspended }),
    ...(providers[name].latency && { measured: { "commercial.latency_ms": providers[name].latency, expires_at: 1e9 } }),
  }));
  const compute = ({ name }) => ({
    declaration: async () => {
      const p = providers[name];
      if (p.state === null) return null;
      const state = p.state ?? "READY";
      return { eligible: ["READY", "BUSY"].includes(state), declaration: { claims: { "availability.state": state, "x.mbongo.isolation": p.isolation ?? "ENFORCED", "x.mbongo.models": p.serves ?? [`m@${model.sha256}`] } } };
    },
    infer: async (request, onStatus, options) => { calls.push({ name, ...options }); return providers[name].infer ? providers[name].infer(onStatus) : answer(name); },
  });
  return { ...createPool({ entries, compute, models: [model], now: () => now.at }), calls };
}
const fails = (code, task_id = null) => async () => { throw new ComputeError(code, code, { task_id }); };
const ask = (p, provider = null, who = user, onStatus = () => {}) => p.infer(who, { model, provider }, never, onStatus);

test("the fastest measured provider answers, and one that cannot serve the model is not asked", async () => {
  const p = pool({ slow: { latency: 900 }, unmeasured: {}, fast: { latency: 100 }, other: { latency: 1, serves: ["x@cd"] }, down: { latency: 1, state: null }, loading: { latency: 1, state: "MODEL_UNAVAILABLE" } });
  const r = await ask(p);
  assert.equal(r.mbongo.provider, "fast");
  assert.deepEqual(r.mbongo.attempts, []);
  assert.deepEqual(p.calls.map((c) => c.name), ["fast"]);
});
test("requests spread over idle providers, one at a time on each", async () => {
  const open = [];
  const infer = () => new Promise((r) => open.push(r));
  const p = pool({ a: { latency: 1, infer }, b: { latency: 2, infer } });
  const both = [ask(p), ask(p)];
  while (open.length < 2) await new Promise((r) => setTimeout(r, 1));
  assert.deepEqual(p.calls.map((c) => c.name), ["a", "b"]);
  open.forEach((r) => r(answer("x")));
  await Promise.all(both);
});
for (const code of ["provider_unavailable", "provider_refused", "timeout", "inference_failed", "receipt_verification_failed"]) {
  test(`after ${code}, another provider gets a new task, and the answer says so`, async () => {
    const p = pool({ a: { latency: 1, infer: fails(code, "0x0a") }, b: { latency: 2 } });
    const seen = [];
    const r = await ask(p, null, user, (s) => seen.push(`${s.status} ${s.provider}`));
    assert.equal(r.content, "b");
    assert.deepEqual(r.mbongo.attempts, [{ provider: "a", code, task_id: "0x0a" }]);
    assert.deepEqual(seen, ["queued a", "failed_over a", "queued b"]);
    assert.deepEqual(p.calls.map((c) => c.elsewhere), [true, false], "the last one is waited for");
  });
}
test("a failure that is not a provider's is not tried elsewhere", async () => {
  for (const code of ["node_unavailable", "cancelled", "invalid_request"]) {
    const p = pool({ a: { latency: 1, infer: fails(code) }, b: { latency: 2 } });
    await assert.rejects(ask(p), { code });
    assert.equal(p.calls.length, 1);
  }
});
test("a provider chosen by name is the only one that sees the conversation", async () => {
  const p = pool({ a: { infer: fails("timeout") }, b: {} });
  await assert.rejects(ask(p, "a"), { code: "timeout" });
  assert.deepEqual(p.calls.map((c) => c.name), ["a"]);
  assert.equal((await ask(p, "b")).content, "b");
});
test("a user's list holds for the fallback too", async () => {
  const p = pool({ a: { latency: 1, infer: fails("timeout") }, b: { latency: 2 }, c: { latency: 3 } });
  const r = await ask(p, null, { name: "Grace", providers: ["a", "c"] });
  assert.equal(r.content, "c");
  assert.deepEqual((await p.providers({ name: "Grace", providers: ["c"] })).map((x) => x.name), ["c"]);
});
test("a provider without isolation serves its operator, and who was given it by name", async () => {
  const p = pool({ open: { latency: 1, isolation: "NONE" }, isolated: { latency: 2 } });
  assert.equal((await ask(p)).content, "isolated");
  await assert.rejects(ask(p, "open"), { code: "provider_unavailable" });
  assert.deepEqual((await p.providers(user)).map((x) => [x.state, x.available]), [["NOT_ISOLATED", false], ["READY", true]]);
  assert.equal((await ask(p, null, { name: "Operator", operator: true })).content, "open");
  assert.equal((await ask(p, null, { name: "Grace", providers: ["open"] })).content, "open");
});
test("when all fail, the error names each attempt", async () => {
  const p = pool({ a: { latency: 1, infer: fails("timeout", "0x0a") }, b: { latency: 2, infer: fails("inference_failed", "0x0b") } });
  await assert.rejects(ask(p), (e) => {
    assert.deepEqual(e.attempts, [{ provider: "a", code: "timeout", task_id: "0x0a" }, { provider: "b", code: "inference_failed", task_id: "0x0b" }]);
    return /2 providers failed/.test(e.message);
  });
});
test("a provider that failed is last for a minute, and is used again after", async () => {
  const now = { at: 0 };
  const providers = { a: { latency: 1, infer: fails("timeout") }, b: { latency: 2 } };
  const p = pool(providers, now);
  await ask(p);
  delete providers.a.infer;
  assert.equal((await ask(p)).content, "b");
  now.at = 61_000;
  assert.equal((await ask(p)).content, "a");
});
test("a provider taken out of the registry gets no new request", async () => {
  const providers = { a: { latency: 1 }, b: { latency: 2 } };
  const p = pool(providers);
  assert.equal((await ask(p)).content, "a");
  providers.a.removed = true;
  assert.equal((await ask(p)).content, "b");
  await assert.rejects(ask(p, "a"), { code: "provider_unavailable" });
});
test("a provider whose answer did not match gets nothing, even by name, until its operator resumes it", async () => {
  const providers = { a: { latency: 1 }, b: { latency: 2 } };
  const p = pool(providers);
  providers.a.suspended = { reason: "VERIFICATION_MISMATCH" };
  assert.equal((await ask(p)).content, "b");
  await assert.rejects(ask(p, "a"), { code: "provider_unavailable" });
  assert.deepEqual((await p.providers(user)).map((x) => [x.state, x.available]), [["SUSPENDED", false], ["READY", true]]);
  delete providers.a.suspended;
  assert.equal((await ask(p)).content, "a");
});
test("measurements are this gateway's, with their tasks and an end", async () => {
  let n = 0;
  const infer = async () => ({ content: ["144", "14", "nineteen, twenty"][n++], mbongo: { task_id: `0x0${n}`, receipt: { height: n }, duration_ms: n * 1000, inference_ms: n === 3 ? 5000 : 500 } });
  const m = await measure({ infer }, model, () => 1_000_000);
  assert.equal(m.level, "CONTROL_PLANE_VERIFIED");
  assert.deepEqual([m["commercial.latency_ms"], m.receipts_verified, m.expected_answers], [2000, 3, 3]);
  assert.deepEqual(m.jobs.map((j) => j.task_id), ["0x01", "0x02", "0x03"]);
  assert.deepEqual(m.jobs.map((j) => j.declared_time_fits), [true, true, false], "a provider that claims more time than passed is seen");
  assert.equal(m.expires_at - m.issued_at, 7 * 86_400);
});
