// node --test docs/integration/experimental/openai-chat/    No model: a stand-in server answers.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { canonical } from "./canonical.mjs";

const SHA = "ab".repeat(32);
const dir = mkdtempSync(path.join(os.tmpdir(), "runner-"));
let server, url, reply, seen;

before(async () => {
  server = http.createServer(async (req, res) => {
    const chunks = [];
    for await (const c of req) chunks.push(c);
    res.setHeader("content-type", "application/json");
    if (req.url === "/v1/models") return res.end(JSON.stringify({ data: [{ id: "m" }] }));
    seen = JSON.parse(Buffer.concat(chunks).toString("utf8"));
    res.end(JSON.stringify({ choices: [reply] }));
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  url = `http://127.0.0.1:${server.address().port}`;
});
after(() => { server.close(); rmSync(dir, { recursive: true }); });

function run({ params = {}, address = url, sha = SHA, input = { messages: [{ role: "user", content: "hi" }] } } = {}) {
  const job = { limits: { max_wall_ms: 5000 }, params: { max_tokens: 9, model: "m", model_sha256: SHA, seed: 1, temperature_milli: 0, top_p_milli: 1000, ...params } };
  writeFileSync(path.join(dir, "job.json"), canonical(job));
  seen = undefined;
  return new Promise((resolve) => {
    const child = spawn(process.execPath, [fileURLToPath(new URL("runner.mjs", import.meta.url)), address, sha], { env: { MBONGO_JOB_DIR: dir, SystemRoot: process.env.SystemRoot ?? "" } });
    let out = "", err = "";
    child.stdout.on("data", (d) => (out += d));
    child.stderr.on("data", (d) => (err += d));
    child.on("close", (code) => resolve({ code, out, err: err.trim() }));
    const body = Buffer.from(canonical(input));
    child.stdin.on("error", () => {});
    child.stdin.end(Buffer.concat([Buffer.from(`mbongo-runner:v1 ${"0".repeat(64)} ${body.length}\n`), body]));
  });
}
const text = (content, finish_reason = "stop") => ({ finish_reason, index: 0, message: { role: "assistant", content } });
const framed = (body) => `mbongo-runner:v1 ok ${Buffer.byteLength(body)}\n${body}`;
const refused = (result, reason) => assert.deepEqual(result, { code: 1, out: "", err: reason });

test("a chat answer keeps the OpenAI shape, in canonical JSON", async () => {
  reply = text('é "x"\nend');
  const body = '{"choices":[{"finish_reason":"stop","index":0,"message":{"content":"é \\"x\\"\\u000aend","role":"assistant"}}]}';
  assert.deepEqual(await run(), { code: 0, out: framed(body), err: "" });
  assert.equal(seen.response_format, undefined);
});
test("a structured answer is the document, with its schema sent to the server", async () => {
  reply = text('{"b": 2, "a": ["x"]}');
  assert.deepEqual(await run({ params: { response_schema: '{"type":"object"}' } }), { code: 0, out: framed('{"a":["x"],"b":2}'), err: "" });
  assert.deepEqual(seen.response_format.json_schema.schema, { type: "object" });
});
test("a truncated document is refused", async () => {
  reply = text('{"a":1}', "length");
  refused(await run({ params: { response_schema: "{}" } }), "the document is incomplete");
});
test("a document outside canonical JSON is refused", async () => {
  reply = text('{"a":1.5}');
  refused(await run({ params: { response_schema: "{}" } }), "canonical JSON cannot hold this number");
});
test("another model file is refused before any request", async () => {
  refused(await run({ sha: "cd".repeat(32) }), "the job asks for another model file");
  assert.equal(seen, undefined);
});
test("a model the server does not list is refused", async () => {
  refused(await run({ params: { model: "other" } }), "the server does not list this model");
  assert.equal(seen, undefined);
});
test("a server outside this machine is refused", async () => {
  for (const address of ["http://192.0.2.1:80", "http://localhost.example:80", "https://127.0.0.1:1"]) {
    refused(await run({ address }), "the server must be on loopback");
  }
});
