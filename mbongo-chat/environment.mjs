#!/usr/bin/env node
// Measures an engine's directory and a runner, as crates/mbongo-compute/src/replay/environment.rs does, and compares them with
// the environment that answers can be computed again in: `environments/llama.cpp-b11669-x86-64-avx2.json`.
//
//   node environment.mjs digest <engine dir>           prints the digest of its files
//   node environment.mjs runner <dir of runner.mjs>    prints the digest of that runner. A change to the runner is another
//                                                      environment: this digest goes in it, and in test-vectors/job/
//   node environment.mjs check <environment file> <engine dir> <model SHA-256> <dir of runner.mjs>   exits 0 if they are the same
import { createHash } from "node:crypto";
import { readFileSync, readdirSync, statSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { canonical } from "./canonical.mjs";

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

/** The files of runner.mjs: itself, and what it imports. */
export const RUNNER_FILES = ["canonical.mjs", "probabilities.mjs", "runner.mjs"];

const listDigest = (dir, names) => sha256(canonical(names.map((name) => ({ name, sha256: sha256(readFileSync(path.join(dir, name))) }))));

/** The digest of the runner in this directory, whatever else is there. */
export const runnerDigest = (dir) => listDigest(dir, RUNNER_FILES);

/** SHA-256 of the canonical list of every file, by name, with its own SHA-256. A link counts as what it points to. */
export function filesDigest(dir) {
  const names = [];
  const walk = (at) => {
    for (const name of readdirSync(path.join(dir, at))) {
      const file = at ? `${at}/${name}` : name;
      if (statSync(path.join(dir, file)).isDirectory()) walk(file); else names.push(file);
    }
  };
  walk("");
  if (names.length === 0) throw new Error("no file");
  names.sort((a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b)));
  return listDigest(dir, names);
}

/** The canonical text of an environment file. */
export const readEnvironment = (file) => canonical(JSON.parse(readFileSync(file, "utf8")));

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [, , action, ...args] = process.argv;
  if (action === "digest" && args.length === 1) console.log(filesDigest(args[0]));
  else if (action === "runner" && args.length === 1) console.log(runnerDigest(args[0]));
  else if (action === "check" && args.length === 4) {
    const { engine, model, runner } = JSON.parse(readEnvironment(args[0]));
    const other = filesDigest(args[1]) !== engine.files_sha256 ? "the engine's files" : model.sha256 !== args[2] ? "the model"
      : runnerDigest(args[3]) !== runner.files_sha256 ? "the runner's files" : null;
    if (other) { console.error(`another environment: ${other}`); process.exitCode = 1; }
  } else { console.error("usage: environment.mjs digest <engine dir> | runner <dir> | check <environment file> <engine dir> <model SHA-256> <dir of runner.mjs>"); process.exitCode = 2; }
}
