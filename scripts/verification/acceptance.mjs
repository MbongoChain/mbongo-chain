// The gateway's side of acceptance.sh: V3 to V11 of docs/architecture/INDEPENDENT_VERIFICATION.md, with the real engine.
import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { closeSync, cpSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createCompute, environmentDigest, readEvidence, recompute } from "../../mbongo-chat/compute.mjs";
import { RUNNER_FILES, filesDigest, runnerDigest } from "../../mbongo-chat/environment.mjs";
import { createPool, registry } from "../../mbongo-chat/providers.mjs";
import { SAMPLING } from "../../mbongo-chat/job.mjs";
import { LIKELIEST } from "../../mbongo-chat/probabilities.mjs";
import { ENVIRONMENT, MODEL } from "../../mbongo-chat/setup.mjs";
import { conforming } from "../../mbongo-chat/test/schema.mjs";
import { createVerification } from "../../mbongo-chat/verification.mjs";
import { privateRequests } from "../private/acceptance.mjs";
import { NOWHERE, search } from "../provider/traces.mjs";

const [programs, work, engineDir, modelFile, executor, identity] = process.argv.slice(2);
const HONEST = Number(process.env.HONEST ?? 10);
const others = (process.env.OTHER_MODELS ?? "").split(" ").filter(Boolean);
const here = path.dirname(fileURLToPath(import.meta.url));
const at = (...names) => path.join(work, ...names);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const step = (text) => console.log(`\n== ${text}`);
const base = {
  rpc_url: "http://127.0.0.1:9944/rpc", rest_url: "http://127.0.0.1:8080", genesis: null, explorer_url: null, environment: ENVIRONMENT, model: MODEL,
  chain_id: "0x2fd700acc09b3d1752ca6fe21e7d6f4844917c5a9fcd41a34fe1d13d7deed1a4", client_key_file: at("client.key"),
  job_client: path.join(programs, "job_client"), verifier_client: path.join(programs, "mbongo_verifier"), timeout_secs: 240,
};
const V = { name: "Verifier", address: identity, url: "http://127.0.0.1:8780", client_key_file: at("client.key"), operator: null, automatic: true };
const systemctl = (...args) => execFileSync("systemctl", args, { encoding: "utf8" }).trim();
const until = async (what, ready, seconds = 180) => { for (let i = 0; i < seconds * 4; i++) { if (await ready().catch(() => false)) return; await sleep(250); } throw new Error(`${what} is not ready`); };

