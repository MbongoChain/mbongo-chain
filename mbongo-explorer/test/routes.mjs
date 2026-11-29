// EXP-0 route check: the built Explorer (`npm run build` first) served by
// `next start`, against a local stub node. No real node is contacted.
//
// It checks that the existing routes still render, that heights are strict,
// that missing blocks and an unreachable node are told apart, and that the
// Explorer sent the stub nothing but allow-listed read methods.

import { spawn } from "node:child_process";
import { createServer } from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

const DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const PORT = Number(process.env.EXPLORER_TEST_PORT ?? 27391);
const TIP = 3n;
const READ = new Set(["ping", "get_block_height", "get_latest_block_hash", "get_block_by_height", "get_chain_info"]);
const H = (b) => "0x" + b.repeat(32);

const seen = [];
// A chain the node states consistently: block h is HASH(h), and its parent is
// HASH(h - 1). State roots are distinct values that must never be shown as hashes.
const HASH = (h) => "0x" + "ab" + BigInt(h).toString(16).padStart(62, "0");
const STATE = (h) => "0x" + "5e" + BigInt(h).toString(16).padStart(62, "0");
const block = (h) =>
  `{"header":{"parent_hash":"${h === 0n ? H("00") : HASH(h - 1n)}","state_root":"${STATE(h)}","transactions_root":"${H("22")}","timestamp":${h === 0n ? 0 : 1_700_000_000n + h},"height":${h},"producer":"${H("33")}"},"body":{"transactions":[]},"producer_signature":"0x${"44".repeat(64)}"}`;

const stub = createServer((req, res) => {
  let body = "";
  req.on("data", (c) => (body += c));
  req.on("end", () => {
    const m = /"method":"([^"]*)"/.exec(body)?.[1] ?? "?";
    const id = /"id":(\d+)/.exec(body)?.[1] ?? "null";
    seen.push(m);
    const h = /"height":(\d+)/.exec(body)?.[1];
    let payload;
    if (m === "get_block_height") payload = `"result":${TIP}`;
    else if (m === "get_latest_block_hash") payload = `"result":"${HASH(TIP)}"`;
    else if (m === "get_chain_info") payload = `"result":{"chain_id":"${H("2f")}","genesis_hash":"${HASH(0n)}","authorities":["${H("33")}"]}`;
    else if (m === "get_block_by_height" && h !== undefined && BigInt(h) <= TIP) payload = `"result":${block(BigInt(h))}`;
    else if (m === "get_block_by_height") payload = `"error":{"code":-32603,"message":"internal backend error: block not found at height ${h}"}`;
    else payload = `"error":{"code":-32601,"message":"Method not found: ${m}"}`;
    res.writeHead(200, { "content-type": "application/json" });
    res.end(`{"jsonrpc":"2.0","id":${id},${payload}}`);
  });
});

let failed = 0;
function check(label, ok, detail = "") {
  console.log(`  ${ok ? "ok  " : "FAIL"} ${label}${ok || !detail ? "" : " -- " + detail}`);
  if (!ok) failed++;
}

await new Promise((r) => stub.listen(0, "127.0.0.1", r));
const stubUrl = `http://127.0.0.1:${stub.address().port}`;
const next = spawn(
  process.execPath,
  [path.join(DIR, "node_modules", "next", "dist", "bin", "next"), "start", "-p", String(PORT), "-H", "127.0.0.1"],
  { cwd: DIR, env: { ...process.env, MBONGO_RPC_URL: stubUrl }, stdio: ["ignore", "pipe", "pipe"] },
);
let serverLog = "";
next.stdout.on("data", (d) => (serverLog += d));
next.stderr.on("data", (d) => (serverLog += d));

const base = `http://127.0.0.1:${PORT}`;
async function page(p) {
  const res = await fetch(base + p);
  return { status: res.status, html: await res.text() };
}
const text = (html) => html.replace(/<!-- -->/g, "");

try {
  const deadline = Date.now() + 60_000;
  for (;;) {
    try {
      if ((await fetch(base + "/")).status === 200) break;
    } catch {}
    if (Date.now() > deadline) throw new Error("next start did not come up:\n" + serverLog);
    await new Promise((r) => setTimeout(r, 300));
  }
  console.log(`explorer route check (next start on ${PORT}, stub node at tip ${TIP})`);

  let r = await page("/");
  check("/ renders the tip height", r.status === 200 && text(r.html).includes(">3<") && r.html.includes("Current Block Height"));
  check("/ lists the 4 blocks, newest first", ["#3", "#2", "#1", "#0"].every((s) => text(r.html).includes(s)) && text(r.html).indexOf("#3") < text(r.html).indexOf("#0"));
  const short = (x) => `${x.slice(0, 10)}…${x.slice(-8)}`;
  check("/ shows each block hash the node states", [0n, 1n, 2n, 3n].every((h) => r.html.includes(HASH(h)) && text(r.html).includes(short(HASH(h)))));
  check("/ never shows a state root as a hash", [0n, 1n, 2n, 3n].every((h) => !r.html.includes(STATE(h))));

  r = await page("/block/0");
  check("/block/0 renders the genesis block", r.status === 200 && text(r.html).includes("Block #0") && r.html.includes("genesis"));
  r = await page("/block/3");
  check("/block/3 renders the tip block with its raw JSON control", text(r.html).includes("Block #3") && r.html.includes("raw JSON"));

  for (const bad of ["12abc", "1e3", "-1", "0x1", "%20"]) {
    r = await page(`/block/${bad}`);
    check(`/block/${bad} is an invalid height`, text(r.html).includes("Invalid block height") && r.html.includes("decimal digits only"));
  }
  r = await page("/block/18446744073709551616");
  check("/block/u64::MAX+1 is out of range", text(r.html).includes("Invalid block height") && text(r.html).includes("at most 18446744073709551615"));
  r = await page("/block/18446744073709551615");
  check("/block/u64::MAX is valid, and not found here", text(r.html).includes("Block not found") && text(r.html).includes("18446744073709551615"));
  r = await page("/block/4");
  check("/block/4 above the tip is not found", text(r.html).includes("Block not found") && text(r.html).includes("tip is at height 3"));

  const forbidden = seen.filter((m) => !READ.has(m));
  check("only allow-listed read methods reached the node", seen.length > 0 && forbidden.length === 0, forbidden.join(","));
  check("no node message text reached a page", !r.html.includes("internal backend error"));

  await new Promise((res) => stub.close(res));
  stub.closeAllConnections?.();
  r = await page("/block/1");
  check("/block/1 with the node down is unavailable", text(r.html).includes("Node unavailable"));
  // Recent blocks are cached for up to 2 s (lib/cache.ts): wait that out, so
  // the page has to ask the node again.
  await new Promise((res) => setTimeout(res, 2_100));
  r = await page("/");
  check("/ with the node down is unavailable", text(r.html).includes("Node unavailable"));
} finally {
  next.kill();
  stub.close();
}

console.log(failed ? `\nexplorer route check FAILED (${failed})` : "\nexplorer route check passed");
process.exit(failed ? 1 : 0);
