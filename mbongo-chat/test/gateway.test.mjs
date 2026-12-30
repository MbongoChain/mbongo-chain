// The HTTP side, with a stand-in for each provider.
import assert from "node:assert/strict";
import http from "node:http";
import { after, before, beforeEach, test } from "node:test";
import { ComputeError } from "../compute.mjs";
import { createGateway } from "../gateway.mjs";
import { createPool } from "../providers.mjs";
import { createUsers } from "../users.mjs";
import { mkdtempSync, readFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";

const KEY = "test-key";
const model = { id: "m", name: "M", sha256: "ab".repeat(32) };
const done = { content: "hello", finishReason: "stop", usage: { prompt_tokens: 2, completion_tokens: 1 }, mbongo: { status: "verified", task_id: "0x01" } };
let gateway, port, calls, behave, users, dir;
const entry = { name: "One", executor: "0x01", url: "http://127.0.0.1:1", client_key_file: "k" };
const told = { eligible: true, declaration: { claims: { "availability.state": "READY", "x.mbongo.isolation": "ENFORCED", "x.mbongo.models": [`m@${model.sha256}`] } } };

before(async () => {
  const compute = () => ({
    declaration: async () => told,
    infer: (request, onStatus) => { calls.push(request); return behave(request, onStatus); },
  });
  dir = mkdtempSync(path.join(os.tmpdir(), "mbongo-chat-test-"));
  users = createUsers(dir);
  users.add("Ada", { requests_per_day: 1000, max_waiting: 10 }, KEY);
  const pool = createPool({ entries: () => [entry], compute, models: [model] });
  const node = { status: async () => ({ ready: true, height: 7 }) };
  // The port is part of the check on Host, so it is chosen first.
  port = await new Promise((r) => { const s = http.createServer().listen(0, "127.0.0.1", () => { const p = s.address().port; s.close(() => r(p)); }); });
  const verification = { describe: () => null, verify: async (user, evidence) => ({ outcome: "UNAVAILABLE", user: user.name, evidence }) };
  gateway = createGateway({ verification, pool, node, users, models: [model], port });
  await new Promise((r) => gateway.listen(port, "127.0.0.1", r));
});
after(() => { gateway.close(); gateway.closeAllConnections(); });
beforeEach(() => { calls = []; behave = async () => done; });

function request(route, { method = "GET", headers = {}, body, key = KEY } = {}) {
  return new Promise((resolve, reject) => {
    const req = http.request({ host: "127.0.0.1", port, path: route, method, agent: false, headers: { ...(key && { authorization: `Bearer ${key}` }), ...(body !== undefined && { "content-type": "application/json" }), ...headers } }, (res) => {
      let text = "";
      res.on("data", (d) => (text += d));
      res.on("end", () => resolve({ status: res.statusCode, headers: res.headers, text, json: () => JSON.parse(text) }));
    });
    req.on("error", reject);
    req.end(body === undefined ? undefined : typeof body === "string" ? body : JSON.stringify(body));
  });
}
const ask = (extra = {}, options = {}) => request("/v1/chat/completions", { method: "POST", body: { model: "m", messages: [{ role: "user", content: "hi" }], ...extra }, ...options });

test("everything but the page needs the key", async () => {
  for (const key of [null, "wrong"]) {
    for (const route of ["/v1/models", "/v1/mbongo/status", "/anything"]) assert.equal((await request(route, { key })).status, 401);
    assert.equal((await ask({}, { key })).status, 401);
  }
  const page = await request("/", { key: null });
  assert.equal(page.status, 200);
  assert.match(page.headers["content-security-policy"], /default-src 'none'/);
  assert.equal(page.headers["access-control-allow-origin"], undefined);
  assert.equal(calls.length, 0);
});
test("another host name or origin is refused", async () => {
  assert.equal((await request("/v1/models", { headers: { host: "evil.example" } })).status, 403);
  assert.equal((await request("/", { headers: { host: `evil.example:${port}` } })).status, 403);
  assert.equal((await ask({}, { headers: { origin: "https://evil.example" } })).status, 403);
  assert.equal((await ask({}, { headers: { origin: `http://127.0.0.1:${port}` } })).status, 200);
});
test("models and status, after one answered request", async () => {
  const [m] = (await request("/v1/models")).json().data;
  assert.equal(m.id, "m");
  assert.match(m.mbongo.identity, /not verified/);
  const { providers: [one], ...status } = (await request("/v1/mbongo/status")).json();
  assert.deepEqual(status, { user: "Ada", requests_today: 1, requests_per_day: 1000, waiting: 0, max_waiting: 10, node: true, height: 7, verifier: null });
  assert.deepEqual([one.name, one.state, one.available, one.queue, one.declared.evidence, one.measured], ["One", "READY", true, 0, "CLAIM", null]);
});
test("an answer has the OpenAI shape and its evidence", async () => {
  const answer = (await ask({ max_tokens: 5, temperature: 0, seed: 3 })).json();
  assert.equal(answer.object, "chat.completion");
  assert.deepEqual(answer.choices, [{ index: 0, message: { role: "assistant", content: "hello" }, finish_reason: "stop" }]);
  assert.equal(answer.usage.total_tokens, 3);
  assert.equal(answer.mbongo.task_id, "0x01");
  assert.deepEqual([calls[0].maxTokens, calls[0].temperatureMilli, calls[0].seed], [5, 0, 3]);
});
test("a stream carries the progress, then the answer", async () => {
  behave = async (_, onStatus) => { onStatus({ status: "running", task: { height: 4 } }); return done; };
  const { text, headers } = await ask({ stream: true });
  assert.match(headers["content-type"], /event-stream/);
  const parts = text.trim().split("\n\n");
  assert.equal(parts.pop(), "data: [DONE]");
  const chunks = parts.map((p) => JSON.parse(p.slice(6)));
  assert.deepEqual(chunks.map((c) => c.mbongo.status), ["queued", "running", "verified", "verified"]);
  assert.equal(chunks.map((c) => c.choices[0].delta.content ?? "").join(""), "hello");
  assert.equal(chunks.at(-1).choices[0].finish_reason, "stop");
});
test("bad requests never reach Mbongo Compute", async () => {
  const user = (content) => [{ role: "user", content }];
  const cases = [
    [{ model: "other" }, 404], [{ messages: [] }, 400], [{ messages: user("") }, 400], [{ messages: [{ role: "tool", content: "x" }] }, 400],
    [{ messages: [{ role: "user", content: [{ type: "image_url" }] }] }, 400], [{ messages: user("x".repeat(9000)) }, 400],
    [{ messages: Array(65).fill({ role: "user", content: "x" }) }, 400], [{ max_tokens: 513 }, 400], [{ max_tokens: 1.5 }, 400],
    [{ temperature: 3 }, 400], [{ temperature: "0" }, 400], [{ tools: [] }, 400], [{ n: 2 }, 400], [{ stream: "yes" }, 400],
    [{ response_format: { type: "json_object" } }, 400], [{ messages: user("x".repeat(40_000)) }, 413],
  ];
  for (const [extra, status] of cases) {
    const r = await ask(extra);
    assert.equal(r.status, status, JSON.stringify(extra).slice(0, 80));
    assert.equal(typeof r.json().error.message, "string");
  }
  assert.equal((await ask({}, { body: "{" })).status, 400);
  assert.equal((await ask({}, { headers: { "content-type": "text/plain" } })).status, 400);
  assert.equal((await request("/v1/chat/completions")).status, 405);
  assert.equal(calls.length, 0);
});
test("each failure has its status, and an unverified answer is never sent", async () => {
  for (const [code, status] of [["provider_unavailable", 503], ["node_unavailable", 503], ["timeout", 504], ["inference_failed", 502], ["receipt_verification_failed", 502]]) {
    behave = async () => { throw new ComputeError(code, "reason", { task_id: "0x02" }); };
    const r = await ask();
    assert.equal(r.status, status);
    assert.equal(r.json().error.code, code);
    assert.deepEqual([r.json().mbongo.status, r.json().mbongo.task_id], ["not_verified", "0x02"]);
    const streamed = (await ask({ stream: true })).text;
    assert.match(streamed, new RegExp(`"code":"${code}"`));
    assert.doesNotMatch(streamed, /"content"/);
  }
});
test("one request runs at a time, three wait, and the next is refused", async () => {
  const finish = [];
  let together = 0, most = 0;
  behave = () => { most = Math.max(most, ++together); return new Promise((r) => finish.push(() => { together--; r(done); })); };
  const waiting = [ask(), ask(), ask(), ask()];
  const queued = async () => (await request("/v1/mbongo/status")).json().providers[0].queue;
  while ((await queued()) < 4);
  const fifth = await ask();
  assert.equal(fifth.status, 429);
  assert.equal(fifth.headers["retry-after"], "30");
  for (let i = 0; i < 4; i++) { while (!finish[i]) await new Promise((r) => setTimeout(r, 5)); finish[i](); }
  assert.deepEqual((await Promise.all(waiting)).map((r) => r.status), [200, 200, 200, 200]);
  assert.equal(most, 1);
});
test("a caller that leaves before its turn is dropped, and after it frees the caller only", async () => {
  let finish;
  behave = () => new Promise((r) => { finish = () => r(done); });
  const leave = () => {
    const req = http.request({ host: "127.0.0.1", port, path: "/v1/chat/completions", method: "POST", agent: false, headers: { authorization: `Bearer ${KEY}`, "content-type": "application/json" } });
    req.on("error", () => {});
    req.end(JSON.stringify({ model: "m", messages: [{ role: "user", content: "hi" }] }));
    return req;
  };
  const queued = async () => (await request("/v1/mbongo/status")).json().providers[0].queue;
  const queue = async (n) => { while ((await queued()) !== n); };
  const first = leave();
  await queue(1);
  const second = leave();
  await queue(2);
  second.destroy();
  await queue(1);
  first.destroy();
  await new Promise((r) => setTimeout(r, 50));
  assert.equal(await queued(), 1, "the running task keeps its place");
  finish();
  await queue(0);
  assert.equal(calls.length, 1);
});

test("each user has a key, and one that is removed stops working at once", async () => {
  const key = users.add("Grace");
  const status = (await request("/v1/mbongo/status", { key })).json();
  assert.deepEqual([status.user, status.requests_per_day], ["Grace", 100]);
  assert.equal((await ask({}, { key })).status, 200);
  assert.equal((await request("/v1/mbongo/status", { key })).json().requests_today, 1);
  users.remove("Grace");
  assert.equal((await ask({}, { key })).status, 401);
  assert.equal((await ask()).status, 200, "another user is not affected");
  assert.ok(!readFileSync(path.join(dir, "users.json"), "utf8").includes(KEY), "a key is kept in clear");
});
test("a user's requests of the day end, and what reached no provider does not count", async () => {
  const key = users.add("Linus", { requests_per_day: 2 });
  behave = async () => { throw new ComputeError("provider_unavailable", "away", { task_id: null }); };
  for (let i = 0; i < 3; i++) assert.equal((await ask({}, { key })).status, 503);
  behave = async () => done;
  assert.deepEqual([(await ask({}, { key })).status, (await ask({}, { key })).status], [200, 200]);
  const third = await ask({}, { key });
  assert.deepEqual([third.status, third.json().error.code], [429, "quota_exceeded"]);
  assert.equal((await ask()).status, 200, "another user is not affected");
  users.remove("Linus");
});
test("one user cannot fill the queue", async () => {
  const key = users.add("Edsger", { max_waiting: 2 });
  const finish = [];
  behave = () => new Promise((r) => finish.push(() => r(done)));
  const first = [ask({}, { key }), ask({}, { key })];
  while ((await request("/v1/mbongo/status", { key })).json().waiting < 2);
  const third = await ask({}, { key });
  assert.deepEqual([third.status, third.json().error.code], [429, "busy"]);
  const other = ask();
  for (let i = 0; i < 3; i++) { while (!finish[i]) await new Promise((r) => setTimeout(r, 5)); finish[i](); }
  assert.deepEqual((await Promise.all([...first, other])).map((r) => r.status), [200, 200, 200]);
  users.remove("Edsger");
});
test("evidence goes to the verification with its user, and needs a key and a bounded JSON body", async () => {
  const verify = (body, options = {}) => request("/v1/mbongo/verify", { method: "POST", body, ...options });
  assert.deepEqual((await verify({ input: "ab".repeat(40_000) })).json().user, "Ada");
  assert.equal((await verify({}, { key: null })).status, 401);
  assert.equal((await verify("x".repeat(140_000))).status, 413);
  assert.equal((await verify({}, { headers: { "content-type": "text/plain" } })).status, 400);
  assert.equal((await request("/v1/mbongo/verify")).status, 405);
});
test("a user sees and uses only the providers they were given", async () => {
  const key = users.add("Alan", { providers: ["Another"] });
  assert.deepEqual((await request("/v1/mbongo/status", { key })).json().providers, []);
  assert.equal((await ask({ provider: "One" }, { key })).status, 404);
  assert.equal((await ask({}, { key })).status, 503);
  assert.equal(calls.length, 0);
  users.remove("Alan");
});