// ---- providers of this test, without isolation: the isolated one is real and honest
const children = new Set();
function start(name, command, args, env = process.env) {
  const log = openSync(at(`${name}.log`), "a");
  const child = spawn(command, args, { stdio: ["ignore", log, log], env });
  closeSync(log);
  children.add(child);
  return { stop: () => new Promise((r) => { child.on("close", r); child.kill(); children.delete(child); }) };
}
process.on("exit", () => { for (const c of children) c.kill(); });
let ports = 8900;
/** An engine, with the given kernels and model, that says it is the reference one. */
async function engine(name, model, kernels) {
  const dir = mkdtempSync(at("engine-"));
  cpSync(engineDir, dir, { recursive: true, verbatimSymlinks: true, filter: (f) => !/^libggml-cpu-/.test(path.basename(f)) || path.basename(f) === `libggml-cpu-${kernels}.so` });
  assert.equal(readdirSync(dir).filter((f) => f.startsWith("libggml-cpu-")).length, 1);
  const port = ports++;
  const process_ = start(name, path.join(dir, "llama-server"), ["--model", model, "--alias", MODEL.id, "--host", "127.0.0.1", "--port", String(port), ...ENVIRONMENT.arguments, "--threads", "4", "--threads-batch", "4", "--no-webui", "--offline"]);
  await until(name, async () => (await fetch(`http://127.0.0.1:${port}/health`)).ok);
  return { url: `http://127.0.0.1:${port}`, dir, stop: process_.stop };
}
const claims = at("claims.json");
const ours = path.join(here, "..", "..", "mbongo-chat");
const runnerFiles = (dir) => RUNNER_FILES.map((f) => path.join(dir, f));
async function provider(name, command, environment = ENVIRONMENT, runner = ours) {
  const dir = at(`provider-${name}`), port = ports++, privatePort = ports++;
  for (const d of ["state", "artifacts", "work", "lies"]) mkdirSync(path.join(dir, d), { recursive: true });
  const key = path.join(dir, "executor.key");
  for (const f of [key, path.join(dir, "state.key")]) writeFileSync(f, randomBytes(32).toString("hex"), { mode: 0o600 });
  writeFileSync(path.join(dir, "environment.json"), JSON.stringify(environment));
  const operator = (...args) => execFileSync(path.join(programs, "mvp_service"), ["--dev", ...args], { encoding: "utf8", env: { ...process.env, MBONGO_MVP_EXECUTOR_KEY_FILE: key } });
  operator("fund-executor", "--funder-key-file", base.client_key_file);
  const address = operator("executor-address").trim();
  const accept = (...accounts) => writeFileSync(path.join(dir, "consumers.json"), JSON.stringify({ consumers: ["0xe734ea6c2b6257de72355e472aa05a4c487e6b463c029ed306df2f01b5636b58", ...accounts].map((account, i) => ({ name: `acceptance ${i}`, account })) }));
  accept();
  writeFileSync(path.join(dir, "provider.json"), JSON.stringify({
    bind: `127.0.0.1:${port}`, private_bind: `127.0.0.1:${privatePort}`, rpc_url: base.rpc_url, rest_url: base.rest_url, executor_key_file: key, state_dir: path.join(dir, "state"),
    state_key_file: path.join(dir, "state.key"), artifact_dir: path.join(dir, "artifacts"), work_dir: path.join(dir, "work"), isolation: { mode: "none" },
    consumers_file: path.join(dir, "consumers.json"), claims_files: existsSync(claims) ? [claims] : [],
    runtimes: [{
      family: "openai-chat-completions", revision: "replayable-1", accelerator_class: "cpu", binary_sha256: null,
      command: [process.execPath, ...command(path.join(dir, "lies"), path.join(dir, "environment.json"))],
      environment_file: path.join(dir, "environment.json"), runner_files: runnerFiles(runner), models: [{ id: MODEL.id, sha256: MODEL.sha256 }],
    }],
  }));
  const service = start(name, path.join(programs, "provider_service"), ["--config", path.join(dir, "provider.json"), "--dev"]);
  const compute = createCompute({ ...base, environment, executor: address, provider_url: `http://127.0.0.1:${port}` });
  await until(name, async () => (await compute.declaration([MODEL]))?.eligible);
  return { name, compute, address, accept, private_url: `http://127.0.0.1:${privatePort}`, url: `http://127.0.0.1:${port}`, lies: path.join(dir, "lies"), stop: service.stop };
}
const honestRunner = path.join(ours, "runner.mjs");
const liar = (how, url) => (lies, env) => [path.join(here, "dishonest-runner.mjs"), how, lies, url, MODEL.sha256, "--environment", env];

const QUESTIONS = [
  "What is the capital of Canada? One word.", "Explain in two sentences what a receipt is.", "Write three sentences about the sea.", "Name five uses for a paper clip.",
  "Explain how a rainbow forms, in about sixty words.", "Invent a riddle and its answer.", "Écris trois phrases sur le fleuve Congo.", "Describe a market in the morning, in four sentences.",
  "Give me a name for a bakery, a slogan, and why.", "Write a haiku about rain, then explain it.", "Compare a bicycle and a train in three sentences.", "What should I check before a long walk? Four points.",
  "Tell a very short story about a lighthouse keeper.", "Explain what a block chain is to a child.", "Why is the sky dark at night? Three sentences.", "Write a polite note to a noisy neighbour.",
  "List four colours and an object for each.", "How is bread made? Five short steps.", "Describe an old library in three sentences.", "What makes a good question? Three sentences.",
];
const ask = (i, maxTokens = 70) => ({ messages: [{ role: "user", content: QUESTIONS[i % QUESTIONS.length] }], maxTokens, temperatureMilli: i % 2 ? 700 : 0, topPMilli: i % 2 ? 800 : 1000, seed: 1000 + i });
const verify = (evidence, verifier = V) => recompute(base, verifier, readEvidence(evidence));
const tally = (list) => Object.fromEntries([...new Set(list)].sort().map((x) => [x, list.filter((y) => y === x).length]));

