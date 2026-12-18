// Starts Mbongo Chat on this machine, with a provider of its own unless chat.json says otherwise: the model server, the
// provider, its console and the gateway. Ctrl-C stops them all.
// usage: node start.mjs <directory>     A new directory is prepared for the built-in dev network. See README.md.
import { execFile, execFileSync, spawn } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { closeSync, createReadStream, existsSync, mkdirSync, openSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createNode, recompute } from "./compute.mjs";
import { createGateway } from "./gateway.mjs";
import { RUNTIME } from "./job.mjs";
import { createPool, registry } from "./providers.mjs";
import { createRelay } from "./relay.mjs";
import { connection, MODEL, prepare, readVerifier, secret } from "./setup.mjs";
import { createUsers } from "./users.mjs";
import { createVerification } from "./verification.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const tools = path.resolve(here, "..", "scripts", "provider");
const windows = process.platform === "win32";
// The build that scripts/setup-mvp-inference-runtime.sh installs.
const LLAMA_SHA256 = windows
  ? "6a4635aeb35656153d4bfeeddf761d24ed84aada9c9108d580737cbed465141b"
  : "3f2b53013c2eb596c8aca87e4740240a41f95bcebf72e61084d6d5ba0db761cc";
const LOCAL = "This computer";

const stop = (message) => { console.error(message); process.exit(1); };
if (!process.argv[2]) stop("usage: node start.mjs <directory>");
const dir = path.resolve(process.argv[2]);
const at = (...names) => path.join(dir, ...names);
prepare(dir);
const { config, program, connect, models } = connection(dir);
const local = config.local_provider !== false;
for (const name of local ? ["job_client", "provider_service", "mvp_service"] : ["job_client"]) {
  if (!existsSync(program(name))) stop(`${name} not found in ${config.programs}: build it first, see README.md`);
}
const network = config.genesis ? ["--genesis", config.genesis] : ["--dev"];
const node = createNode(config);
if (!(await node.status()).ready) stop(`the node at ${config.rpc_url} is not ready, or is on another network`);

// The first user is the operator. Others come from admin.mjs, each with a key of their own.
const users = createUsers(dir);
secret(at("api.key"), randomBytes(32).toString("hex"));
if (users.list().length === 0) users.add("Operator", { requests_per_day: 1000, operator: true }, readFileSync(at("api.key"), "utf8").trim());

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

async function verify(what, file, expected) {
  if (!existsSync(file)) stop(`${what} not found: ${file}`);
  const hash = createHash("sha256");
  for await (const chunk of createReadStream(file)) hash.update(chunk);
  if (hash.digest("hex") !== expected) stop(`${what} is not the expected file: ${file}`);
  console.log(`${what}: SHA-256 checked`);
}

/** A provider on this machine, WITHOUT isolation: for this gateway only. See README.md. */
async function startProvider() {
  for (const name of ["state", "artifacts", "work", "host", "status"]) mkdirSync(at(name), { recursive: true });
  for (const name of ["state.key", "model-server.key", "console.key"]) secret(at(name), randomBytes(32).toString("hex"));
  await verify("model server", config.model_server, LLAMA_SHA256);
  await verify("model file", config.model_file, MODEL.sha256);

  // The provider's account must exist before it can anchor a receipt. On the dev network, the public account funds it.
  const operator = (keyFile, ...args) => execFileSync(program("mvp_service"), ["--rpc-url", config.rpc_url, "--rest-url", config.rest_url, ...network, ...args], {
    encoding: "utf8", env: { ...process.env, MBONGO_MVP_EXECUTOR_KEY_FILE: keyFile },
  });
  const address = (keyFile) => operator(keyFile, "executor-address").trim();
  const executor = address(config.executor_key_file);
  const account = await (await fetch(`${config.rest_url}/accounts/${executor}`)).json();
  if (!(Number(account.balance) > 0)) {
    if (config.genesis) stop(`the provider's account does not exist yet: ${executor}`);
    operator(config.executor_key_file, "fund-executor", "--funder-key-file", config.client_key_file);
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

  const save = (name, value) => writeFileSync(at(name), JSON.stringify(value, null, 2) + "\n");
  const tool = (...args) => new Promise((resolve) => { execFile(process.execPath, args, { encoding: "utf8", windowsHide: true }, (error, stdout) => resolve(error ? null : stdout)); });
  await tool(path.join(tools, "host.mjs"), dir, at("host", "host.json"));
  if (!existsSync(at("host", "calibration.json"))) {
    console.log("calibrating: once, less than a minute");
    const measured = await tool(path.join(tools, "calibrate.mjs"), modelUrl, MODEL.id, MODEL.sha256, at("model-server.key"));
    if (measured) writeFileSync(at("host", "calibration.json"), measured);
  }
  // It accepts this gateway's account, and nobody else.
  save("consumers.json", { consumers: [{ name: "Mbongo Chat", account: address(config.client_key_file) }] });
  save("provider.json", {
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
    claims_files: [at("host", "host.json"), at("host", "calibration.json")],
    status_file: at("status", "status.json"),
    runtimes: [{
      ...RUNTIME,
      binary_sha256: null, // it would pin Node.js, not the model server
      command: [process.execPath, path.join(here, "runner.mjs"), modelUrl, MODEL.sha256, at("model-server.key")],
      pass_env: windows ? ["SystemRoot"] : [],
      models: [{ id: MODEL.id, sha256: MODEL.sha256 }],
    }],
  });
  keep("provider", program("provider_service"), ["--config", at("provider.json"), ...network]);
  const entry = { name: LOCAL, executor, url: `http://127.0.0.1:${config.provider_port}`, client_key_file: config.client_key_file };
  await until("the provider", async () => (await connect(entry).declaration(models))?.eligible, 60);
  const known = registry(dir).list();
  const before = known.find((e) => e.name === LOCAL);
  registry(dir).save([...known.filter((e) => e.name !== LOCAL), { ...(before?.executor === executor && { measured: before.measured, suspended: before.suspended }), ...entry }]);
  console.log(`provider: ${executor}`);

  if (config.console_port) {
    save("console.json", {
      port: config.console_port, key_file: at("console.key"), status_file: at("status", "status.json"),
      host_file: at("host", "host.json"), calibration_file: at("host", "calibration.json"), explorer_url: config.explorer_url,
    });
    keep("console", process.execPath, [path.join(tools, "console", "console.mjs"), at("console.json")]);
    console.log(`provider console: http://127.0.0.1:${config.console_port}, with the key in ${at("console.key")}`);
  }
}
if (local) await startProvider();

const entries = () => registry(dir).list().filter((e) => local || e.name !== LOCAL);
if (entries().length === 0) stop("no provider: add one with admin.mjs, see README.md");
const verification = createVerification({ dir, providers: registry(dir), verifier: () => readVerifier(dir), recompute: (verifier, evidence) => recompute(config, verifier, evidence) });
const pool = createPool({ entries, compute: connect, models });
const relay = createRelay({ pool, verifier: () => readVerifier(dir), users });
const gateway = createGateway({ verification, relay, pool, node, users, models, port: config.port });
gateway.on("error", (e) => { console.error(`gateway: ${e.code}`); shutdown(1); });
gateway.listen(config.port, "127.0.0.1", () => {
  console.log(`\nMbongo Chat: http://127.0.0.1:${config.port}\naccess key:  ${at("api.key")}\nproviders:   ${entries().map((e) => e.name).join(", ")}\nCtrl-C to stop.`);
});
