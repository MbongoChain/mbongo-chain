// The directory of one gateway: its configuration and its keys. Used by start.mjs and admin.mjs.
import { randomBytes } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createCompute } from "./compute.mjs";
import { readEnvironment } from "./environment.mjs";
import { LIMITS } from "./job.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const windows = process.platform === "win32";
const DEV_CHAIN_ID = "0x2fd700acc09b3d1752ca6fe21e7d6f4844917c5a9fcd41a34fe1d13d7deed1a4";
// The model that scripts/setup-mvp-inference-runtime.sh installs: the only one that was tested.
export const MODEL = {
  id: "qwen3-4b-instruct-2507-q4_k_m",
  name: "Qwen3-4B",
  sha256: "3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597",
};

export const secret = (file, value) => { if (!existsSync(file)) writeFileSync(file, value + "\n", { mode: 0o600, flag: "wx" }); };

/** A new directory is made ready for the built-in dev network. An existing one is left as it is. */
export function prepare(dir) {
  const at = (...names) => path.join(dir, ...names);
  mkdirSync(at("logs"), { recursive: true });
  if (existsSync(at("chat.json"))) return;
  secret(at("client.key"), "aa".repeat(32)); // the dev network's funded account: its key is PUBLIC
  secret(at("executor.key"), randomBytes(32).toString("hex"));
  const cache = process.env.MBONGO_INFER_HOME ?? path.join(os.homedir(), ".cache", "mbongo", "inference");
  writeFileSync(at("chat.json"), JSON.stringify({
    chain_id: DEV_CHAIN_ID,
    genesis: null, // null is the built-in dev network; otherwise the network's genesis file
    rpc_url: "http://127.0.0.1:9944/rpc",
    rest_url: "http://127.0.0.1:8080",
    explorer_url: "http://127.0.0.1:3100",
    port: 8750,
    programs: path.resolve(here, "..", "target", "release"),
    local_provider: true, // false: only the providers that admin.mjs added
    provider_port: 8760,
    model_port: 9931,
    console_port: 8770,
    threads: Math.max(1, Math.floor(os.cpus().length / 2)),
    client_key_file: at("client.key"),
    executor_key_file: at("executor.key"),
    model_server: windows ? path.join(cache, "runtime", "b11669-win-cpu-x64", "llama-server.exe") : path.join(cache, "runtime", "b11669-ubuntu-x64", "llama-b11669", "llama-server"),
    model_file: path.join(cache, "models", "Qwen3-4B-Instruct-2507-Q4_K_M.gguf"),
  }, null, 2) + "\n");
  console.log(`prepared ${at("chat.json")} for the built-in dev network`);
}

/** The environment in which this gateway asks for answers that can be computed again. */
export const ENVIRONMENT = JSON.parse(readEnvironment(path.join(here, "environments", "llama.cpp-b11669-x86-64-avx2.json")));
/** The verifier that the operator chose with admin.mjs, or null. */
export function readVerifier(dir) {
  const file = path.join(dir, "verifier.json");
  return existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : null;
}

export function connection(dir) {
  const config = JSON.parse(readFileSync(path.join(dir, "chat.json"), "utf8"));
  const program = (name) => path.join(config.programs, name + (windows ? ".exe" : ""));
  const connect = (entry) => createCompute({
    ...config, environment: ENVIRONMENT, model: MODEL, executor: entry.executor, provider_url: entry.url, endpoint_file: entry.endpoint_file, client_key_file: entry.client_key_file,
    job_client: program("job_client"), timeout_secs: LIMITS.wallMs / 1000 + 60,
  });
  config.verifier_client = program("mbongo_verifier");
  return { config, program, connect, models: [MODEL] };
}