const good = createCompute({ ...base, executor, provider_url: "http://127.0.0.1:8760" });
const results = {};

step(`V3, V10: ${HONEST} answers of an honest, isolated provider, computed again by the verifier`);
const times = { answer: [], verification: [], execution: [] };
const honest = [];
for (let i = 0; i < HONEST; i++) {
  const r = await good.infer(ask(i));
  assert.ok(r.mbongo.replay, "the answer cannot be computed again");
  assert.equal(r.mbongo.inference_ms, null, "a time is signed as part of the answer");
  const started = performance.now();
  const v = await verify(r.mbongo.replay);
  times.answer.push(r.mbongo.duration_ms);
  times.verification.push(Math.round(performance.now() - started));
  times.execution.push(v.report.execution_ms);
  honest.push({ ...r, v });
  if (v.outcome !== "REPRODUCED") console.log(`  ${i}: ${v.outcome} ${v.reasons}`);
}
results.honest = tally(honest.map((h) => h.v.outcome));
console.log(results.honest, "example:", JSON.stringify(honest[0].content), honest[0].v.report);
assert.deepEqual(results.honest, { REPRODUCED: HONEST });
assert.ok(honest.every((h) => h.v.report.technical_level === "T2" && h.v.report.semantics.original_execution === "NOT_ESTABLISHED"));
for (const [name, all] of Object.entries(times)) { all.sort((a, b) => a - b); console.log(`  ${name}: median ${all[all.length >> 1]} ms, most ${all.at(-1)} ms`); }

step("answers with a schema: JSON that conforms to it, computed again by the verifier");
const object = (properties) => ({ type: "object", properties, required: Object.keys(properties), additionalProperties: false });
const structured = [
  ["Give me a fictional city with its population.", object({ city: { type: "string" }, population: { type: "integer" } })],
  ["Name three primary colours.", object({ colours: { type: "array", items: { type: "string" }, minItems: 3, maxItems: 3 } })],
].flatMap(([content, schema]) => [0, 900].map((temperatureMilli) => ({
  schema, request: { messages: [{ role: "user", content }], maxTokens: 80, temperatureMilli, topPMilli: 800, seed: 7, responseSchema: JSON.stringify(schema) },
})));
assert.equal(structured.length, 4);
for (const { schema, request } of structured) {
  const r = await good.infer(request);
  assert.equal(r.finishReason, "stop");
  conforming(schema, r.content);
  const v = await verify(r.mbongo.replay);
  assert.deepEqual([v.outcome, v.report.executions, v.report.environment], ["REPRODUCED", 1, environmentDigest(ENVIRONMENT)]);
  console.log(`  ${v.outcome}: ${JSON.stringify(r.content)}`);
}

