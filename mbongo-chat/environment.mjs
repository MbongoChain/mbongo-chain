#!/usr/bin/env node
// Measures an engine's directory, as crates/mbongo-compute/src/replay/environment.rs does, and compares it with the
// environment that answers can be computed again in: `environments/llama.cpp-b11669-x86-64-avx2.json`.
//
//   node environment.mjs digest <engine dir>                                prints the digest of its files
//   node environment.mjs check <environment file> <engine dir> <model SHA-256>   exits 0 if they are the same
import { createHash } from "node:crypto";
import { readFileSync, readdirSync, statSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { canonical } from "./canonical.mjs";

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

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
  return sha256(canonical(names.map((name) => ({ name, sha256: sha256(readFileSync(path.join(dir, name))) }))));
}

/** The canonical text of an environment file. */
export const readEnvironment = (file) => canonical(JSON.parse(readFileSync(file, "utf8")));

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [, , action, ...args] = process.argv;
  if (action === "digest" && args.length === 1) console.log(filesDigest(args[0]));
  else if (action === "check" && args.length === 3) {
    const { engine, model } = JSON.parse(readEnvironment(args[0]));
    const other = filesDigest(args[1]) !== engine.files_sha256 ? "the engine's files" : model.sha256 !== args[2] ? "the model" : null;
    if (other) { console.error(`another environment: ${other}`); process.exitCode = 1; }
  } else { console.error("usage: environment.mjs digest <engine dir> | check <environment file> <engine dir> <model SHA-256>"); process.exitCode = 2; }
}
