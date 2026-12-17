// Starts Mbongo Chat on this machine: the model server, the provider and the gateway. Ctrl-C stops all three.
// usage: node start.mjs <directory>     A new directory is prepared for the built-in dev network. See README.md.
import { execFileSync, spawn } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { closeSync, createReadStream, existsSync, mkdirSync, openSync, readFileSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createCompute, readKey } from "./compute.mjs";
import { createGateway } from "./gateway.mjs";
import { LIMITS, RUNTIME } from "./job.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const windows = process.platform === "win32";
const exe = windows ? ".exe" : "";
// The build and the model that scripts/setup-mvp-inference-runtime.sh installs.
const LLAMA_SHA256 = windows
  ? "6a4635aeb35656153d4bfeeddf761d24ed84aada9c9108d580737cbed465141b"
  : "3f2b53013c2eb596c8aca87e4740240a41f95bcebf72e61084d6d5ba0db761cc";
const MODEL = {
  id: "qwen3-4b-instruct-2507-q4_k_m",
  name: "Qwen3-4B",
  sha256: "3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597",
};
const DEV_CHAIN_ID = "0x2fd700acc09b3d1752ca6fe21e7d6f4844917c5a9fcd41a34fe1d13d7deed1a4";

const stop = (message) => { console.error(message); process.exit(1); };
if (!process.argv[2]) stop("usage: node start.mjs <directory>");
const dir = path.resolve(process.argv[2]);
const at = (...names) => path.join(dir, ...names);
const secret = (name, value) => { if (!existsSync(at(name))) writeFileSync(at(name), value + "\n", { mode: 0o600, flag: "wx" }); };

for (const name of ["state", "artifacts", "work", "requests", "logs"]) mkdirSync(at(name), { recursive: true });
for (const name of ["state.key", "api.key", "model-server.key"]) secret(name, randomBytes(32).toString("hex"));
if (!existsSync(at("chat.json"))) {
  secret("client.key", "aa".repeat(32)); // the dev network's funded account: its key is PUBLIC
  secret("executor.key", randomBytes(32).toString("hex"));
  const cache = path.join(process.env.MBONGO_INFER_HOME ?? path.join(os.homedir(), ".cache", "mbongo", "inference"));
  writeFileSync(at("chat.json"), JSON.stringify({
    chain_id: DEV_CHAIN_ID,
    genesis: null, // null is the built-in dev network; otherwise the network's genesis file
    rpc_url: "http://127.0.0.1:9944/rpc",
    rest_url: "http://127.0.0.1:8080",
    explorer_url: "http://127.0.0.1:3100",
    port: 8750,
    provider_port: 8760,
    model_port: 9931,
    threads: Math.max(1, Math.floor(os.cpus().length / 2)),
    client_key_file: at("client.key"),
    executor_key_file: at("executor.key"),
    programs: path.resolve(here, "..", "target", "release"),
    model_server: windows ? path.join(cache, "runtime", "b11669-win-cpu-x64", "llama-server.exe") : path.join(cache, "runtime", "b11669-ubuntu-x64", "llama-b11669", "llama-server"),
    model_file: path.join(cache, "models", "Qwen3-4B-Instruct-2507-Q4_K_M.gguf"),
  }, null, 2) + "\n");
  console.log(`prepared ${at("chat.json")} for the built-in dev network`);
}
const config = JSON.parse(readFileSync(at("chat.json"), "utf8"));
const program = (name) => path.join(config.programs, name + exe);
for (const name of ["job_client", "provider_service", "mvp_service"]) {
  if (!existsSync(program(name))) stop(`${name} not found in ${config.programs}: build it first, see README.md`);
}
const network = config.genesis ? ["--genesis", config.genesis] : ["--dev"];

async function verify(what, file, expected) {
  if (!existsSync(file)) stop(`${what} not found: ${file}`);
  const hash = createHash("sha256");
  for await (const chunk of createReadStream(file)) hash.update(chunk);
  if (hash.digest("hex") !== expected) stop(`${what} is not the expected file: ${file}`);
  console.log(`${what}: SHA-256 checked`);
}
await verify("model server", config.model_server, LLAMA_SHA256);
await verify("model file", config.model_file, MODEL.sha256);

const compute = (executor) => createCompute({
  ...config, executor, model: MODEL, provider_url: `http://127.0.0.1:${config.provider_port}`,
  job_client: program("job_client"), work_dir: at("requests"), timeout_secs: LIMITS.wallMs / 1000 + 60,
});