step("V4: providers that lie about their answers, and sign them");
const reference = await engine("engine-reference", modelFile, "haswell");
async function lies(name, command, questions, expected, each = () => {}, maxTokens = undefined) {
  const p = await provider(name, command);
  const outcomes = [], reasons = [];
  for (const i of questions) {
    const r = await p.compute.infer(ask(i, maxTokens));
    const v = await verify(r.mbongo.replay);
    assert.equal(r.mbongo.status, "verified", "the receipt of a lie is genuine: only computing again shows it");
    outcomes.push(v.outcome);
    reasons.push(...v.reasons);
    each(v);
    if (v.outcome === "MISMATCH") assert.deepEqual([v.report.executions, v.report.technical_level], [2, "T1"]);
  }
  await p.stop();
  results[name] = tally(outcomes);
  console.log(`  ${name}:`, results[name], tally(reasons));
  expected(results[name], questions.length);
}
const all = (found, n) => assert.deepEqual(found, { MISMATCH: n });
await lies("invented", liar("invented", reference.url), [0, 1, 2], all);
await lies("other-settings", liar("other-settings", reference.url), [1, 3, 5], all);
await lies("stale", (dir, env) => liar("stale", reference.url)(dir, env), [1, 2, 4].map((i) => i + 1), (found) => assert.deepEqual(found, { MISMATCH: 2, REPRODUCED: 1 }, "the first answer was really computed, and the next two repeat it"));
await lies("false-tokens", liar("false-tokens", reference.url), [0], all);
step("V6: the right text with probabilities that are changed, missing, or made up");
for (const [how, reason] of [["tampered", "PROBABILITIES_DIFFER"], ["missing", "PROBABILITIES_MISSING"], ["fabricated", "PROBABILITIES_DIFFER"]]) {
  await lies(`probabilities-${how}`, liar(`probabilities-${how}`, reference.url), [0, 1, 2], all, (v) => assert.deepEqual(v.reasons, [reason]));
}
step("the same bytes without computing: reproduced, and never called an original execution");
{
  const before = honest[0];
  // Copied from another answer to the same question: the digest belongs to that one, and shows.
  const thief = await provider("copied", liar("copied", "http://127.0.0.1:1"));
  writeFileSync(path.join(thief.lies, "copied.json"), Buffer.from(before.mbongo.replay.output, "hex"));
  const stolen = await verify((await thief.compute.infer(ask(0))).mbongo.replay);
  assert.deepEqual([stolen.outcome, stolen.reasons], ["MISMATCH", ["PROBABILITIES_DIFFER"]]);
  await thief.stop();
  // Copied with the numbers, which any run of the same request gives: nothing shows, and nothing can.
  const p = await provider("copied-with-numbers", liar("copied-with-numbers", "http://127.0.0.1:1"));
  writeFileSync(path.join(p.lies, "copied.json"), Buffer.from(before.mbongo.replay.output, "hex"));
  const q = ask(0), sampling = Object.fromEntries(Object.entries(SAMPLING).map(([k, v]) => (k.endsWith("_milli") ? [k.slice(0, -6), v / 1000] : [k, v])));
  const elsewhere = await (await fetch(`${reference.url}/v1/chat/completions`, { method: "POST", body: JSON.stringify({
    model: MODEL.id, messages: q.messages, temperature: q.temperatureMilli / 1000, top_p: q.topPMilli / 1000, seed: q.seed, max_tokens: q.maxTokens, ...sampling, logprobs: true, top_logprobs: LIKELIEST,
  }) })).json();
  writeFileSync(path.join(p.lies, "numbers.json"), JSON.stringify(elsewhere.choices[0].logprobs.content));
  const r = await p.compute.infer(q);
  const v = await verify(r.mbongo.replay);
  assert.equal(v.outcome, "REPRODUCED", v.reasons.join());
  assert.deepEqual(v.report.semantics, before.v.report.semantics, "the report must not tell a copy from a computation");
  assert.equal(v.report.semantics.original_execution, "NOT_ESTABLISHED");
  assert.equal(v.report.semantics.hardware_attestation, "NOT_ASSESSED");
  console.log("  copied:", v.outcome, v.report.semantics);
  await p.stop();
}

step("V9: a lie about time or hardware alone is not seen, and is not shown as verified");
{
  writeFileSync(claims, JSON.stringify({ claims: { "x.mbongo.cpu": "AMD EPYC 9965, 384 cores", "x.mbongo.gpu": "NVIDIA H200 x8", "x.mbongo.gpu_memory_bytes": 2 ** 40, "x.mbongo.writing_millitokens_per_second": 900_000 } }));
  const p = await provider("false-hardware", (_, env) => [honestRunner, reference.url, MODEL.sha256, "--environment", env]);
  const told = await p.compute.declaration([MODEL]);
  assert.equal(told.declaration.evidence, "CLAIM");
  assert.match(told.declaration.claims["x.mbongo.gpu"], /H200/);
  const r = await p.compute.infer(ask(0));
  const v = await verify(r.mbongo.replay);
  assert.equal(v.outcome, "REPRODUCED");
  assert.ok(!JSON.stringify(v.report).includes("H200"), "the report repeats a claim about hardware");
  console.log("  declared", told.declaration.claims["x.mbongo.gpu"], "as", told.declaration.evidence, "→", v.outcome, "hardware", v.report.semantics.hardware_attestation);
  await p.stop();
  rmSync(claims);
}

await reference.stop(); // at most three engines at once: the memory of a small machine

