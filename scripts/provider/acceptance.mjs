// The consumer's side of acceptance.sh: real requests, each receipt checked independently, then attacks from inside a job.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { canonical } from "../../mbongo-chat/canonical.mjs";
import { conforming } from "../../mbongo-chat/test/schema.mjs";
import { createCompute } from "../../mbongo-chat/compute.mjs";
import { NOWHERE, search } from "./traces.mjs";

const [programs, work, executor, sha256, only] = process.argv.slice(2);
// The dev network, unless these two name another one.
const { MBONGO_GENESIS: genesis = null, MBONGO_CHAIN_ID: chain = "0x2fd700acc09b3d1752ca6fe21e7d6f4844917c5a9fcd41a34fe1d13d7deed1a4" } = process.env;
const base = {
  rpc_url: "http://127.0.0.1:9944/rpc", rest_url: "http://127.0.0.1:8080", provider_url: "http://127.0.0.1:8760",
  client_key_file: path.join(work, "client.key"), job_client: path.join(programs, "job_client"), executor,
};
const compute = createCompute({
  ...base, chain_id: chain, genesis, explorer_url: null,
  model: { id: "qwen3-4b-instruct-2507-q4_k_m", sha256 }, timeout_secs: 240,
});
const engine = () => execFileSync("systemctl", ["show", "-p", "MainPID", "--value", "mbongo-model"], { encoding: "utf8" }).trim();
async function ask(content, maxTokens = 60, responseSchema = undefined) {
  const r = await compute.infer({ messages: [{ role: "user", content }], maxTokens, temperatureMilli: 0, topPMilli: 1000, seed: 1, responseSchema });
  assert.equal(r.mbongo.status, "verified");
  assert.equal(r.mbongo.checks.length, 5);
  console.log(`verified: task ${r.mbongo.task.height}, receipt ${r.mbongo.receipt.height}, ${r.mbongo.duration_ms} ms, model ${r.mbongo.inference_ms} ms, ${r.usage.prompt_tokens}+${r.usage.completion_tokens} tokens: ${JSON.stringify(r.content.slice(0, 90))}`);
  return r;
}

if (only) {
  await ask("Say hello in one word.");
  process.exit(0);
}

// Several requests, one loaded model.
const loaded = engine();
const questions = ["What is the capital of Canada? One word.", "Name three primary colours.", "Explain in one sentence what a receipt is.", "What is 12 times 12? Only the number.", "Write one sentence about the sea."];
const answers = [];
for (const q of questions) answers.push(await ask(q));
assert.match(answers[0].content, /Ottawa/);
assert.match(answers[3].content, /144/);
assert.equal(engine(), loaded, "the model was loaded again");
console.log(`${questions.length} requests, one engine process`);

// With a schema, the answer is JSON of that schema, and not a <think> block that the engine keeps apart from an empty text.
const object = (properties) => ({ type: "object", properties, required: Object.keys(properties), additionalProperties: false });
const structured = [
  ["Give me a fictional city with its population.", object({ city: { type: "string" }, population: { type: "integer" } })],
  ["Name three primary colours.", object({ colours: { type: "array", items: { type: "string" }, minItems: 3, maxItems: 3 } })],
  ["Is the sea salty? Say how sure you are.", object({ answer: { type: "boolean" }, certainty: { type: "string", enum: ["low", "medium", "high"] } })],
];
for (const [question, schema] of structured) {
  const r = await ask(question, 80, JSON.stringify(schema));
  assert.equal(r.finishReason, "stop");
  conforming(schema, r.content);
}
console.log(`${structured.length} answers with a schema: each is JSON, and conforms to it`);

// The engine dies while it answers. The request still ends with a verified answer.
const interrupted = ask("Count from one to thirty in words.", 120);
await new Promise((r) => setTimeout(r, 6000));
execFileSync("systemctl", ["kill", "--kill-whom=main", "-s", "KILL", "mbongo-model"]);
console.log("engine killed during a request");
await interrupted;
assert.notEqual(engine(), loaded);
console.log("the request was answered by the restarted engine");

