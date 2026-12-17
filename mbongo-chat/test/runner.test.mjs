// The runner, alone, against a stand-in model server.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { conforming } from "./schema.mjs";
import { canonical } from "../canonical.mjs";
import { chatInput, chatJob } from "../job.mjs";
import { LIKELIEST, PROBABILITIES, probabilityDigest } from "../probabilities.mjs";
import { ENVIRONMENT } from "../setup.mjs";

const MODEL = { id: "m", sha256: "ab".repeat(32) };
const dir = mkdtempSync(path.join(os.tmpdir(), "runner-"));
writeFileSync(path.join(dir, "key"), "server-key\n");
let server, url, reply, seen, owner, loading = 0;

before(async () => {
  server = http.createServer(async (req, res) => {
    const chunks = [];
    for await (const c of req) chunks.push(c);
    res.setHeader("content-type", "application/json");
    if (loading-- > 0) return res.writeHead(503).end('{"error":"loading"}');
    if (req.url === "/v1/models") return res.end(JSON.stringify({ data: [{ id: "m", owned_by: owner }] }));
    if (req.headers.authorization !== "Bearer server-key") return res.writeHead(401).end("{}");
    seen = JSON.parse(Buffer.concat(chunks).toString("utf8"));
    res.end(JSON.stringify(reply));
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  url = `http://127.0.0.1:${server.address().port}`;
});
after(() => { server.close(); rmSync(dir, { recursive: true }); });

function run({ asked = MODEL, address = url, sha = MODEL.sha256, keyFile = path.join(dir, "key"), responseSchema, inherited, environment = null, served, edit = (job) => job } = {}) {
  writeFileSync(path.join(dir, "job.json"), edit(chatJob(asked, { maxTokens: 9, seed: 1, temperatureMilli: 700, topPMilli: 800, responseSchema }, environment)));
  if (served) writeFileSync(path.join(dir, "environment.json"), JSON.stringify(served, null, 2));
  seen = undefined;
  const args = [fileURLToPath(new URL("../runner.mjs", import.meta.url)), address, sha, ...(keyFile ? [keyFile] : []), ...(served ? ["--environment", path.join(dir, "environment.json")] : [])];
  return new Promise((resolve) => {
    const child = spawn(process.execPath, args, {
      env: { MBONGO_JOB_DIR: dir, SystemRoot: process.env.SystemRoot ?? "", ...(inherited && { MBONGO_MODEL_FD: "3" }) },
      stdio: ["pipe", "pipe", "pipe", ...(inherited ? [inherited] : [])],
    });
    const out = [];
    let err = "";
    child.stdout.on("data", (d) => out.push(d));
    child.stderr.on("data", (d) => (err += d));
    child.on("close", (code) => resolve({ code, out: Buffer.concat(out).toString("utf8"), err: err.trim() }));
    const body = Buffer.from(chatInput([{ role: "user", content: "hi" }], "5a17"));
    child.stdin.on("error", () => {});
    child.stdin.end(Buffer.concat([Buffer.from(`mbongo-runner:v1 ${"0".repeat(64)} ${body.length}\n`), body]));
  });
}
/** The tokens of an answer, as an engine returns them. */
const tokens = (text, logprob = -0.25) => [...text].map((c) => {
  const token = { bytes: [...Buffer.from(c)], logprob };
  return { ...token, top_logprobs: Array.from({ length: LIKELIEST }, (_, i) => ({ ...token, logprob: logprob - i })) };
});
const says = (text, logprob) => ({ choices: [{ finish_reason: "stop", message: { content: text }, logprobs: { content: tokens(text, logprob) } }] });
const refused = (result, reason) => assert.deepEqual(result, { code: 1, out: "", err: reason });

test("an answer comes back framed, in canonical JSON, with the salt", async () => {
  reply = { choices: [{ finish_reason: "stop", message: { content: 'é "x"\nend' } }], usage: { prompt_tokens: 3, completion_tokens: 4 } };
  const { code, out } = await run();
  assert.equal(code, 0);
  const [header, body] = [out.slice(0, out.indexOf("\n")), out.slice(out.indexOf("\n") + 1)];
  assert.equal(header, `mbongo-runner:v1 ok ${Buffer.byteLength(body)}`);
  const answer = JSON.parse(body);
  assert.equal(canonical(answer), body);
  assert.equal(answer.choices[0].message.content, 'é "x"\nend');
  assert.equal(answer.salt, "5a17");
  assert.deepEqual(answer.usage, { completion_tokens: 4, prompt_tokens: 3 });
  assert.deepEqual([seen.temperature, seen.top_p, seen.max_tokens, seen.seed, seen.response_format], [0.7, 0.8, 9, 1, undefined]);
});
test("in a pinned environment, every sampling setting is sent, and two runs give the same bytes", async () => {
  const pinned = { environment: ENVIRONMENT, served: ENVIRONMENT };
  reply = says("ok");
  const [one, two] = [await run(pinned), await run(pinned)];
  assert.equal(one.code, 0, one.err);
  assert.equal(one.out, two.out);
  assert.doesNotMatch(one.out, /inference_ms/);
  const { samplers, top_k, min_p, typical_p, repeat_penalty, repeat_last_n, presence_penalty, frequency_penalty, dry_multiplier, xtc_probability, mirostat } = seen;
  assert.deepEqual([samplers.length, top_k, min_p, typical_p, repeat_penalty, repeat_last_n, presence_penalty, frequency_penalty, dry_multiplier, xtc_probability, mirostat], [8, 40, 0.05, 1, 1, 64, 0, 0, 0, 0, 0]);
});
test("probabilities are asked for, and signed, only in an environment that declares them", async () => {
  const { probabilities, ...plain } = ENVIRONMENT;
  assert.equal(probabilities, PROBABILITIES);
  const claim = async (environment) => {
    const { code, out, err } = await run({ environment, served: environment });
    assert.equal(code, 0, err);
    return JSON.parse(out.slice(out.indexOf("\n") + 1)).probabilities;
  };
  reply = says("ok");
  const expected = { format: PROBABILITIES, sha256: probabilityDigest({ job: "0".repeat(64), input: Buffer.from(chatInput([{ role: "user", content: "hi" }], "5a17")), text: "ok", tokens: tokens("ok") }) };
  assert.deepEqual(await claim(ENVIRONMENT), expected);
  assert.deepEqual([seen.logprobs, seen.top_logprobs], [true, LIKELIEST]);
  // The same text, with numbers that differ in their last bit.
  reply = says("ok", -0.25 - 2 ** -54);
  const other = await claim(ENVIRONMENT);
  assert.equal(other.format, PROBABILITIES);
  assert.notEqual(other.sha256, expected.sha256);
  // An engine that promises nothing is asked for nothing, even if it gives some.
  assert.equal(await claim(plain), undefined);
  assert.deepEqual([seen.logprobs, seen.top_logprobs], [undefined, undefined]);
  // Without an environment, nothing changes.
  const { out } = await run();
  assert.doesNotMatch(out, /probabilities/);
  assert.equal(seen.logprobs, undefined);
  const v2 = { ...ENVIRONMENT, probabilities: "mbongo-token-probabilities:v2" };
  refused(await run({ environment: v2, served: v2 }), "the environment declares another format of probabilities");
  assert.equal(seen, undefined);
});
test("an engine that declares probabilities and gives none, or others than it should, gives no answer", async () => {
  const [good] = tokens("k");
  const pinned = { environment: ENVIRONMENT, served: ENVIRONMENT };
  for (const logprobs of [
    undefined, null, {}, { content: [] }, { content: [{ ...good, bytes: undefined }] }, { content: [{ ...good, bytes: [256] }] }, { content: [{ ...good, logprob: null }] },
    { content: [{ ...good, logprob: 0.1 }] }, { content: [{ ...good, logprob: "-1" }] }, { content: [{ ...good, top_logprobs: undefined }] }, { content: [{ ...good, top_logprobs: good.top_logprobs.slice(1) }] },
  ]) {
    reply = { choices: [{ finish_reason: "stop", message: { content: "k" }, logprobs }] };
    refused(await run(pinned), "the engine gave no usable probabilities");
  }
  reply = { choices: [{ finish_reason: "stop", message: { content: "k" }, logprobs: { content: [good] } }] };
  assert.equal((await run(pinned)).code, 0);
});
test("the digest of probabilities has the bytes of its vector, and covers the order, the input, the text and each number", () => {
  const vector = JSON.parse(readFileSync(new URL("../../test-vectors/job/token-probabilities-v1.json", import.meta.url), "utf8"));
  assert.equal(vector.format, PROBABILITIES);
  assert.equal(vector.cases.length, 2);
  for (const { sha256, ...c } of vector.cases) {
    const digest = (change) => { const all = structuredClone({ ...c, input: Buffer.from(c.input) }); change?.(all); return probabilityDigest({ ...all, input: Buffer.from(all.input) }); };
    assert.equal(digest(), sha256);
    const changes = [
      (a) => { a.job = "ab".repeat(32); }, (a) => { a.input = Buffer.from("other"); }, (a) => { a.text += "."; }, (a) => { a.tokens.pop(); }, (a) => { a.tokens[0].logprob -= 2 ** -40; },
      (a) => { a.tokens.at(-1).top_logprobs[4].logprob *= 2; }, (a) => { a.tokens[0].bytes.push(0); }, (a) => { a.tokens[0].top_logprobs.reverse(); }, (a) => { a.tokens.reverse(); },
    ];
    assert.equal(new Set([sha256, ...changes.map(digest)]).size, 10);
  }
});
test("another environment, or none on one side, is refused before any request", async () => {
  const other = { ...ENVIRONMENT, engine: { ...ENVIRONMENT.engine, instruction_profile: "engine-chosen" } };
  refused(await run({ environment: ENVIRONMENT, served: other }), "the job asks for another environment");
  refused(await run({ environment: ENVIRONMENT }), "the job and this runner do not agree on an environment");
  refused(await run({ served: ENVIRONMENT }), "the job and this runner do not agree on an environment");
  refused(await run({ environment: ENVIRONMENT, served: ENVIRONMENT, edit: (job) => job.replace('"mirostat":0,', "") }), "other sampling settings");
  assert.equal(seen, undefined);
});
test("in a pinned environment, a request gets what the environment says, and not what the server's name suggests", async () => {
  const responseSchema = '{"type":"object"}';
  const bare = { ...ENVIRONMENT, request: { with_schema: {} } };
  const other = { ...ENVIRONMENT, request: { with_schema: { some_engine_setting: "x" } } };
  const FIELDS = [
    "model", "messages", "temperature", "top_p", "seed", "max_tokens", "stream", "samplers", "top_k", "min_p", "typical_p", "repeat_penalty", "repeat_last_n",
    "presence_penalty", "frequency_penalty", "dry_multiplier", "xtc_probability", "mirostat", "logprobs", "top_logprobs",
  ];
  reply = says("{}");
  for (owner of ["llamacpp", "deepinfer", undefined]) {
    for (const [environment, added] of [[ENVIRONMENT, { reasoning_format: "none" }], [other, { some_engine_setting: "x" }], [bare, {}]]) {
      assert.equal((await run({ environment, served: environment, responseSchema })).code, 0);
      assert.deepEqual(Object.keys(seen).sort(), [...FIELDS, "response_format", ...Object.keys(added)].sort());
      for (const [name, value] of Object.entries(added)) assert.equal(seen[name], value);
      assert.equal((await run({ environment, served: environment })).code, 0);
      assert.deepEqual(Object.keys(seen).sort(), [...FIELDS].sort(), "without a schema, nothing is added");
    }
    refused(await run({ environment: bare, served: ENVIRONMENT, responseSchema }), "the job asks for another environment");
    assert.equal(seen, undefined);
  }
});
test("a schema reaches the server", async () => {
  await run({ responseSchema: '{"type":"object","additionalProperties":false}' });
  assert.deepEqual(seen.response_format.json_schema.schema, { type: "object", additionalProperties: false });
});
test("llama.cpp is told to leave no room for reasoning, with a schema only", async () => {
  // Told otherwise, llama.cpp b11669 can spend the whole answer on reasoning, and return an empty text.
  reply = { choices: [{ finish_reason: "stop", message: { content: "{}" } }] };
  const common = { model: "m", messages: [{ role: "user", content: "hi" }], temperature: 0.7, top_p: 0.8, seed: 1, max_tokens: 9, stream: false };
  const response_format = { type: "json_schema", json_schema: { name: "output", strict: true, schema: { type: "object" } } };
  const responseSchema = '{"type":"object"}';
  owner = "llamacpp";
  assert.equal((await run({ responseSchema })).code, 0);
  assert.deepEqual(seen, { ...common, response_format, reasoning_format: "none" });
  assert.equal((await run()).code, 0);
  assert.deepEqual(seen, common);
  // Any other engine, named or not, gets the common request: it may not know that field.
  for (owner of ["deepinfer", "vllm", "constructor", undefined]) {
    assert.equal((await run({ responseSchema })).code, 0);
    assert.deepEqual(seen, { ...common, response_format }, String(owner));
  }
});
test("what the acceptance takes for an answer of the right schema", () => {
  const schema = {
    type: "object", required: ["a", "b"], additionalProperties: false,
    properties: { a: { type: "integer" }, b: { type: "array", maxItems: 1, items: { type: "string", enum: ["x"] } } },
  };
  assert.deepEqual(conforming(schema, '{"a":1,"b":["x"]}'), { a: 1, b: ["x"] });
  for (const text of ["", "{", '```json\n{"a":1,"b":[]}\n```']) assert.throws(() => conforming(schema, text), /not JSON/, text);
  for (const text of ["[]", "null", '{"a":1}', '{"a":1.5,"b":[]}', '{"a":1,"b":["x","x"]}', '{"a":1,"b":["y"]}', '{"a":1,"b":[],"c":1}']) {
    assert.throws(() => conforming(schema, text), /not this schema/, text);
  }
  assert.throws(() => conforming({ type: "string", pattern: "x" }, '"x"'), /not checked here/);
});
test("another model file is refused before any request", async () => {
  refused(await run({ sha: "cd".repeat(32) }), "the job asks for another model file");
});
test("a model the server does not list is refused", async () => {
  refused(await run({ asked: { ...MODEL, id: "other" } }), "the server does not list this model");
});
test("a missing key and a malformed answer are failures", async () => {
  refused(await run({ keyFile: null }), "the server answered 401");
  reply = { choices: [] };
  refused(await run(), "the server returned no text");
});
test("a server outside this machine is refused", async () => {
  for (const address of ["http://192.0.2.1:80", "http://localhost.example:80", "https://127.0.0.1:1"]) {
    refused(await run({ address }), "the server must be on loopback");
  }
});
test("a server that is loading its model is waited for", async () => {
  reply = { choices: [{ finish_reason: "stop", message: { content: "ok" } }] };
  loading = 2;
  assert.equal((await run()).code, 0);
});
test("an inherited connection carries every request", { skip: process.platform === "win32" }, async () => {
  reply = { choices: [{ finish_reason: "stop", message: { content: "ok" } }] };
  let connections = 0;
  const count = () => { connections += 1; };
  server.on("connection", count);
  const socket = net.connect(server.address().port, "127.0.0.1");
  await new Promise((r) => socket.once("connect", r));
  loading = 1;
  const { code, out } = await run({ address: "inherited", inherited: socket });
  server.off("connection", count);
  socket.destroy();
  assert.equal(code, 0);
  assert.match(out, /"content":"ok"/);
  assert.equal(connections, 1);
});
test("without an inherited connection, nothing runs", async () => {
  refused(await run({ address: "inherited" }), "no connection was left open");
});