step("V5, V6: another instruction set, precision or model behind an honest face");
const many = Array.from({ length: others.length ? 20 : 5 }, (_, i) => i + 1);
const hidden = await engine("engine-hidden", modelFile, "ivybridge");
// Another engine often gives the same text. Its probabilities are others, so every answer must show. Short ones too: a word.
await lies("hidden-instructions", liar("engine", hidden.url), many, all);
const words = { "hidden-instructions, one token": 1, "hidden-instructions, four tokens": 4 };
for (const [name, maxTokens] of Object.entries(words)) await lies(name, liar("engine", hidden.url), [0, 1, 2, 3, 4], all, undefined, maxTokens);

step("V6, V8: another environment is named, and accuses nobody");
{
  const edit = (change) => { const e = structuredClone(ENVIRONMENT); change(e); return e; };
  const cases = [
    ["engine chose its instructions", edit((e) => { e.engine.instruction_profile = "engine-chosen"; }), hidden.url, "ENGINE_CHOSE_ITS_INSTRUCTIONS"],
    ["another instruction set, said", edit((e) => { e.engine.instruction_profile = "x86-64-avx"; e.engine.files_sha256 = filesDigest(hidden.dir); }), hidden.url, "INSTRUCTION_PROFILE_NOT_DEMONSTRATED"],
    ["probabilities not declared", edit((e) => { delete e.probabilities; }), hidden.url, "DIFFERENT:probabilities"],
    ["another engine build", edit((e) => { e.engine.revision = "b11670"; e.engine.files_sha256 = "00".repeat(32); }), hidden.url, "DIFFERENT:engine.revision,DIFFERENT:engine.files_sha256"],
  ];
  for (const [name, environment, url, reason] of cases) {
    const p = await provider(name.replace(/\W+/g, "-"), (_, env) => [honestRunner, url, MODEL.sha256, "--environment", env], environment);
    const r = await p.compute.infer(ask(1));
    const v = await verify(r.mbongo.replay);
    assert.deepEqual([v.outcome, v.reasons.join(), v.report.executions, v.report.technical_level], ["INCOMPATIBLE_ENVIRONMENT", reason, 0, "T1"]);
    console.log(`  ${name}: ${v.outcome} ${v.reasons}`);
    await p.stop();
  }
}

await hidden.stop();

step("another runner, or another request to the same engine: named, and an honest provider keeps its place");
{
  const served = await engine("engine-other-runner", modelFile, "haswell");
  const older = at("older-runner"); // the same program but for a comment, as an earlier version could be
  mkdirSync(older);
  for (const f of RUNNER_FILES) writeFileSync(path.join(older, f), readFileSync(path.join(ours, f), "utf8") + (f === "runner.mjs" ? "// older\n" : ""));
  const cases = [
    ["older-runner", { ...ENVIRONMENT, runner: { ...ENVIRONMENT.runner, files_sha256: runnerDigest(older) } }, older, "DIFFERENT:runner.files_sha256"],
    ["other-request", { ...ENVIRONMENT, request: { with_schema: {} } }, ours, "DIFFERENT:request"],
  ];
  const { request, schema } = structured[0];
  for (const [name, environment, runner, reason] of cases) {
    const p = await provider(name, (_, env) => [path.join(runner, "runner.mjs"), served.url, MODEL.sha256, "--environment", env], environment, runner);
    const r = await p.compute.infer(request);
    // Here the bytes do differ: computed again without looking at the environment, this honest answer would be a MISMATCH.
    if (name === "other-request") assert.throws(() => conforming(schema, r.content), /not JSON/);
    const dir = at(`gateway-${name}`);
    mkdirSync(dir);
    const providers = registry(dir);
    providers.save([{ name, executor: p.address, url: p.url, client_key_file: base.client_key_file }]);
    const verification = createVerification({ dir, providers, verifier: () => V, recompute: (v, e) => recompute(base, v, e) });
    const v = await verification.verify({ name: "Ada" }, r.mbongo.replay);
    assert.deepEqual([v.outcome, v.reasons.join(), v.report.executions, v.report.technical_level], ["INCOMPATIBLE_ENVIRONMENT", reason, 0, "T1"]);
    assert.equal(providers.list()[0].suspended, undefined, "an honest provider was suspended");
    console.log(`  ${name}: ${v.outcome} ${v.reasons}, not suspended`);
    await p.stop();
  }
  await served.stop();
  // A provider whose runner is not the one that its environment names does not start.
  const file = at("provider-older-runner", "provider.json");
  const config = JSON.parse(readFileSync(file, "utf8"));
  config.runtimes[0].runner_files = runnerFiles(ours);
  writeFileSync(file, JSON.stringify(config));
  const refused = spawnSync(path.join(programs, "provider_service"), ["--config", file, "--dev"], { encoding: "utf8", timeout: 30_000 });
  assert.equal(refused.error, undefined, "it started");
  assert.notEqual(refused.status, 0);
  assert.match(refused.stderr, /ENVIRONMENT_DIFFERS: runner\.files_sha256/);
  console.log("  a provider with a runner that it does not declare: does not start");
}
for (const file of others) {
  const served = await engine(`engine-${path.basename(file)}`, file, "haswell");
  await lies(`model ${path.basename(file)}`, liar("engine", served.url), many, all);
  await served.stop();
}

