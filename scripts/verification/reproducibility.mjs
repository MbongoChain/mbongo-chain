// V1 and V2: the same 50 questions, several times, with an engine started again and other thread counts. Prints one digest per
// answer, to compare with those of other machines.
// usage: node reproducibility.mjs <engine dir with the AVX2 kernels only> <model file> <threads,threads,…> <result file>
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { filesDigest } from "../../mbongo-chat/environment.mjs";
import { chatInput, chatJob } from "../../mbongo-chat/job.mjs";
import { ENVIRONMENT, MODEL } from "../../mbongo-chat/setup.mjs";

const [engine, model, threads, file] = process.argv.slice(2);
assert.equal(filesDigest(engine), ENVIRONMENT.engine.files_sha256, "another engine");
const sha = (bytes) => createHash("sha256").update(bytes).digest("hex");
const topics = ["the sea", "a train station", "old maps", "bread", "a thunderstorm", "chess", "le fleuve Congo", "a lighthouse", "copper", "winter in Ottawa"];
const forms = [(t) => `Explain ${t} in two sentences.`, (t) => `Write a short poem about ${t}.`, (t) => `Give four facts about ${t}.`, (t) => `Écris trois phrases sur ${t}.`, (t) => `Invent a question about ${t}, then answer it.`];
const questions = topics.flatMap((t) => forms.map((form) => form(t)));
assert.equal(questions.length, 50);
const dir = mkdtempSync(path.join(os.tmpdir(), "reproducibility-"));
const environment = path.join(dir, "environment.json");
writeFileSync(environment, JSON.stringify(ENVIRONMENT));
const runner = fileURLToPath(new URL("../../mbongo-chat/runner.mjs", import.meta.url));

/** One answer, made as a provider and a verifier make it: the runner, its frame, its signed bytes. */
function answer(url, i) {
  const warm = i % 2 === 1;
  writeFileSync(path.join(dir, "job.json"), chatJob(MODEL, { maxTokens: 80, seed: 1000 + i, temperatureMilli: warm ? 700 : 0, topPMilli: warm ? 800 : 1000 }, ENVIRONMENT));
  const input = Buffer.from(chatInput([{ role: "user", content: questions[i] }], "00".repeat(32)));
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [runner, url, MODEL.sha256, "--environment", environment], { env: { MBONGO_JOB_DIR: dir }, stdio: ["pipe", "pipe", "inherit"] });
    const out = [];
    child.stdout.on("data", (d) => out.push(d));
    child.on("close", (code) => (code === 0 ? resolve(sha(Buffer.concat(out))) : reject(new Error("the runner failed"))));
    child.stdin.end(Buffer.concat([Buffer.from(`mbongo-runner:v1 ${"0".repeat(64)} ${input.length}\n`), input]));
  });
}
const runs = [];
for (const n of threads.split(",")) {
  const port = 19000 + Math.floor(Math.random() * 900), url = `http://127.0.0.1:${port}`;
  const server = spawn(path.join(engine, "llama-server"), ["--model", model, "--alias", MODEL.id, "--host", "127.0.0.1", "--port", String(port), ...ENVIRONMENT.arguments, "--threads", n, "--threads-batch", n, "--no-webui", "--offline"], { stdio: "ignore" });
  for (let i = 0; !(await fetch(`${url}/health`).then((r) => r.ok, () => false)); i++) { assert.ok(i < 600, "the engine did not start"); await new Promise((r) => setTimeout(r, 500)); }
  const started = performance.now(), answers = [];
  for (let i = 0; i < questions.length; i++) answers.push(await answer(url, i));
  runs.push({ threads: Number(n), seconds: Math.round((performance.now() - started) / 1000), answers });
  server.kill();
  await new Promise((r) => server.on("close", r));
}
const same = questions.filter((_, i) => runs.every((run) => run.answers[i] === runs[0].answers[i])).length;
const flags = /^flags\s*:(.*)$/m.exec(readFileSync("/proc/cpuinfo", "utf8"))[1].split(" ");
const result = { cpu: os.cpus()[0].model.trim(), avx512: flags.includes("avx512f"), runs: runs.map(({ threads: t, seconds }) => ({ threads: t, seconds })), questions: questions.length, identical: same, digest: sha(runs[0].answers.join()), answers: runs[0].answers };
writeFileSync(file, JSON.stringify(result));
console.log(JSON.stringify({ ...result, answers: undefined }));
assert.equal(runs.length * questions.length, threads.split(",").length * 50);
assert.equal(same, questions.length, "some answers changed on this machine");
