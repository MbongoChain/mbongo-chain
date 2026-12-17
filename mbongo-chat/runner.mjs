#!/usr/bin/env node
// A `mbongo-runner:v1` runner: one short process per job, which asks a model server ALREADY RUNNING on this machine,
// through the OpenAI-style `POST /v1/chat/completions`. Any engine with that interface can stand behind it.
//
// usage, in a provider's runtimes[].command:
//   node runner.mjs <server> <SHA-256 of the model file> [file holding the server's API key] [--environment <file>]
//
// <server> is `inherited`: the connection the provider left open, in MBONGO_MODEL_FD. A contained runner has no other.
// Or it is a URL on loopback, for a local test without isolation.
//
// With --environment, it runs only the jobs that ask for exactly that environment, adds to a request what that environment says
// and nothing else, and its output holds nothing that a second run would change. Without it, it refuses them.
// The environment names this program by its hash: environment.mjs says what to do after a change here.
//
// The SHA-256 and the environment are what the OPERATOR says is served. Nothing here proves what the server loaded.
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import path from "node:path";
import { parseArgs } from "node:util";
import { canonical } from "./canonical.mjs";
import { LIKELIEST, PROBABILITIES, probabilityDigest } from "./probabilities.mjs";

const CONTRACT = "mbongo-runner:v1";
const ROLES = ["system", "user", "assistant"];
/**
 * What one engine needs beside the common request, once it says who it is: `owned_by`, in its list of models. Another engine
 * may refuse these fields, or read them otherwise, so it gets the common request alone. An environment says this by itself.
 *
 * llama.cpp: given a schema, it also lets the model write a <think> block before the JSON, if the chat template knows one.
 * That block is returned apart from the text, which could then be empty. Only "none" forbids it: switching thinking off does not.
 */
const WITH_SCHEMA = { llamacpp: { reasoning_format: "none" } };
const check = (condition, message) => { if (!condition) throw new Error(message); };
const SAMPLING = [
  "top_k", "min_p_milli", "typical_p_milli", "repeat_penalty_milli", "repeat_last_n", "presence_penalty_milli", "frequency_penalty_milli",
  "dry_multiplier_milli", "xtc_probability_milli", "mirostat",
];
/** The job's own sampling settings, all of them: one left out would be the server's choice. */
function settings({ samplers, ...rest }) {
  check(Array.isArray(samplers) && samplers.every((s) => typeof s === "string"), "no samplers");
  check(Object.keys(rest).sort().join() === [...SAMPLING].sort().join() && Object.values(rest).every(Number.isSafeInteger), "other sampling settings");
  return { samplers, ...Object.fromEntries(Object.entries(rest).map(([k, v]) => (k.endsWith("_milli") ? [k.slice(0, -6), v / 1000] : [k, v]))) };
}
const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** How to reach the server, as options of node:http. */
function reach(server) {
  if (server === "inherited") {
    const fd = Number(process.env.MBONGO_MODEL_FD);
    check(Number.isInteger(fd) && fd > 2, "no connection was left open");
    // One connection, used for every request: no other can be opened.
    const agent = new http.Agent({ keepAlive: true, maxSockets: 1 });
    const socket = new net.Socket({ fd });
    agent.createConnection = () => socket;
    return { agent, close: () => agent.destroy() };
  }
  const { protocol, hostname, port } = new URL(server);
  check(protocol === "http:" && ["127.0.0.1", "[::1]"].includes(hostname), "the server must be on loopback");
  return { host: hostname.replace(/[[\]]/g, ""), port, agent: false, close: () => {} };
}

function readInput() {
  const all = fs.readFileSync(0);
  const end = all.indexOf(10);
  const [contract, digest, length] = all.subarray(0, end).toString("ascii").split(" ");
  const input = all.subarray(end + 1);
  check(contract === CONTRACT && /^[0-9a-f]{64}$/.test(digest) && Number(length) === input.length, "bad request frame");
  return { digest, input };
}