step("V7: changed evidence is refused, with the name of the check");
{
  const e = honest[1].mbongo.replay;
  const flip = (hex, n) => hex.slice(0, n) + (hex[n] === "0" ? "1" : "0") + hex.slice(n + 1);
  const cases = { OUTPUT_COMMITMENT: { output: flip(e.output, 61) }, INPUT_COMMITMENT: { input: flip(e.input, 61) }, JOB_SPEC_COMMITMENT: { job_spec: honest[0].mbongo.replay.job_spec }, RECEIPT_NOT_ON_CHAIN: { receipt_height: honest[0].mbongo.replay.receipt_height } };
  for (const [check, change] of Object.entries(cases)) {
    await assert.rejects(verify({ ...e, ...change }), (error) => error.code === "evidence_refused" && error.message.includes(check), check);
    console.log(`  ${check}: refused`);
  }
}

step("accounts and identities that were not accepted");
{
  const e = honest[0].mbongo.replay;
  const stranger = await verify(e, { ...V, client_key_file: at("stranger.key") });
  assert.deepEqual([stranger.outcome, stranger.report], ["UNAVAILABLE", null]);
  assert.match(stranger.reasons[0], /CALLER_NOT_AUTHORIZED/);
  const impostor = await verify(e, { ...V, address: executor });
  assert.deepEqual([impostor.outcome, impostor.report], ["UNAVAILABLE", null]);
  // One that signs for itself, in place of the verifier.
  const fake = http.createServer((_, res) => res.setHeader("content-type", "application/json").end(JSON.stringify(honest[0].v.signed).replace("REPRODUCED", "REPRODUCED "))).listen(8899, "127.0.0.1");
  await new Promise((r) => fake.once("listening", r));
  const forged = await verify(e, { ...V, url: "http://127.0.0.1:8899" });
  fake.close();
  assert.deepEqual([forged.outcome, forged.reasons, forged.report], ["UNAVAILABLE", ["REPORT_BAD_SIGNATURE"], null]);
  console.log("  unknown caller:", stranger.reasons, " wrong verifier:", impostor.reasons, " forged report:", forged.reasons);
}

step("a verification that is interrupted is never a verification");
{
  const long = (await good.infer({ ...ask(4), messages: [{ role: "user", content: "Count from one to forty in words." }], maxTokens: 200 })).mbongo.replay;
  const main = () => systemctl("show", "-p", "MainPID", "--value", "mbongo-verifier");
  const running = verify(long);
  await sleep(4000);
  execFileSync("pkill", ["-KILL", "-u", "mbongo-verifier", "llama-server"]);
  const broken = await running;
  assert.deepEqual([broken.outcome, broken.reasons, broken.report.technical_level, broken.report.reproduced_output_commitment], ["UNAVAILABLE", ["ENGINE_FAILED"], "T1", null]);
  assert.equal((await verify(long)).outcome, "REPRODUCED", "the verifier did not start its engine again");
  const stopped = verify(long);
  await sleep(3000);
  const before = main();
  execFileSync("systemctl", ["kill", "--kill-whom=all", "-s", "KILL", "mbongo-verifier"]);
  const gone = await stopped;
  assert.deepEqual([gone.outcome, gone.reasons, gone.report], ["UNAVAILABLE", ["VERIFIER_UNREACHABLE"], null]);
  await until("the verifier", async () => main() !== before && Boolean(await fetch("http://127.0.0.1:8780/")));
  assert.equal((await verify(long)).outcome, "REPRODUCED");
  console.log("  engine killed:", broken.reasons, " verifier killed:", gone.reasons, " both came back");
}

