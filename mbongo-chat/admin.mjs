// The gateway operator's commands: who may use it, and which providers it uses. They take effect without a restart.
//
//   node admin.mjs <directory> user list | user remove <name>
//   node admin.mjs <directory> user add <name> [--per-day <n>] [--waiting <n>] [--providers <name,name>]
//   node admin.mjs <directory> provider list | provider remove <name>
//   node admin.mjs <directory> provider add <name> <executor> <url on this computer, or endpoint file> <client key file>
//   node admin.mjs <directory> provider measure <name>
//
// `provider add` checks the provider's signed declaration, then runs three real jobs on it. It is not added if one fails.
import { existsSync, mkdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { parseArgs } from "node:util";
import { connection } from "./setup.mjs";
import { measure, registry } from "./providers.mjs";
import { createUsers } from "./users.mjs";

const { positionals, values } = parseArgs({ allowPositionals: true, options: { "per-day": { type: "string" }, waiting: { type: "string" }, providers: { type: "string" } } });
const [directory, what, action, name, ...rest] = positionals;
const stop = (message) => { console.error(`error: ${message}`); process.exit(1); };
if (!directory || !existsSync(path.join(directory, "chat.json"))) stop("name the directory that start.mjs prepared");
const dir = path.resolve(directory);
const whole = (option) => {
  const n = Number(values[option]);
  if (!Number.isInteger(n) || n < 1) stop(`--${option} must be a whole number above 0`);
  return n;
};
const printed = (m) => `answers in ${(m["commercial.latency_ms"] / 1000).toFixed(1)} s (measured here), ${m.receipts_verified} receipts verified, ${m.expected_answers} of ${m.jobs.length} expected answers`;

async function checked(entry) {
  const { config, models, connect } = connection(dir);
  mkdirSync(path.join(dir, "requests"), { recursive: true });
  const compute = connect(entry);
  if (!(await compute.node.status()).ready) stop(`the node at ${config.rpc_url} is not ready, or is on another network`);
  const told = await compute.declaration(models);
  if (!told) stop("the provider does not answer, or its declaration is not signed by this executor");
  if (told.refused) stop(`the provider refuses this account: ${told.refused}. Its operator must allow it`);
  if (!told.eligible) stop(`the provider cannot serve a model of this gateway now: ${told.reasons.join(", ")}`);
  const claims = told.declaration.claims;
  const model = models.find((m) => claims["x.mbongo.models"].includes(`${m.id}@${m.sha256}`));
  console.log(`declared, under its signature: ${model.id}, isolation ${claims["x.mbongo.isolation"]}, network for jobs ${claims["egress.mode"]}`);
  console.log("running three jobs…");
  const measured = await measure(compute, model);
  for (const j of measured.jobs) console.log(`  ${j.name}: ${(j.duration_ms / 1000).toFixed(1)} s, receipt in block ${j.receipt_height}, ${j.expected_answer ? "expected answer" : "ANOTHER ANSWER THAN EXPECTED"}`);
  return { ...entry, measured };
}

const users = createUsers(dir), providers = registry(dir);
try {
  if (what === "user" && action === "add") {
    const limits = {};
    if (values["per-day"]) limits.requests_per_day = whole("per-day");
    if (values.waiting) limits.max_waiting = whole("waiting");
    if (values.providers) {
      limits.providers = values.providers.split(",");
      const unknown = limits.providers.find((p) => !providers.list().some((e) => e.name === p));
      if (unknown) stop(`no provider is named ${unknown}`);
    }
    const key = users.add(name, limits);
    console.log(`key of ${name}, shown once:\n${key}`);
  } else if (what === "user" && action === "remove") {
    users.remove(name);
    console.log(`${name} can no longer use the gateway`);
  } else if (what === "user" && action === "list") {
    for (const u of users.list()) console.log([u.name, `${u.requests_per_day ?? "default"} a day`, u.providers ? `providers: ${u.providers.join(", ")}` : "any provider"].join("  "));
  } else if (what === "provider" && action === "add") {
    const [executor, where, keyFile] = rest;
    if (!/^[\p{L}\p{N}._ -]{1,40}$/u.test(name ?? "") || name === "auto") stop("the name may hold letters, digits, dots, dashes and spaces");
    if (providers.list().some((e) => e.name === name)) stop(`${name} exists already: remove it first`);
    if (!/^0x[0-9a-f]{64}$/.test(executor ?? "")) stop("the executor must be 0x and 64 lowercase hex characters");
    if (!keyFile || !existsSync(keyFile)) stop("name the file that holds this gateway's key for this provider");
    const key = readFileSync(keyFile, "utf8").trim();
    const shared = providers.list().find((e) => readFileSync(e.client_key_file, "utf8").trim() === key);
    if (shared) stop(`${shared.name} uses this account already: each provider needs one of its own, because an account signs one task at a time`);
    const entry = { name, executor, ...(where.startsWith("http://") ? { url: where } : { endpoint_file: path.resolve(where) }), client_key_file: path.resolve(keyFile), added_at: Math.floor(Date.now() / 1000) };
    const added = await checked(entry);
    providers.save([...providers.list(), added]);
    console.log(`${name} is added: ${printed(added.measured)}`);
  } else if (what === "provider" && action === "measure") {
    const entry = providers.list().find((e) => e.name === name) ?? stop(`no provider is named ${name}`);
    const again = await checked(entry);
    providers.save(providers.list().map((e) => (e.name === name ? again : e)));
    console.log(`${name}: ${printed(again.measured)}`);
  } else if (what === "provider" && action === "remove") {
    if (!providers.list().some((e) => e.name === name)) stop(`no provider is named ${name}`);
    providers.save(providers.list().filter((e) => e.name !== name));
    console.log(`${name} gets no new request`);
  } else if (what === "provider" && action === "list") {
    for (const e of providers.list()) console.log([e.name, e.executor, e.measured ? printed(e.measured) : "not measured"].join("  "));
  } else stop("user add|remove|list, or provider add|measure|remove|list: see the top of admin.mjs");
} catch (error) { stop(error.message); }
