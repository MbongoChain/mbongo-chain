// EXP-4B4 (RFC 0007, Rollout item 5): a real node, the built Explorer and a real
// browser, on an isolated loopback chain in a disposable directory.
//
//   NODE_BIN='["target/debug/mbongo-node"]' node lab/exp-4b4/e2e.mjs <evidence dir>
//
// Test keys only: the public 0xAA account of the dev genesis. The oracle for a
// transaction's place is the block itself, read from the node by this script,
// never the location method under test.
import { spawn } from "node:child_process";
import { createPrivateKey, createPublicKey, randomBytes, sign } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const OUT = path.resolve(process.argv[2]);
mkdirSync(OUT, { recursive: true });
const NODE_CMD = JSON.parse(process.env.NODE_BIN);
const RPC_PORT = 29944, WEB = 27401, WEB_OTHER = 27402;
const RPC = `http://127.0.0.1:${RPC_PORT}/rpc`;
const { MbongoClient, transactionHash, transactionSigningPayload } = await import(pathToFileURL(path.join(ROOT, "sdk/typescript/dist/index.js")));
const vec = (p) => JSON.parse(readFileSync(path.join(ROOT, "test-vectors", p), "utf8"));
const DEV = vec("rpc/chain-info-rpc-v1.json").chains.dev.result;
const OTHER = vec("rpc/chain-info-rpc-v1.json").chains.other.result;
const GEN = vec("genesis/genesis-v1.json").dev;

const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const hex = (b) => Buffer.from(b).toString("hex");
const bytes = (h) => new Uint8Array(Buffer.from(h.replace(/^0x/, ""), "hex"));
const str = (x) => JSON.stringify(x, (_k, v) => (typeof v === "bigint" ? v.toString() : v));
let checks = 0, failed = 0;
const evidence = {};
function check(label, ok, detail) {
  checks++;
  if (!ok) failed++;
  console.log(`  ${ok ? "ok  " : "FAIL"} ${label}${detail === undefined ? "" : " | " + (typeof detail === "string" ? detail : str(detail))}`);
}
const section = (t) => console.log(`\n== ${t}`);

// ── Transactions ─────────────────────────────────────────────────────────
const key = createPrivateKey({ key: Buffer.concat([Buffer.from("302e020100300506032b657004220420", "hex"), Buffer.from(GEN.account_seed, "hex")]), format: "der", type: "pkcs8" });
const sender = new Uint8Array(createPublicKey(key).export({ format: "der", type: "spki" }).subarray(-32));
const le = (v, n) => Uint8Array.from({ length: n }, (_, i) => Number((BigInt(v) >> BigInt(8 * i)) & 0xffn));
function transfer(receiver, amount, nonce) {
  const fields = new Uint8Array([0, ...sender, ...receiver, ...le(amount, 16), ...le(nonce, 8), 0]);
  const signature = sign(null, Buffer.from(transactionSigningPayload(fields, bytes(DEV.chain_id))), key);
  const wire = { tx_type: "Transfer", sender: "0x" + hex(sender), receiver: "0x" + hex(receiver), amount: BigInt(amount), nonce: BigInt(nonce), payload: "None", signature: "0x" + hex(signature) };
  return { wire, hash: "0x" + hex(transactionHash(wire)) };
}

