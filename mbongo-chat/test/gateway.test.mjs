// The HTTP side, with a stand-in for Mbongo Compute.
import assert from "node:assert/strict";
import http from "node:http";
import { after, before, beforeEach, test } from "node:test";
import { ComputeError } from "../compute.mjs";
import { createGateway } from "../gateway.mjs";

const KEY = "test-key";
const model = { id: "m", name: "M", sha256: "ab".repeat(32) };
const done = { content: "hello", finishReason: "stop", usage: { prompt_tokens: 2, completion_tokens: 1 }, mbongo: { status: "verified", task_id: "0x01" } };
let gateway, port, calls, behave;

before(async () => {
  const compute = {
    available: async () => ({ node: true, provider: false, height: 7 }),
    infer: (request, onStatus) => { calls.push(request); return behave(request, onStatus); },
  };
  // The port is part of the check on Host, so it is chosen first.
  port = await new Promise((r) => { const s = http.createServer().listen(0, "127.0.0.1", () => { const p = s.address().port; s.close(() => r(p)); }); });
  gateway = createGateway({ compute, model, apiKey: KEY, port });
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
test("models and status", async () => {
  const [m] = (await request("/v1/models")).json().data;
  assert.equal(m.id, "m");
  assert.match(m.mbongo.identity, /not verified/);
  assert.deepEqual((await request("/v1/mbongo/status")).json(), { node: true, provider: false, height: 7, queue: 0, queue_limit: 4 });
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
    assert.deepEqual(r.json().mbongo, { status: "not_verified", task_id: "0x02" });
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
  while ((await request("/v1/mbongo/status")).json().queue < 4);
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
  const queue = async (n) => { while ((await request("/v1/mbongo/status")).json().queue !== n); };
  const first = leave();
  await queue(1);
  const second = leave();
  await queue(2);
  second.destroy();
  await queue(1);
  first.destroy();
  await new Promise((r) => setTimeout(r, 50));
  assert.equal((await request("/v1/mbongo/status")).json().queue, 1, "the running task keeps its place");
  finish();
  await queue(0);
  assert.equal(calls.length, 1);
});
