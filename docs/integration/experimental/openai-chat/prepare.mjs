// EXPERIMENTAL. Adds two inference jobs, and the runner that serves them, to a directory made by 00-prepare-local-demo.mjs.
// usage: node prepare.mjs <demo directory> <model file> [server URL, http://127.0.0.1:9931 by default]
import { createHash } from "node:crypto";
import { createReadStream, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { canonical } from "./canonical.mjs";

const [target, modelFile, server = "http://127.0.0.1:9931"] = process.argv.slice(2);
if (!target || !modelFile) {
  console.error("usage: node prepare.mjs <demo directory> <model file> [server URL]");
  process.exit(2);
}
const at = (name) => path.join(path.resolve(target), name);

// The operator's own check of the file. It is repeated nowhere, and says nothing about what the server loads.
const hash = createHash("sha256");
for await (const chunk of createReadStream(modelFile)) hash.update(chunk);
const modelSha256 = hash.digest("hex");

const runtime = { accelerator_class: "cpu", family: "openai-chat-completions", revision: "experimental-1" };
const job = (workload, params) => canonical({
  workload,
  runtime,
  artifacts: [], // not the model: the service would read it into memory and copy it for every job
  input: { type: "canonical-json", max_bytes: 16384 },
  output: { type: "canonical-json", max_bytes: 16384 },
  limits: { max_wall_ms: 120000, max_memory_mib: 256 }, // of the runner, not of the server
  determinism: "NON_DETERMINISTIC",
  confidentiality: ["PUBLIC"],
  params: { model: "qwen3-4b-instruct-2507-q4_k_m", model_sha256: modelSha256, temperature_milli: 0, top_p_milli: 1000, seed: 42, max_tokens: 200, ...params },
});
writeFileSync(at("chat-job.json"), job("experimental-chat", {}));
writeFileSync(at("chat-input.json"), canonical({ messages: [
  { role: "system", content: "You are a concise assistant. Answer in at most two sentences." },
  { role: "user", content: "My imaginary robot is called Zibo. Why might a robot need a name?" },
  { role: "assistant", content: "A name makes a robot easier to identify and to talk about." },
  { role: "user", content: "What is my robot called, and can you suggest one task for it?" },
] }));

// A string, because canonical JSON has no `false`.
const schema = JSON.stringify({
  type: "object",
  properties: {
    city: { type: "string" },
    temperature_celsius: { type: "integer", minimum: 0, maximum: 60 },
    conditions: { type: "array", items: { type: "string" }, maxItems: 4 },
  },
  required: ["city", "temperature_celsius", "conditions"],
  additionalProperties: false,
});
writeFileSync(at("structured-job.json"), job("experimental-structured", { response_schema: schema }));
writeFileSync(at("structured-input.json"), canonical({ messages: [
  { role: "user", content: "Extract the facts: In the fictional city of Port Fictiva it is 21 degrees Celsius, sunny and windy." },
] }));

const provider = JSON.parse(readFileSync(at("provider.json"), "utf8"));
provider.runtimes = provider.runtimes.filter((r) => r.family !== runtime.family);
provider.runtimes.push({
  ...runtime,
  binary_sha256: null, // it would pin Node.js, not the inference server
  command: [process.execPath, fileURLToPath(new URL("runner.mjs", import.meta.url)), server, modelSha256],
  pass_env: process.platform === "win32" ? ["SystemRoot"] : [],
});
writeFileSync(at("provider.json"), JSON.stringify(provider, null, 2) + "\n");
console.log(`model file SHA-256: ${modelSha256}`);