// ── Processes ────────────────────────────────────────────────────────────
const children = new Set();
function run(cmd, args, options) {
  const child = spawn(cmd, args, { ...options, stdio: options?.stdio ?? ["ignore", "pipe", "pipe"] });
  child.log = "";
  child.stdout?.on("data", (d) => (child.log += d));
  child.stderr?.on("data", (d) => (child.log += d));
  child.gone = new Promise((r) => child.once("exit", (code, signal) => { children.delete(child); r({ code, signal }); }));
  children.add(child);
  return child;
}
const client = new MbongoClient(RPC);
async function raw(method, params) {
  const r = await fetch(RPC, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, ...(params ? { params } : {}) }) });
  return JSON.parse(await r.text());
}
const tip = async () => Number((await raw("get_block_height")).result);
async function until(label, fn, ms = 60_000, every = 200) {
  const end = Date.now() + ms;
  for (;;) {
    let v;
    try { v = await fn(); } catch {}
    if (v) return v;
    if (Date.now() > end) throw new Error("timed out: " + label);
    await wait(every);
  }
}
const dataDir = mkdtempSync(path.join(tmpdir(), "exp-4b4-node-"));
let nodeStarts = 0;
async function startNode() {
  const args = ["--dev", "--producer", "--block-time", "5", "--no-mdns", "--p2p-host", "127.0.0.1", "--p2p-port", "29945", "--rest-port", "29946", "--rpc-port", String(RPC_PORT), "--data-dir", path.join(dataDir, "chain")];
  const n = run(NODE_CMD[0], [...NODE_CMD.slice(1), ...args], { env: { ...process.env, RUST_LOG: "info" } });
  n.nth = ++nodeStarts;
  await until("the node's RPC", () => n.exitCode !== null ? Promise.reject() : raw("get_block_height"));
  return n;
}
async function startExplorer(port, identity) {
  const dir = path.join(ROOT, "mbongo-explorer");
  const e = run(process.execPath, [path.join(dir, "node_modules/next/dist/bin/next"), "start", "-H", "127.0.0.1", "-p", String(port)], {
    cwd: dir,
    env: { ...process.env, MBONGO_RPC_URL: `http://127.0.0.1:${RPC_PORT}`, MBONGO_EXPECTED_CHAIN_ID: identity.chain_id, MBONGO_EXPECTED_GENESIS_HASH: identity.genesis_hash },
  });
  await until("the Explorer", async () => (await fetch(`http://127.0.0.1:${port}/transactions`)).status === 200);
  return e;
}

