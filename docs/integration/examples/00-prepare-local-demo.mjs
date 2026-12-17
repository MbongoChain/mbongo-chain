// Writes what a local demonstration needs into a new directory: test keys, one small job, and a provider configuration.
// For the built-in dev network (`mbongo-node --dev`) only. Nothing here is fit for another network.
//
// usage: node 00-prepare-local-demo.mjs <new directory>
import { randomBytes } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const target = process.argv[2];
if (!target || existsSync(target)) {
  console.error(target ? `${target} already exists: choose a new directory` : "usage: node 00-prepare-local-demo.mjs <new directory>");
  process.exit(2);
}
const repository = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");
const dir = path.resolve(target);
const at = (name) => path.join(dir, name);
for (const name of ["state", "artifacts", "work"]) mkdirSync(at(name), { recursive: true });

// The dev network's funded account. Its key is PUBLIC: everyone can sign as it.
writeFileSync(at("client.key"), "aa".repeat(32) + "\n", { mode: 0o600 });
for (const name of ["executor.key", "state.key"]) writeFileSync(at(name), randomBytes(32).toString("hex") + "\n", { mode: 0o600 });

// The job: a list of numbers in, their count and sum out. The spec is canonical JSON, from the shared vectors.
const vectors = JSON.parse(readFileSync(path.join(repository, "test-vectors/job/job-contract-v1.json"), "utf8"));
writeFileSync(at("job.json"), vectors.specs.find((spec) => spec.name === "fixture-sum").canonical);
writeFileSync(at("input.json"), "[1,2,39]");

// Who this provider accepts: the account above, and nobody else.
writeFileSync(at("consumers.json"), JSON.stringify({
  consumers: [{ name: "demo", account: "0xe734ea6c2b6257de72355e472aa05a4c487e6b463c029ed306df2f01b5636b58" }],
}, null, 2) + "\n");

writeFileSync(at("provider.json"), JSON.stringify({
  bind: "127.0.0.1:8760",
  rpc_url: process.env.MBONGO_RPC_URL ?? "http://127.0.0.1:9944/rpc",
  rest_url: process.env.MBONGO_REST_URL ?? "http://127.0.0.1:8080",
  executor_key_file: at("executor.key"),
  state_dir: at("state"),
  state_key_file: at("state.key"),
  artifact_dir: at("artifacts"),
  work_dir: at("work"),
  isolation: { mode: "none" }, // isolates nothing: for a local test only
  consumers_file: at("consumers.json"),
  runtimes: [{
    family: "test-fixture",
    revision: "1",
    accelerator_class: "cpu",
    binary_sha256: null,
    command: [process.execPath, path.join(repository, "scripts/fixtures/mbongo-runner-fixture.mjs")],
    pass_env: process.platform === "win32" ? ["SystemRoot"] : [], // the runner starts with an empty environment
  }],
}, null, 2) + "\n");
console.log(`ready: ${dir}`);
