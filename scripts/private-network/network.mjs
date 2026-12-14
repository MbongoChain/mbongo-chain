#!/usr/bin/env node
// Private network: make a new private test network. TEST KEYS ONLY: no real value, ever.
//
// Writes, into the output directory:
//   genesis.json      canonical mbongo-genesis:v1 (RFC 0006 §1), one line
//   chain-id.txt      BLAKE3("mbongo:chain-id:v1" || genesis.json), hex
//   authority.key     the producer's 32-byte Ed25519 seed, 64 hex characters (chmod 600, producer only)
//   accounts.json     the funded test accounts: name, seed, address
//
// Funded at genesis: N transfer accounts, plus the compute client and executor
// that the `compute_flows` test signs with (seeds 0x64.. and 0x65..; public).
//
// usage: node network.mjs <sdk-dir> <out-dir> <network-name> [accounts=4]
//   <sdk-dir> is sdk/typescript of the integrated commit, after `npm ci`.
import { mkdirSync, writeFileSync, chmodSync, existsSync } from "node:fs";
import { randomBytes } from "node:crypto";
import path from "node:path";
import { pathToFileURL } from "node:url";

const [sdkDir, outDir, name, countArg] = process.argv.slice(2);
if (!sdkDir || !outDir || !name) {
  console.error("usage: node network.mjs <sdk-dir> <out-dir> <network-name> [accounts=4]");
  process.exit(2);
}
if (!/^[a-z0-9-]{1,64}$/.test(name)) throw new Error("name: 1 to 64 characters from [a-z0-9-]");
if (existsSync(path.join(outDir, "genesis.json"))) throw new Error(`${outDir} already holds a genesis.json`);
const mod = (p) => import(pathToFileURL(path.join(sdkDir, "node_modules", p)).href);
const { ed25519 } = await mod("@noble/curves/ed25519.js");
const { blake3 } = await mod("@noble/hashes/blake3.js");
const hex = (b) => Buffer.from(b).toString("hex");
const pub = (seed) => hex(ed25519.getPublicKey(seed));

const count = Number(countArg ?? 4);
const accounts = [];
for (let i = 0; i < count; i++) {
  const seed = randomBytes(32);
  accounts.push({ name: `account-${i}`, seed: hex(seed), address: pub(seed) });
}
for (const [label, byte] of [["compute-client", 0x64], ["compute-executor", 0x65]]) {
  const seed = new Uint8Array(32).fill(byte);
  accounts.push({ name: label, seed: hex(seed), address: pub(seed) });
}
const authoritySeed = randomBytes(32);
const sorted = [...accounts].sort((a, b) => (a.address < b.address ? -1 : 1));
const allocations = sorted.map((a) => `{"address":"${a.address}","amount":"100000000"}`).join(",");
const timestamp = Math.floor(Date.now() / 1000);
const genesis =
  `{"allocations":[${allocations}],"authorities":["${pub(authoritySeed)}"],` +
  `"name":"${name}","schema":"mbongo-genesis:v1","timestamp":${timestamp}}`;
const domain = Buffer.from("mbongo:chain-id:v1", "ascii");
const chainId = hex(blake3(Buffer.concat([domain, Buffer.from(genesis, "utf8")])));

mkdirSync(outDir, { recursive: true });
writeFileSync(path.join(outDir, "genesis.json"), genesis);
writeFileSync(path.join(outDir, "chain-id.txt"), chainId + "\n");
writeFileSync(path.join(outDir, "authority.key"), hex(authoritySeed) + "\n", { mode: 0o600 });
try { chmodSync(path.join(outDir, "authority.key"), 0o600); } catch {}
writeFileSync(path.join(outDir, "accounts.json"), JSON.stringify(accounts, null, 2) + "\n", { mode: 0o600 });
console.log(`genesis.json written: ${accounts.length} funded accounts, authority ${pub(authoritySeed)}`);
console.log(`chain_id ${chainId}: every node must print this one at start`);