async function main() {
  const { positionals: [server, servedSha256, keyFile], values } = parseArgs({ allowPositionals: true, options: { environment: { type: "string" } } });
  const { close, ...connection } = reach(server);

  const job = JSON.parse(fs.readFileSync(path.join(process.env.MBONGO_JOB_DIR, "job.json"), "utf8"));
  const p = job.params;
  check(p.model_sha256 === servedSha256, "the job asks for another model file");
  const pinned = values.environment !== undefined;
  check(pinned === (p.environment !== undefined), "the job and this runner do not agree on an environment");
  if (pinned) check(canonical(p.environment) === canonical(JSON.parse(fs.readFileSync(values.environment, "utf8"))), "the job asks for another environment");
  const declared = pinned ? p.environment.probabilities : undefined;
  check(declared === undefined || declared === PROBABILITIES, "the environment declares another format of probabilities");
  const { digest, input } = readInput();
  const { messages, salt } = JSON.parse(input.toString("utf8"));
  check(Array.isArray(messages) && messages.length > 0, "no messages");
  for (const m of messages) check(ROLES.includes(m.role) && typeof m.content === "string", "bad message");
  check(typeof salt === "string", "no salt");

  // One deadline for everything: the service kills this process at the same moment, and the server sees it leave.
  const signal = AbortSignal.timeout(job.limits.max_wall_ms);
  const headers = { "content-type": "application/json" };
  if (keyFile) headers.authorization = `Bearer ${fs.readFileSync(keyFile, "utf8").trim()}`;
  const send = (route, body) => new Promise((resolve, reject) => {
    const request = http.request({ ...connection, path: route, method: body ? "POST" : "GET", headers, signal }, (response) => {
      const chunks = [];
      response.on("data", (chunk) => chunks.push(chunk));
      response.on("error", reject);
      response.on("end", () => resolve({ status: response.statusCode, text: Buffer.concat(chunks).toString("utf8") }));
    });
    request.on("error", reject);
    request.end(body && JSON.stringify(body));
  });
  const call = async (route, body) => {
    let response = await send(route, body);
    // A server that is loading its model says so.
    while (response.status === 503) {
      await pause(500);
      response = await send(route, body);
    }
    check(response.status === 200, `the server answered ${response.status}`);
    return JSON.parse(response.text);
  };

  const models = await call("/v1/models");
  const served = models.data?.find((m) => m.id === p.model);
  check(served, "the server does not list this model");
  const owner = served.owned_by;
  const withSchema = pinned ? p.environment.request.with_schema : Object.hasOwn(WITH_SCHEMA, owner) ? WITH_SCHEMA[owner] : {};
  const started = performance.now();
  const answer = await call("/v1/chat/completions", {
    model: p.model,
    messages: messages.map(({ role, content }) => ({ role, content })),
    temperature: p.temperature_milli / 1000,
    top_p: p.top_p_milli / 1000,
    seed: p.seed,
    max_tokens: p.max_tokens,
    stream: false,
    ...(pinned && settings(p.sampling)),
    ...(declared && { logprobs: true, top_logprobs: LIKELIEST }),
    ...(p.response_schema && {
      ...withSchema,
      response_format: { type: "json_schema", json_schema: { name: "output", strict: true, schema: JSON.parse(p.response_schema) } },
    }),
  });
  close();
  const choice = answer.choices?.[0] ?? {};
  const { message, finish_reason: reason } = choice;
  check(typeof message?.content === "string", "the server returned no text");
  const count = (n) => (Number.isSafeInteger(n) && n >= 0 ? n : 0);

  // The part of the OpenAI shape that an application reads. The receipt covers all of it.
  const output = Buffer.from(canonical({
    choices: [{ finish_reason: String(reason), index: 0, message: { content: message.content, role: "assistant" } }],
    ...(!pinned && { inference_ms: Math.round(performance.now() - started) }),
    ...(declared && { probabilities: { format: declared, sha256: probabilityDigest({ job: digest, input, text: message.content, tokens: choice.logprobs?.content }) } }),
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
