// V6: what the probabilities of an answer show, and what they cost. The same 40 requests, through the runner, with
// 1. the reference kernels, with and without probabilities: time, processor, memory, and whether two starts give the same bytes;
// 2. every other set of kernels of the official archive that this processor can run: is the text the same, and are the numbers?
// usage: node probabilities.mjs <engine dir with every set of kernels> <model file> <threads> <other threads> <result file>
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { filesDigest } from "../../mbongo-chat/environment.mjs";
import { chatInput, chatJob } from "../../mbongo-chat/job.mjs";
import { ENVIRONMENT, MODEL } from "../../mbongo-chat/setup.mjs";

const [engine, model, threads, otherThreads, file] = process.argv.slice(2);
const sha = (bytes) => createHash("sha256").update(bytes).digest("hex");
const forms = [(t) => `Explain ${t} in two sentences.`, (t) => `Écris trois phrases sur ${t}.`];
const open = ["the sea", "old maps", "bread", "chess", "copper", "a lighthouse", "a thunderstorm", "winter in Ottawa", "le fleuve Congo", "a train station"].flatMap((t) => forms.map((f) => f(t)));
// Answers of a word or two, of which the model is sure: the hardest case.
const short = [
  "Capital of Canada? One word.", "What is 2+2? Digits only.", "Capital of France? One word.", "Opposite of hot? One word.", "How many days in a week? Digits only.", "Name one planet. One word.",
  "Largest ocean? One word.", "What is 10 times 10? Digits only.", "What animal barks? One word.", "What is 7 minus 5? Digits only.", "Frozen water is called? One word.", "How many legs has a spider? Digits only.",
  "Colour of grass? One word.", "Language of Brazil? One word.", "Is Paris in Germany? Yes or no.", "Is the sun a star? Yes or no.", "What is 9 times 9? Digits only.", "Season after winter? One word.", "Which metal is liquid when warm? One word.", "Capital of Japan? One word.",
];
const requests = [...open.map((content, i) => ({ content, maxTokens: 70, seed: 1000 + i })), ...short.map((content, i) => ({ content, maxTokens: i % 2 ? 8 : 1, seed: 2000 + i }))];
assert.deepEqual([open.length, short.length, requests.length], [20, 20, 40]);

const dir = mkdtempSync(path.join(os.tmpdir(), "probabilities-"));
process.on("exit", () => rmSync(dir, { recursive: true, force: true }));
const runner = fileURLToPath(new URL("../../mbongo-chat/runner.mjs", import.meta.url));
const { probabilities, ...plain } = ENVIRONMENT;
assert.ok(probabilities);

