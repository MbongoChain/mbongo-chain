#!/usr/bin/env node
// Asks a question that the gateway cannot read, and checks the answer. This program runs on the CONSUMER's computer, from the
// consumer's own copy of this repository: it is never sent by the gateway, whose page reads every conversation.
//
//   node private.mjs <directory> account       makes this consumer's key, once, and prints its account
//   node private.mjs <directory> ask [--max-tokens <n>] [--temperature <t>] [--seed <n>] [--schema <file>] [--json]
//
// The question is read from standard input, not from an argument, which every account of the computer could read.
// <directory>/private.json says which gateway to go through, and WHICH PROVIDER AND VERIFIER TO TRUST. Take their two addresses
// from their operators, not from the gateway. docs/integration/PRIVATE_REQUESTS.md explains each line.
//
// With --json, the answer comes with its evidence: the question and the answer, which anyone with a verifier can check again.
//
// Exits 0 when the receipt verifies and the verifier computed the same answer, 4 when the verifier found ANOTHER answer, 5 when
// it gave no verdict, and 1 when there is no verified answer.
import { randomBytes, randomInt } from "node:crypto";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { parseArgs } from "node:util";

const { positionals: [directory, action], values } = parseArgs({
  allowPositionals: true,
  options: { "max-tokens": { type: "string", default: "256" }, temperature: { type: "string", default: "0.7" }, seed: { type: "string" }, schema: { type: "string" }, json: { type: "boolean" } },
});
const stop = (message, code = 1) => { console.error(`error: ${message}`); process.exit(code); };
const say = (message) => console.error(message);
if (!directory || !["account", "ask"].includes(action)) stop("usage: node private.mjs <directory> account | ask");
const dir = path.resolve(directory), keyFile = path.join(dir, "consumer.key"), file = path.join(dir, "private.json");
const windows = process.platform === "win32";

const FIELDS = ["chain_id", "executor", "gateway_key_file", "gateway_url", "genesis", "programs", "rest_url", "rpc_url", "verifier"];
function settings() {
  if (!existsSync(file)) stop(`${file} is missing: docs/integration/PRIVATE_REQUESTS.md shows one`);
  const s = JSON.parse(readFileSync(file, "utf8"));
  const other = [...FIELDS.filter((k) => !(k in s)), ...Object.keys(s).filter((k) => !FIELDS.includes(k))];
  if (other.length > 0) stop(`private.json: missing or unknown: ${other.join(", ")}`);
  for (const k of ["chain_id", "executor", "verifier"]) if (!/^0x[0-9a-f]{64}$/.test(s[k])) stop(`private.json: ${k} must be 0x and 64 lowercase hex characters`);
  if (s.executor === s.verifier) stop("private.json: a provider cannot verify itself");
  return s;
}
const program = (s, name) => path.resolve(dir, s.programs, name + (windows ? ".exe" : ""));

if (action === "account") {
  const s = settings();
  mkdirSync(dir, { recursive: true });
  if (!existsSync(keyFile)) writeFileSync(keyFile, randomBytes(32).toString("hex") + "\n", { mode: 0o600, flag: "wx" });
  console.log(execFileSync(program(s, "mbongo_verifier"), ["identity", "--key-file", keyFile], { encoding: "utf8" }).trim());
  process.exit(0);
}

const s = settings();
if (!existsSync(keyFile)) stop("no key yet: run `account` first, and have the account accepted");
const question = readFileSync(0, "utf8").trim();
if (!question) stop("the question is read from standard input, and there is none");
const { createCompute, recompute } = await import("./compute.mjs");
const { ENVIRONMENT, MODEL } = await import("./setup.mjs");
const { LIMITS } = await import("./job.mjs");
const number = (name, text, low, high, whole) => {
  const n = Number(text);
  if (!(n >= low && n <= high) || (whole && !Number.isInteger(n))) stop(`--${name} must be between ${low} and ${high}`);
  return n;
};
const config = {
  ...s, genesis: s.genesis && path.resolve(dir, s.genesis), environment: ENVIRONMENT, model: MODEL, explorer_url: null, timeout_secs: LIMITS.wallMs / 1000 + 60,
  gateway: { url: s.gateway_url, key_file: path.resolve(dir, s.gateway_key_file) },
  client_key_file: keyFile, job_client: program(s, "job_client"), verifier_client: program(s, "mbongo_verifier"),
};
const request = {
  messages: [{ role: "user", content: question }],
  maxTokens: number("max-tokens", values["max-tokens"], 1, LIMITS.maxTokens, true),
  temperatureMilli: Math.round(number("temperature", values.temperature, 0, 2) * 1000), topPMilli: 800,
  seed: values.seed === undefined ? randomInt(2 ** 32 - 1) : number("seed", values.seed, 0, 2 ** 32 - 1, true),
  ...(values.schema && { responseSchema: JSON.stringify(JSON.parse(readFileSync(values.schema, "utf8"))) }),
};
let answer;
try {
  answer = await createCompute(config).infer(request, (st) => say(`… ${st.status}`));
} catch (error) { stop(error.message); }
const { replay, checks, receipt, task_id } = answer.mbongo;
say(`receipt in block ${receipt.height}: ${checks.length} checks passed`);
let verdict = { outcome: "UNAVAILABLE", reasons: ["ANSWER_NOT_REPLAYABLE"], signed: null };
if (replay) {
  say("… computing it again, with the verifier");
  try { verdict = await recompute(config, { address: s.verifier, client_key_file: keyFile }, replay); } catch (error) { verdict = { ...verdict, reasons: [error.message] }; }
}
say(`independent verification: ${verdict.outcome}${verdict.reasons.length ? ` (${verdict.reasons.join(", ")})` : ""}`);
if (values.json) {
  console.log(JSON.stringify({ content: answer.content, finish_reason: answer.finishReason, usage: answer.usage, task_id, receipt_height: receipt.height, checks, verification: { outcome: verdict.outcome, reasons: verdict.reasons, signed: verdict.signed }, evidence: replay }));
} else console.log(answer.content);
process.exitCode = verdict.outcome === "REPRODUCED" ? 0 : verdict.outcome === "MISMATCH" ? 4 : 5;
