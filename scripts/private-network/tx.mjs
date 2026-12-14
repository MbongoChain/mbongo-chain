#!/usr/bin/env node
// Private network: send real transfers through one node, and follow each one to inclusion
// on every node named. TEST ACCOUNTS ONLY (from network.mjs).
//
// usage: node tx.mjs <sdk-dir> <network-dir> <submit-rpc-url> <count> <rest-url>...
//   <sdk-dir>      sdk/typescript of the integrated commit, after `npm ci && npm run build`
//   <network-dir>  holds genesis.json and accounts.json
//   <submit-rpc-url>  a follower's RPC, e.g. http://127.0.0.1:9945/rpc (on that follower's machine)
//   <rest-url>...  the REST base of every node to check, e.g. http://127.0.0.1:8081
//
// Prints one line per transaction and a summary; exit 0 only if every
// transaction is `included` on every node within the wait.
import { readFileSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const [sdkDir, netDir, rpcUrl, countArg, ...restUrls] = process.argv.slice(2);
if (!sdkDir || !netDir || !rpcUrl || !countArg || restUrls.length === 0) {
  console.error("usage: node tx.mjs <sdk-dir> <network-dir> <submit-rpc-url> <count> <rest-url>...");
  process.exit(2);
}
const imp = (p) => import(pathToFileURL(path.join(sdkDir, p)).href);
const { ed25519 } = await imp("node_modules/@noble/curves/ed25519.js");
const { blake3 } = await imp("node_modules/@noble/hashes/blake3.js");
// The encoder is internal to the package; the built module exports it.
const { encodeTransaction, transactionHash } = await imp("dist/transaction.js");
const { transactionSigningPayload } = await imp("dist/signing.js");
const { MbongoClient } = await imp("dist/client.js");

const hex = (b) => Buffer.from(b).toString("hex");
const genesis = readFileSync(path.join(netDir, "genesis.json"));
const chainId = blake3(Buffer.concat([Buffer.from("mbongo:chain-id:v1", "ascii"), genesis]));
const accounts = JSON.parse(readFileSync(path.join(netDir, "accounts.json"), "utf8"))
  .filter((a) => a.name.startsWith("account-"));
if (accounts.length < 2) throw new Error("need at least two transfer accounts");
const [from, to] = accounts;
const seed = Buffer.from(from.seed, "hex");
const client = new MbongoClient(rpcUrl);
const count = Number(countArg);
const startNonce = BigInt(process.env.MBONGO_START_NONCE ?? "0");

const sent = [];
for (let i = 0; i < count; i++) {
  const tx = {
    tx_type: "Transfer",
    sender: "0x" + from.address,
    receiver: "0x" + to.address,
    amount: 1n,
    nonce: startNonce + BigInt(i),
    payload: "None",
    signature: "0x" + "00".repeat(64),
  };
  const encoded = encodeTransaction(tx);
  const fields = encoded.slice(0, encoded.length - 64);
  tx.signature = "0x" + hex(ed25519.sign(transactionSigningPayload(fields, chainId), seed));
  const local = "0x" + hex(transactionHash(tx));
  const t0 = Date.now();
  try {
    const answered = await client.submitTransaction(tx);
    if (answered !== local) throw new Error(`node returned ${answered}, expected ${local}`);
    sent.push({ hash: local, t0 });
    console.log(`TX submitted nonce=${tx.nonce} hash=${local}`);
  } catch (e) {
    console.log(`TX refused nonce=${tx.nonce} hash=${local} ${e?.name ?? ""}: ${e?.message ?? e}`);
    process.exitCode = 1;
  }
}

const deadline = Date.now() + Number(process.env.MBONGO_WAIT_SECS ?? "120") * 1000;
let missing = 0;
for (const { hash, t0 } of sent) {
  for (const base of restUrls) {
    let status = "unknown";
    while (Date.now() < deadline) {
      try {
        const r = await fetch(`${base.replace(/\/$/, "")}/transactions/${hash}/status`);
        status = (await r.json()).status ?? `http ${r.status}`;
      } catch (e) {
        status = `unreachable: ${e?.message ?? e}`;
      }
      if (status === "included") break;
      await new Promise((r) => setTimeout(r, 500));
    }
    const ok = status === "included";
    if (!ok) missing++;
    console.log(`TX ${ok ? "included" : "NOT included"} on ${base} hash=${hash} status=${status} after ${((Date.now() - t0) / 1000).toFixed(1)} s`);
  }
}
console.log(`TX SUMMARY submitted=${sent.length}/${count} missing_inclusions=${missing} nodes=${restUrls.length}`);
if (sent.length !== count || missing > 0) process.exitCode = 1;