/** Starts the engine with one set of kernels. Null: this processor cannot run it. */
async function start(kernels, n) {
  const at = path.join(dir, "engine");
  rmSync(at, { recursive: true, force: true });
  cpSync(engine, at, { recursive: true, verbatimSymlinks: true, filter: (f) => !/^libggml-cpu-/.test(path.basename(f)) || path.basename(f) === `libggml-cpu-${kernels}.so` });
  if (kernels === "haswell") assert.equal(filesDigest(at), ENVIRONMENT.engine.files_sha256, "not the reference engine");
  const port = 19000 + Math.floor(Math.random() * 900), url = `http://127.0.0.1:${port}`;
  const server = spawn(path.join(at, "llama-server"), ["--model", model, "--alias", MODEL.id, "--host", "127.0.0.1", "--port", String(port), ...ENVIRONMENT.arguments, "--threads", n, "--threads-batch", n, "--no-webui", "--offline"], { stdio: "ignore" });
  const ended = new Promise((r) => server.on("close", r));
  for (let i = 0; !(await fetch(`${url}/health`).then((r) => r.ok, () => false)); i++) {
    if (server.exitCode !== null || server.signalCode !== null) return null;
    assert.ok(i < 600, "the engine did not start");
    await new Promise((r) => setTimeout(r, 500));
  }
  const stat = () => readFileSync(`/proc/${server.pid}/stat`, "utf8").split(") ")[1].split(" ");
  return {
    url, stop: () => { server.kill("SIGKILL"); return ended; },
    cpuSeconds: () => (Number(stat()[11]) + Number(stat()[12])) / 100, // clock ticks, 100 a second on Linux
    peakMib: () => Math.round(Number(/VmHWM:\s+(\d+)/.exec(readFileSync(`/proc/${server.pid}/status`, "utf8"))[1]) / 1024),
  };
}
/** One answer, as a provider and a verifier make it: its signed bytes. */
function answer(url, { content, maxTokens, seed }, environment) {
  const environmentFile = path.join(dir, "environment.json"), warm = seed % 2 === 1;
  writeFileSync(environmentFile, JSON.stringify(environment));
  const spec = chatJob(MODEL, { maxTokens, seed, temperatureMilli: warm ? 700 : 0, topPMilli: warm ? 800 : 1000 }, environment);
  writeFileSync(path.join(dir, "job.json"), spec);
  const input = Buffer.from(chatInput([{ role: "user", content }], "00".repeat(32)));
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [runner, url, MODEL.sha256, "--environment", environmentFile], { env: { MBONGO_JOB_DIR: dir }, stdio: ["pipe", "pipe", "inherit"] });
    const out = [];
    child.stdout.on("data", (d) => out.push(d));
    child.on("close", (code) => { const all = Buffer.concat(out); if (code === 0) resolve(JSON.parse(all.subarray(all.indexOf(10) + 1))); else reject(new Error("the runner failed")); });
    child.stdin.end(Buffer.concat([Buffer.from(`mbongo-runner:v1 ${sha(spec)} ${input.length}\n`), input]));
  });
}
async function pass(server, environment) {
  const began = performance.now(), cpu = server.cpuSeconds(), answers = [];
  for (const request of requests) {
    const a = await answer(server.url, request, environment);
    assert.equal(a.probabilities !== undefined, environment.probabilities !== undefined);
    answers.push({ text: sha(JSON.stringify([a.choices, a.usage])), numbers: a.probabilities?.sha256, tokens: a.usage.completion_tokens });
  }
  return { answers, seconds: (performance.now() - began) / 1000, cpu: server.cpuSeconds() - cpu, peakMib: server.peakMib() };
}
const count = (a, b, what) => {
  const same = requests.map((_, i) => a.answers[i][what] === b.answers[i][what]);
  return { open: same.slice(0, 20).filter(Boolean).length, short: same.slice(20).filter(Boolean).length };
};
const round = (n) => Math.round(n * 10) / 10;

const first = await start("haswell", threads);
assert.ok(first, "this processor cannot run the reference");
await answer(first.url, requests[0], ENVIRONMENT); // the first one also reads the model
const passes = [];
for (const environment of [plain, ENVIRONMENT, ENVIRONMENT, plain]) passes.push(await pass(first, environment)); // so that a drift weighs on both
await first.stop();
const [without, reference, repeated, withoutAgain] = passes;
const again = await start("haswell", otherThreads), restarted = await pass(again, ENVIRONMENT);
await again.stop();
const flags = /^flags\s*:(.*)$/m.exec(readFileSync("/proc/cpuinfo", "utf8"))[1].split(" ");
const result = {
  cpu: os.cpus()[0].model.trim(), avx512: flags.includes("avx512f"), threads: [threads, otherThreads], tokens: reference.answers.reduce((n, a) => n + a.tokens, 0),
  same_again: count(reference, repeated, "numbers"), same_after_a_restart: count(reference, restarted, "numbers"), same_text_without: count(reference, without, "text"),
  digest: sha(reference.answers.map((a) => `${a.text} ${a.numbers}`).join()),
  cost: {
    seconds: { without: round(without.seconds + withoutAgain.seconds), with: round(reference.seconds + repeated.seconds) },
    cpu_seconds: { without: round(without.cpu + withoutAgain.cpu), with: round(reference.cpu + repeated.cpu) },
    peak_mib: { without: without.peakMib, with: repeated.peakMib },
  },
  kernels: {},
};
console.log(JSON.stringify(result));
for (const name of readdirSync(engine).map((f) => /^libggml-cpu-(.+)\.so$/.exec(f)?.[1]).filter((k) => k && k !== "haswell").sort()) {
  const other = await start(name, threads);
  if (other) {
    const found = await pass(other, ENVIRONMENT);
    await other.stop();
    result.kernels[name] = { same_text: count(reference, found, "text"), same_numbers: count(reference, found, "numbers") };
  } else result.kernels[name] = "not on this processor";
  console.log(name, JSON.stringify(result.kernels[name]));
}
writeFileSync(file, JSON.stringify(result, null, 1));
for (const same of [result.same_again, result.same_after_a_restart, result.same_text_without]) assert.deepEqual(same, { open: 20, short: 20 }, "the reference does not repeat");
