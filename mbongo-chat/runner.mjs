#!/usr/bin/env node
// A `mbongo-runner:v1` runner: one short process per job, which asks a model server ALREADY RUNNING on this machine,
// through the OpenAI-style `POST /v1/chat/completions`. Any engine with that interface can stand behind it.
//
// usage, in a provider's runtimes[].command:
//   node runner.mjs <server URL, loopback only> <SHA-256 of the model file> [file holding the server's API key]
//
// The SHA-256 is what the OPERATOR says is served. Nothing here proves what the server loaded.
import fs from "node:fs";
import path from "node:path";
import { canonical } from "./canonical.mjs";

const CONTRACT = "mbongo-runner:v1";
const ROLES = ["system", "user", "assistant"];
const check = (condition, message) => { if (!condition) throw new Error(message); };

function readInput() {
  const all = fs.readFileSync(0);
  const end = all.indexOf(10);
  const [contract, digest, length] = all.subarray(0, end).toString("ascii").split(" ");
  const input = all.subarray(end + 1);
  check(contract === CONTRACT && /^[0-9a-f]{64}$/.test(digest) && Number(length) === input.length, "bad request frame");
  return JSON.parse(input.toString("utf8"));
}

async function main() {
  const [address, servedSha256, keyFile] = process.argv.slice(2);
  const server = new URL(address);
  check(server.protocol === "http:" && ["127.0.0.1", "[::1]"].includes(server.hostname), "the server must be on loopback");

  const job = JSON.parse(fs.readFileSync(path.join(process.env.MBONGO_JOB_DIR, "job.json"), "utf8"));
  const p = job.params;
  check(p.model_sha256 === servedSha256, "the job asks for another model file");
  const { messages, salt } = readInput();
  check(Array.isArray(messages) && messages.length > 0, "no messages");
  for (const m of messages) check(ROLES.includes(m.role) && typeof m.content === "string", "bad message");
  check(typeof salt === "string", "no salt");

  // One deadline for everything: the service kills this process at the same moment, and the server sees it leave.
  const signal = AbortSignal.timeout(job.limits.max_wall_ms);
  const headers = { connection: "close", "content-type": "application/json" };
  if (keyFile) headers.authorization = `Bearer ${fs.readFileSync(keyFile, "utf8").trim()}`;
  const call = async (route, body) => {
    const response = await fetch(new URL(route, server), {
      method: body ? "POST" : "GET", headers, body: body && JSON.stringify(body), redirect: "error", signal,
    });
    check(response.ok, `the server answered ${response.status}`);
    return response.json();
  };

  const models = await call("/v1/models");
  check(models.data?.some((m) => m.id === p.model), "the server does not list this model");
  const started = performance.now();
  const answer = await call("/v1/chat/completions", {
    model: p.model,
    messages: messages.map(({ role, content }) => ({ role, content })),
    temperature: p.temperature_milli / 1000,
    top_p: p.top_p_milli / 1000,
    seed: p.seed,
    max_tokens: p.max_tokens,
    stream: false,
    ...(p.response_schema && {
      response_format: { type: "json_schema", json_schema: { name: "output", strict: true, schema: JSON.parse(p.response_schema) } },
    }),
  });
  const { message, finish_reason: reason } = answer.choices?.[0] ?? {};
  check(typeof message?.content === "string", "the server returned no text");
  const count = (n) => (Number.isSafeInteger(n) && n >= 0 ? n : 0);

  // The part of the OpenAI shape that an application reads. The receipt covers all of it, the provider's timing included.
  const output = Buffer.from(canonical({
    choices: [{ finish_reason: String(reason), index: 0, message: { content: message.content, role: "assistant" } }],
    inference_ms: Math.round(performance.now() - started),
    salt, // so that a likely answer cannot be guessed from its hash on the chain
    usage: { completion_tokens: count(answer.usage?.completion_tokens), prompt_tokens: count(answer.usage?.prompt_tokens) },
  }), "utf8");
  fs.writeSync(1, `${CONTRACT} ok ${output.length}\n`);
  for (let sent = 0; sent < output.length;) sent += fs.writeSync(1, output, sent);
}

main().catch((error) => {
  console.error(error.message); // the service drops this: it is for a run by hand
  process.exitCode = 1;
});