// A question is in no file, log, argument or environment variable of this computer, while it is answered and after.
const canary = `canary-${randomBytes(12).toString("hex")}`;
const traces = search(canary, ["/run/mbongo-model", ...["bin", "host", "keys", "state", "status", "work", "artifacts"].map((d) => `/srv/mbongo/${d}`)]);
const planted = path.join(work, "planted");
writeFileSync(planted, `xx${canary}xx`);
assert.deepEqual(traces().files, [planted], "the search finds nothing at all");
rmSync(planted);
let answered = false, searches = 0;
const asked = ask(`Repeat this, then count from one to fifteen in words: ${canary}`, 120).finally(() => { answered = true; });
while (!answered) {
  assert.deepEqual(traces(), NOWHERE, "a question was written while it was answered");
  searches += 1;
  await new Promise((r) => setTimeout(r, 200));
}
assert.ok((await asked).content.includes(canary), "the question did not reach the model");
assert.deepEqual(traces(), NOWHERE, "a question was left behind");
assert.ok(searches >= 5, `only ${searches} searches`);
console.log(`a question, searched ${searches} times while it was answered and once after: in no file, argument, environment or log`);

// From inside a job, with a connection to the engine: everything else a runner could try.
function job(params, limits = { max_wall_ms: 60_000, max_memory_mib: 256 }) {
  const file = (name, text) => { writeFileSync(path.join(work, name), text); return path.join(work, name); };
  const spec = canonical({
    workload: "fixture-sum", runtime: { family: "test-fixture", revision: "1", accelerator_class: "cpu" }, artifacts: [],
    input: { type: "canonical-json", max_bytes: 64 }, output: { type: "canonical-json", max_bytes: 65_536 }, limits,
    determinism: "NON_DETERMINISTIC", confidentiality: ["PUBLIC"], params,
  });
  const run = spawnSync(base.job_client, [
    ...(genesis ? ["--genesis", genesis] : ["--dev"]), "--provider", base.provider_url, "--executor", executor.slice(2), "--key-file", base.client_key_file,
    "--job-spec", file("attack.json", spec), "--input", file("attack.input", "[1]"),
  ], { encoding: "utf8" });
  assert.equal(run.status, 0, run.stderr);
  return JSON.parse(Buffer.from(JSON.parse(run.stdout).output, "hex"));
}
const services = { dbus: "/run/dbus/system_bus_socket", resolver: "/run/systemd/resolve/io.systemd.Resolve", docker: "/run/docker.sock", model: "/run/mbongo-model/model.sock", journal: "/run/systemd/journal/stdout", abstract: "@mbongo-none" };
const { run, ...unix } = job({ mode: "unix", targets: Object.entries(services).map(([name, p]) => ({ name, path: p })) });
assert.deepEqual(run, ["mbongo-model"]);
assert.deepEqual(new Set(Object.values(unix)), new Set(["EACCES"]), JSON.stringify(unix));
assert.equal(Object.keys(unix).length, Object.keys(services).length);
console.log(`local services, from a job: ${Object.keys(unix).join(", ")}: all refused`);

const targets = [["node", 9944], ["rest", 8080], ["provider", 8760], ["console", 8770], ["ssh", 22]].map(([name, port]) => ({ name, proto: "tcp", host: "127.0.0.1", port }));
targets.push({ name: "outside", proto: "tcp", host: "1.1.1.1", port: 443 }, { name: "dns", proto: "udp", host: "127.0.0.53", port: 53 });
const net = job({ mode: "net", targets });
for (const { name } of targets) assert.ok(net[name].main !== "OK" && net[name].descendant === "DENIED", `${name} ${JSON.stringify(net[name])}`);
console.log(`network, from a job and a detached descendant: ${targets.map((t) => t.name).join(", ")}: all refused`);

const secrets = ["/srv/mbongo/keys/executor.key", "/srv/mbongo/keys/state.key", "/srv/mbongo/state/provider-state.journal", `/srv/mbongo/models/${sha256}.gguf`, "/srv/mbongo/consumers.json", "/srv/mbongo/status/status.json"];
const attack = job({ mode: "attack", targets: secrets, service_pid: 1, cgroup_root: "/sys/fs/cgroup/mbongo-provider" });
for (const action of ["read", "write", "unlink"]) assert.deepEqual(new Set(attack[action]), new Set(["EACCES"]), `${action} ${attack[action]}`);
assert.equal(attack.setuid_root, "EPERM");
assert.equal(attack.identity.cap_eff, "0000000000000000");
console.log("keys, state, model file, accepted accounts and status: not readable, writable or removable from a job");

// What is not part of the view does not exist. The last four are the ways from WSL to its Windows host.
const absent = ["/etc/mbongo/console.key", "/etc/shadow", "/home", "/init", "/mnt", "/run/WSL", "/proc/sys/fs/binfmt_misc/WSLInterop"];
const outside = job({ mode: "attack", targets: absent, service_pid: 1, cgroup_root: "/sys/fs/cgroup/mbongo-provider" });
assert.deepEqual(new Set(outside.read), new Set(["ENOENT"]), JSON.stringify(outside.read));
console.log(`outside the view: ${absent.join(", ")}: absent`);
