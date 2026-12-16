#!/usr/bin/env node
// EXPERIMENTAL. A `mbongo-runner:v1` runner that asks an inference server ALREADY RUNNING on this machine, through the
// OpenAI-style `POST /v1/chat/completions`. For a local test only, with synthetic data. See README.md.
//
// usage, in a provider's runtimes[].command: node runner.mjs <server URL, loopback only> <SHA-256 of the model file>
//
// The second argument is what the OPERATOR says is served. Nothing here proves what the server loaded.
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
  return input;
}

async function main() {
  const [address, servedSha256] = process.argv.slice(2);
  const server = new URL(address);
  check(server.protocol === "http:" && ["127.0.0.1", "[::1]"].includes(server.hostname), "the server must be on loopback");

  const job = JSON.parse(fs.readFileSync(path.join(process.env.MBONGO_JOB_DIR, "job.json"), "utf8"));
  const p = job.params;
  check(p.model_sha256 === servedSha256, "the job asks for another model file");
  const { messages } = JSON.parse(readInput().toString("utf8"));
  check(Array.isArray(messages) && messages.length > 0, "no messages");
  for (const m of messages) check(ROLES.includes(m.role) && typeof m.content === "string", "bad message");

  // One deadline for everything: the service kills this process at the same moment, and says nothing to the server.
  const signal = AbortSignal.timeout(job.limits.max_wall_ms);
  const call = async (route, body) => {
    const response = await fetch(new URL(route, server), {
      method: body ? "POST" : "GET",
      headers: { connection: "close", "content-type": "application/json" },
      body: body && JSON.stringify(body),
      redirect: "error",
      signal,
    });
    check(response.ok, `the server answered ${response.status}`);
    return response.json();
  };

  const models = await call("/v1/models");
  check(models.data?.some((m) => m.id === p.model), "the server does not list this model");
  const schema = p.response_schema && JSON.parse(p.response_schema);
  const answer = await call("/v1/chat/completions", {
    model: p.model,
    messages: messages.map(({ role, content }) => ({ role, content })),
    temperature: p.temperature_milli / 1000,
    top_p: p.top_p_milli / 1000,
    seed: p.seed,
    max_tokens: p.max_tokens,
    stream: false,
    ...(schema && { response_format: { type: "json_schema", json_schema: { name: "output", strict: true, schema } } }),
  });
  const { message, finish_reason: reason } = answer.choices?.[0] ?? {};
  check(typeof message?.content === "string", "the server returned no text");

  let output;
  if (schema) {
    // The document itself, rewritten in canonical form. The CLIENT checks it against the schema: the network does not.
    check(reason === "stop", "the document is incomplete");
    output = canonical(JSON.parse(message.content));
  } else {
    // The part of the OpenAI shape that an application reads.
    output = canonical({ choices: [{ finish_reason: String(reason), index: 0, message: { content: message.content, role: "assistant" } }] });
  }
  const bytes = Buffer.from(output, "utf8");
  fs.writeSync(1, `${CONTRACT} ok ${bytes.length}\n`);
  for (let sent = 0; sent < bytes.length;) sent += fs.writeSync(1, bytes, sent);
}

main().catch((error) => {
  console.error(error.message); // the service drops this: it is for a run by hand
  process.exitCode = 1;
});