// The provider's account must exist before it can anchor a receipt. On the dev network, the public account funds it.
const operator = (keyFile, ...args) => execFileSync(program("mvp_service"), ["--rpc-url", config.rpc_url, "--rest-url", config.rest_url, ...network, ...args], {
  encoding: "utf8", env: { ...process.env, MBONGO_MVP_EXECUTOR_KEY_FILE: keyFile },
});
const address = (keyFile) => operator(keyFile, "executor-address").trim();
const executor = address(config.executor_key_file);
if (!(await compute(executor).available()).node) stop(`the node at ${config.rpc_url} is not ready, or is on another network`);
const account = await (await fetch(`${config.rest_url}/accounts/${executor}`)).json();
if (!(Number(account.balance) > 0)) {
  if (config.genesis) stop(`the provider's account does not exist yet: ${executor}`);
  operator(config.executor_key_file, "fund-executor", "--funder-key-file", config.client_key_file);
}

let stopping = false;
const children = new Set();
/** Keeps one program running: started again when it stops, five times at most. */
function keep(name, command, args, restarts = 0) {
  const log = openSync(at("logs", `${name}.log`), "a");
  const child = spawn(command, args, { stdio: ["ignore", log, log], windowsHide: true });
  closeSync(log);
  children.add(child);
  child.on("error", () => {});
  child.on("close", () => {
    children.delete(child);
    if (stopping) return;
    if (restarts === 5) { console.error(`the ${name} keeps stopping: see ${at("logs")}`); return shutdown(1); }
    console.error(`the ${name} stopped: starting it again`);
    setTimeout(() => { if (!stopping) keep(name, command, args, restarts + 1); }, 1000);
  });
}
function shutdown(code) {
  stopping = true;
  for (const child of children) child.kill();
  process.exit(code);
}
process.on("SIGINT", () => shutdown(0));
process.on("SIGTERM", () => shutdown(0));
process.on("exit", () => { for (const child of children) child.kill(); });

async function until(what, ready, seconds) {
  for (let i = 0; i < seconds * 4; i++) {
    if (await ready().catch(() => false)) return;
    await new Promise((r) => setTimeout(r, 250));
  }
  console.error(`${what} did not start: see ${at("logs")}`);
  shutdown(1);
}

// It stays loaded between requests, needs a key, and answers no web page.
const modelUrl = `http://127.0.0.1:${config.model_port}`;
const free = await fetch(`${modelUrl}/health`).then(() => false, () => true);
if (!free) stop(`port ${config.model_port} is already in use`);
keep("model-server", config.model_server, [
  "--model", config.model_file, "--alias", MODEL.id, "--host", "127.0.0.1", "--port", String(config.model_port),
  "--api-key-file", at("model-server.key"), "--cors-origins", modelUrl, "--no-cors-credentials",
  "--n-gpu-layers", "0", "--threads", String(config.threads), "--threads-batch", String(config.threads),
  "--ctx-size", "8192", "--parallel", "1", "--no-webui", "--no-slots", "--no-cache-prompt", "--log-verbosity", "2",
]);
await until("the model server", async () => (await fetch(`${modelUrl}/health`)).ok, 120);
console.log(`model server: ${MODEL.name} loaded`);

// The provider accepts this gateway's account, and nobody else.
writeFileSync(at("consumers.json"), JSON.stringify({ consumers: [{ name: "Mbongo Chat", account: address(config.client_key_file) }] }, null, 2) + "\n");
writeFileSync(at("provider.json"), JSON.stringify({
  bind: `127.0.0.1:${config.provider_port}`,
  rpc_url: config.rpc_url,
  rest_url: config.rest_url,
  executor_key_file: config.executor_key_file,
  state_dir: at("state"),
  state_key_file: at("state.key"),
  artifact_dir: at("artifacts"),
  work_dir: at("work"),
  isolation: { mode: "none" }, // isolates nothing: this machine only, see README.md
  consumers_file: at("consumers.json"),
  runtimes: [{
    ...RUNTIME,
    binary_sha256: null, // it would pin Node.js, not the model server
    command: [process.execPath, path.join(here, "runner.mjs"), modelUrl, MODEL.sha256, at("model-server.key")],
    pass_env: windows ? ["SystemRoot"] : [],
  }],
}, null, 2) + "\n");
keep("provider", program("provider_service"), ["--config", at("provider.json"), ...network]);
await until("the provider", async () => (await compute(executor).available()).provider, 60);
console.log(`provider: ${executor}`);

const gateway = createGateway({ compute: compute(executor), model: MODEL, apiKey: readKey(at("api.key")), port: config.port });
gateway.on("error", (e) => { console.error(`gateway: ${e.code}`); shutdown(1); });
gateway.listen(config.port, "127.0.0.1", () => {
  console.log(`\nMbongo Chat: http://127.0.0.1:${config.port}\naccess key:  ${at("api.key")}\nCtrl-C to stop.`);
});