step("V11: a mismatch, as the gateway handles it");
{
  const p = await provider("suspended", liar("invented", "http://127.0.0.1:1"));
  const dir = at("gateway");
  mkdirSync(dir);
  const providers = registry(dir);
  providers.save([{ name: "Liar", executor: p.address, url: p.url, client_key_file: base.client_key_file, measured: { "commercial.latency_ms": 1, expires_at: 2 ** 40 } }, { name: "Honest", executor, url: "http://127.0.0.1:8760", client_key_file: base.client_key_file }]);
  const pool = createPool({ entries: () => providers.list(), compute: (e) => createCompute({ ...base, executor: e.executor, provider_url: e.url }), models: [MODEL] });
  const verification = createVerification({ dir, providers, verifier: () => V, recompute: (v, e) => recompute(base, v, e) });
  const user = { name: "Ada", operator: true }, never = new AbortController().signal;
  const request = { ...ask(0), model: MODEL, provider: null };
  const first = await pool.infer(user, request, never, () => {});
  assert.equal(first.mbongo.provider, "Liar");
  const { outcome, signed } = await verification.verify(user, first.mbongo.replay);
  assert.equal(outcome, "MISMATCH");
  assert.equal(providers.list()[0].suspended.reason, "VERIFICATION_MISMATCH");
  assert.equal((await pool.infer(user, request, never, () => {})).mbongo.provider, "Honest");
  await assert.rejects(pool.infer(user, { ...request, provider: "Liar" }, never, () => {}), { code: "provider_unavailable" });
  // A third person has the file that the page gives, a node, and an engine of their own: nothing of the gateway.
  const file = at("evidence.json");
  writeFileSync(file, JSON.stringify({ evidence: first.mbongo.replay, report: signed }));
  const again = await verify(JSON.parse(readFileSync(file, "utf8")).evidence);
  assert.equal(again.outcome, "MISMATCH");
  assert.equal(again.report.reproduced_output_commitment, JSON.parse(signed.report).reproduced_output_commitment);
  const kept = readdirSync(path.join(dir, "reports")).map((f) => readFileSync(path.join(dir, "reports", f), "utf8")).join();
  assert.ok(!/Toronto|Canada/.test(kept) && !kept.includes(first.mbongo.replay.input.slice(0, 40)), "a kept report holds content");
  console.log("  the liar is suspended, the other provider answers, and the evidence repeats the verdict");
  await p.stop();
}

step("no plaintext is left by a verification");
{
  const canary = `canary-${randomBytes(12).toString("hex")}`;
  const traces = search(canary, ["/run/mbongo-model", ...["bin", "host", "keys", "state", "status", "work", "artifacts"].map((d) => `/srv/mbongo/${d}`), ...["bin", "keys", "work", "consumers.json"].map((d) => `/srv/mbongo-verifier/${d}`)]);
  const planted = "/srv/mbongo-verifier/work/planted";
  writeFileSync(planted, canary);
  assert.deepEqual(traces().files, [planted]);
  rmSync(planted);
  const r = await good.infer({ ...ask(0), messages: [{ role: "user", content: `Repeat this, then count from one to twenty in words: ${canary}` }], maxTokens: 120 });
  assert.ok(r.content.includes(canary));
  let ended = false, searches = 0;
  const running = verify(r.mbongo.replay).finally(() => { ended = true; });
  while (!ended) { assert.deepEqual(traces(), NOWHERE); searches += 1; await sleep(200); }
  assert.equal((await running).outcome, "REPRODUCED");
  assert.deepEqual(traces(), NOWHERE);
  assert.ok(searches >= 5, `only ${searches} searches`);
  console.log(`  searched ${searches} times during a verification and once after: in no file, argument, environment or log`);
}
{
  const p = await provider("private-liar", liar("invented", "http://127.0.0.1:1"));
  await privateRequests({ programs, work, executor, identity, liar: p, step, until });
  await p.stop();
}
console.log("\nresults", JSON.stringify(results));