// ── Browser, driven over its DevTools pipe ───────────────────────────────
const browserPath = process.env.CHROME_PATH ?? ["/usr/bin/google-chrome", "/usr/bin/chromium", "C:/Program Files/Google/Chrome/Application/chrome.exe", "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe"].find((p) => existsSync(p));
const profile = mkdtempSync(path.join(tmpdir(), "exp-4b4-chrome-"));
let page;
async function startBrowser() {
  const b = run(browserPath, ["--headless=new", "--remote-debugging-pipe", "--no-first-run", "--disable-extensions", "--disable-gpu", `--user-data-dir=${profile}`, ...(process.env.CI ? ["--no-sandbox"] : [])], { stdio: ["ignore", "ignore", "ignore", "pipe", "pipe"] });
  const pending = new Map();
  let buffer = "", id = 0;
  b.stdio[4].on("data", (c) => {
    buffer += c.toString("utf8");
    for (let end; (end = buffer.indexOf("\0")) !== -1; buffer = buffer.slice(end + 1)) {
      const m = JSON.parse(buffer.slice(0, end));
      const p = pending.get(m.id);
      if (p) { pending.delete(m.id); m.error ? p[1](new Error(m.error.message)) : p[0](m.result); }
    }
  });
  const send = (method, params = {}, sessionId) => new Promise((ok, no) => {
    pending.set(++id, [ok, no]);
    b.stdio[3].write(JSON.stringify({ id, method, params, ...(sessionId ? { sessionId } : {}) }) + "\0");
  });
  const product = (await send("Browser.getVersion")).product;
  const { targetId } = await send("Target.createTarget", { url: "about:blank" });
  const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
  const on = (m, p) => send(m, p, sessionId);
  await on("Page.enable");
  await on("Emulation.setDeviceMetricsOverride", { width: 1280, height: 900, deviceScaleFactor: 1, mobile: false });
  const evaluate = async (expression) => {
    const r = await on("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.text);
    return r.result.value;
  };
  page = { product, on, evaluate, async shot(name) {
    writeFileSync(path.join(OUT, name + ".png"), Buffer.from((await on("Page.captureScreenshot", { format: "png" })).data, "base64"));
  } };
}
/** What a person would read on the page, once it has rendered an outcome. */
const READ = `(() => {
  const shown = (e) => e && e.getBoundingClientRect().width > 0;
  const text = (e) => (e ? e.textContent.trim().replace(/\\s+/g, " ") : null);
  const all = (s) => [...document.querySelectorAll(s)].filter(shown);
  const looked = all("main [data-lookup]")[0], hash = all("main [data-tx-hash] code")[0], error = all("#lookup-hash-error")[0];
  if (!looked && !hash && !error) return null;
  return {
    path: location.pathname, query: location.search,
    title: text(all("main h2")[0]), lookup: looked ? looked.dataset.lookup : null, lookupText: text(looked),
    links: looked ? [...looked.querySelectorAll("a")].map((a) => a.getAttribute("href")) : [],
    txHash: hash ? hash.textContent : null, error: text(error),
    badge: text(document.querySelector("header [data-identity]")),
    rows: Object.fromEntries(all("main .detail-row").map((r) => [text(r.querySelector(".detail-label")), text(r.querySelector(".detail-value"))])),
  };
})()`;
/** Types a hash in the form and clicks its button, as a person does. */
async function search(port, hash, shot) {
  await page.on("Page.navigate", { url: `http://127.0.0.1:${port}/transactions` });
  const button = await until("the lookup form", () => page.evaluate(`(() => {
    const i = document.querySelector("main #lookup-hash"), b = i && i.form.querySelector("button");
    if (!b || !b.getBoundingClientRect().width || document.readyState !== "complete") return null;
    i.focus(); const r = b.getBoundingClientRect();
    return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
  })()`), 20_000);
  await page.on("Input.insertText", { text: hash });
  if ((await page.evaluate(`document.querySelector("#lookup-hash").value`)) !== hash) throw new Error("the form did not take the hash");
  for (const type of ["mousePressed", "mouseReleased"]) await page.on("Input.dispatchMouseEvent", { type, ...button, button: "left", clickCount: 1 });
  const seen = await until("the lookup's outcome", () => page.evaluate(READ), 20_000);
  // The network badge is streamed on its own.
  await until("the network badge", () => page.evaluate(`!!document.querySelector("header [data-identity]")`), 10_000);
  await wait(300);
  if (shot) await page.shot(shot);
  return { ...seen, ...(await page.evaluate(READ)) };
}

// ── The oracle: the block, read whole ────────────────────────────────────
/** Every place where a transaction with this hash is written, scanning all blocks. */
async function placesOf(hashes) {
  const top = await tip();
  const found = Object.fromEntries(hashes.map((h) => [h, []]));
  for (let h = 1; h <= top; h++) {
    const block = await client.getBlockByHeight(h);
    block.body.transactions.forEach((tx, position) => {
      const hash = "0x" + hex(transactionHash(tx));
      if (hash in found) found[hash].push({ height: h, position, tx });
    });
  }
  return { top, found };
}
/** A block's hash as its successor names it: not the location method's word. */
const hashByChild = async (h) => {
  await until("a block after " + h, async () => (await tip()) > h, 30_000);
  return (await client.getBlockByHeight(h + 1)).header.parent_hash;
};
const location = async (hash) => (await raw("get_transaction_location", { hash })).result;

async function compare(name, hash, place, blockHash, shot) {
  const ui = await search(WEB, hash, shot);
  const shown = /^Transaction at position (\d+) in block #(\d+)$/.exec(ui.title ?? "");
  const loc = await location(hash);
  console.log(`  ${name} ${hash}`);
  console.log(`    written in the chain : block ${place.height}, position ${place.position}, block hash ${blockHash}`);
  console.log(`    shown by the Explorer: ${ui.title} | ${ui.path}${ui.query}`);
  check(`${name}: the Explorer shows the block and position where it is written`, !!shown && Number(shown[2]) === place.height && Number(shown[1]) === place.position);
  check(`${name}: the page is bound to that block's hash, and shows this transaction's hash`, ui.query === `?block=${blockHash}` && ui.txHash === hash);
  check(`${name}: the node's own location agrees`, loc?.status === "INCLUDED" && loc.block_height === place.height && loc.position === place.position && loc.block_hash === blockHash && loc.chain_id === DEV.chain_id);
  return { hash, place: { height: place.height, position: place.position, blockHash }, explorer: { title: ui.title, url: ui.path + ui.query, txHash: ui.txHash, badge: ui.badge, rows: ui.rows } };
}

let node;
try {
  section("1. A real node on an empty directory");
  node = await startNode();
  const info = (await raw("get_chain_info")).result;
  check("the chain is the dev chain of the shared vector", info.chain_id === DEV.chain_id && info.genesis_hash === DEV.genesis_hash, info.chain_id);
  const marker = Buffer.concat([Buffer.from("schema_version"), Buffer.from([4, 0, 0, 0])]);
  const versions = new Set();
  const walk = (d) => readdirSync(d).forEach((f) => {
    const p = path.join(d, f);
    if (statSync(p).isDirectory()) return walk(p);
    const b = readFileSync(p);
    for (let i = -1; (i = b.indexOf(marker, i + 1)) !== -1; ) versions.add(b[i + marker.length]);
  });
  walk(dataDir);
  check("the directory on disk is marked storage schema 5, and nothing else", versions.size === 1 && versions.has(5), [...versions]);
  await startExplorer(WEB, DEV);
  await startBrowser();
  console.log(`  browser: ${page.product}`);

  section("2. Before it is submitted, the transaction is UNKNOWN");
  const receiver = new Uint8Array(randomBytes(32));
  const txs = [0, 1, 2].map((n) => transfer(receiver, 100 + n, n));
  const [, target] = txs;
  const before = await search(WEB, target.hash);
  check("the Explorer says UNKNOWN", before.lookup === "UNKNOWN" && before.links.length === 0, before.lookupText);

  section("3. Three transfers are submitted, and written in a block");
  const start = await tip();
  await until("a new block", async () => (await tip()) > start, 30_000);
  for (const t of txs) {
    const answer = String(await client.submitTransaction(t.wire));
    check(`the node returns the hash computed beforehand (nonce ${t.wire.nonce})`, answer === t.hash, answer);
  }
  const hashes = txs.map((t) => t.hash);
  const { found } = await until("inclusion", async () => {
    const r = await placesOf(hashes);
    return hashes.every((h) => r.found[h].length > 0) && r;
  }, 60_000, 1_000);
  check("each is written exactly once", hashes.every((h) => found[h].length === 1), hashes.map((h) => found[h].length));
  check("the block holds the fields that were signed", txs.every((t) => { const x = found[t.hash][0].tx; return Object.keys(t.wire).every((k) => String(x[k]) === String(t.wire[k])); }));
  check("the transaction under test is not at position 0", found[target.hash][0].position > 0, `position ${found[target.hash][0].position}`);

  section("4. Each is searched by its hash in the Explorer");
  evidence.lookups = [];
  for (const [i, t] of txs.entries()) {
    const place = found[t.hash][0];
    evidence.lookups.push(await compare(`transfer ${i}`, t.hash, place, await hashByChild(place.height), t === target ? "1-transaction-found" : undefined));
  }

  section("5. A valid hash that is absent gives UNKNOWN");
  const absent = "0x" + hex(randomBytes(32));
  const no = await search(WEB, absent, "2-unknown");
  check("the node says UNKNOWN", (await location(absent))?.status === "UNKNOWN", absent);
  check("the Explorer says UNKNOWN, as a status, with no location", no.lookup === "UNKNOWN" && no.path === "/transactions" && no.links.length === 0 && no.txHash === null, no.lookupText);
  evidence.unknown = { hash: absent, explorer: no.lookupText };

  section("6. Limits: a malformed hash");
  const upper = "0x" + target.hash.slice(2).toUpperCase();
  check("the node refuses it with -32602", (await raw("get_transaction_location", { hash: upper })).error?.code === -32602);
  const bad = await search(WEB, upper);
  check("the Explorer explains it and gives no outcome", bad.error !== null && bad.lookup === null, bad.error);

  section("7. The same transaction submitted again");
  // The node's rule for a plain transaction that is in a block: its hash is
  // given again, and nothing else happens (backend.rs, `stored_submission`).
  // The first attempt of this lab wrongly expected a refusal.
  const account = async (a) => { const r = await fetch(`http://127.0.0.1:29946/accounts/0x${hex(a)}`); return { status: r.status, ...(await r.json()) }; };
  const accounts = async () => ({ sender: await account(sender), receiver: await account(receiver) });
  const accountsBefore = await accounts(), locationBefore = str(await location(target.hash));
  check("before: the receiver holds the three amounts, and the sender's nonce is 3", accountsBefore.receiver.balance === "303" && accountsBefore.sender.nonce === 3, accountsBefore);
  const again = await client.submitTransaction(target.wire).then((h) => String(h), (e) => `refused: ${e.message}`);
  check("the node gives the same hash again", again === target.hash, again);
  const t7 = await tip();
  await until("two more blocks", async () => (await tip()) >= t7 + 2, 40_000);
  check("it is still written once, and its location is unchanged", (await placesOf([target.hash])).found[target.hash].length === 1 && str(await location(target.hash)) === locationBefore);
  const accountsAfter = await accounts();
  check("no balance and no nonce moved", str(accountsAfter) === str(accountsBefore), accountsAfter);

  section("8. The node is killed (SIGKILL) just after an inclusion, then restarted on the same directory");
  const late = transfer(receiver, 999, 3);
  await client.submitTransaction(late.wire);
  const lateLocation = await until("its inclusion", async () => { const l = await location(late.hash); return l?.status === "INCLUDED" && l; }, 40_000, 20);
  const tipBefore = await tip();
  node.kill("SIGKILL");
  const end = await node.gone;
  check("the node was stopped by the kill, with no clean shutdown", process.platform === "win32" || end.signal === "SIGKILL", end);
  const down = await search(WEB, target.hash);
  check("while it is down, the Explorer reports a failure, not UNKNOWN", down.lookup !== null && down.lookup !== "UNKNOWN" && down.lookup !== "INCLUDED", down.lookup);
  node = await startNode();
  check("the chain resumed at or above its last height", (await tip()) >= tipBefore, `${tipBefore} then ${await tip()}`);
  const after = await placesOf([target.hash, late.hash]);
  evidence.afterRestart = [];
  for (const [name, h, want] of [["transfer 1, after the restart", target.hash, found[target.hash][0]], ["the last one before the kill", late.hash, { height: lateLocation.block_height, position: lateLocation.position }]]) {
    const p = after.found[h][0];
    check(`${name}: still written at the same place, once`, after.found[h].length === 1 && p.height === want.height && p.position === want.position, p && `block ${p.height}, position ${p.position}`);
    if (p) evidence.afterRestart.push(await compare(name, h, p, await hashByChild(p.height), h === target.hash ? "3-after-restart" : undefined));
  }

  section("9. An Explorer configured for another chain, on the same node");
  await startExplorer(WEB_OTHER, OTHER);
  const alien = await search(WEB_OTHER, target.hash, "4-other-network");
  check("it shows no location for a transaction this node does hold", alien.lookup === "OTHER_NETWORK" && alien.links.length === 0 && alien.txHash === null, alien.lookupText);
} catch (e) {
  failed++;
  console.log(`  FAIL the run stopped: ${e.stack}`);
} finally {
  if (failed) for (const c of children) if (c.log) console.log(`\n--- last output of ${path.basename(c.spawnfile)} ---\n${c.log.slice(-3000)}`);
  if (node) writeFileSync(path.join(OUT, "node-last-start.log"), node.log);
  const all = [...children];
  all.forEach((c) => c.kill());
  await Promise.all(all.map((c) => Promise.race([c.gone, wait(5_000).then(() => c.kill("SIGKILL"))])));
  await wait(500);
  for (const d of [dataDir, profile]) rmSync(d, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
  console.log(`\n  disposable directories removed: ${!existsSync(dataDir) && !existsSync(profile)}`);
}
writeFileSync(path.join(OUT, "evidence.json"), JSON.stringify(evidence, (_k, v) => (typeof v === "bigint" ? v.toString() : v), 2));
console.log(`\nEXP-4B4: ${checks} checks, ${failed} failed`);
process.exit(failed || checks !== 38 ? 1 : 0);
