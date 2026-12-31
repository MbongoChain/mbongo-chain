// Route check: the built Explorer (`npm run build` first) served by
// `next start`, against a local stub node. No real node is contacted.
//
// EXP-0: the routes render, heights are strict, missing blocks and an
// unreachable node are told apart, and the stub receives only allow-listed read
// methods. EXP-2: the network badge in each identity state, the overview,
// /blocks pagination, block details with the producer check, a hash that cannot
// be established, the busy state, responsive and accessible markup. EXP-4A2:
// canonical transaction hashes on detail pages, a hash that cannot be derived,
// and no hashing code in browser assets. EXP-4B3: lookup by hash, from the form
// to the block and position, to "unknown", or to the node's own inconsistency.

import { spawn } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

const DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const PORT = Number(process.env.EXPLORER_TEST_PORT ?? 27391);
const TIP = 3n;
const READ = new Set(["ping", "get_block_height", "get_latest_block_hash", "get_block_by_height", "get_chain_info", "get_transaction_location"]);
// EXP-3: block 2 carries the three transactions of the shared rpc_v0.3 wire
// fixture (Transfer, ComputeTask, AnchorReceipt, in body order); the others
// carry none. Small integers only, so JSON.stringify keeps them exact.
const RPC_V3 = JSON.parse(readFileSync(new URL("../../test-vectors/rpc/compute-task-rpc-v3.json", import.meta.url), "utf8"));
const TX_FIXTURE = RPC_V3.block.object.body.transactions;
const TX_FIXTURE_JSON = JSON.stringify(TX_FIXTURE);
const MINIMAL_TASK_ID = "0x" + RPC_V3.transactions.find((t) => t.name === "minimal").expected.task_id;
// EXP-4A2: the fixture's canonical transaction hashes, as the vector states
// them. Block 1 carries one ComputeTask whose payload version (2) the SDK does
// not implement, so its hash cannot be derived.
const TX_HASHES = RPC_V3.block.expected.transaction_hashes.map((h) => "0x" + h);
const UNSUPPORTED_TX = { ...TX_FIXTURE[1], payload: { ComputeTask: { ...TX_FIXTURE[1].payload.ComputeTask, version: 2 } } };
const UNSUPPORTED_JSON = JSON.stringify([UNSUPPORTED_TX]);
const H = (b) => "0x" + b.repeat(32);
const CHAIN_ID = H("2f");
const AUTHORITY = H("33");
const OTHER_PRODUCER = H("34");

const seen = [];
// A chain the node states consistently: block h is HASH(h), and its parent is
// HASH(h - 1). State roots are distinct values that must never be shown as
// hashes. Block 2 has a producer that is not the declared authority.
const HASH = (h) => "0x" + "ab" + BigInt(h).toString(16).padStart(62, "0");
const STATE = (h) => "0x" + "5e" + BigInt(h).toString(16).padStart(62, "0");
const block = (h) =>
  `{"header":{"parent_hash":"${h === 0n ? H("00") : HASH(h - 1n)}","state_root":"${STATE(h)}","transactions_root":"${H("22")}","timestamp":${h === 0n ? 0 : 1_700_000_000n + h},"height":${h},"producer":"${h === 2n ? OTHER_PRODUCER : AUTHORITY}"},"body":{"transactions":${h === 2n ? TX_FIXTURE_JSON : h === 1n ? UNSUPPORTED_JSON : "[]"}},"producer_signature":"0x${"44".repeat(64)}"}`;

// What a test may change: the genesis hash get_chain_info reports, a delay, and
// whether the node serves get_transaction_location (an older one does not).
const node = { genesis: HASH(0n), delayMs: 0, lookup: true };

// EXP-4B3: what the stub answers for a hash. The fixture's transactions are in
// block 2; three hashes stand for the node's failures and one for a location
// that block 2 contradicts; any other is unknown.
const UNKNOWN_HASH = H("5e");
const INCONSISTENT_HASH = H("e1");
const CORRUPT_HASH = H("e2");
const STORAGE_HASH = H("e3");
const FALSE_HASH = H("e4");
const NODE_TEXT = "C:/secret/data at 10.0.0.5";
const REASONS = { [INCONSISTENT_HASH]: "INDEX_INCONSISTENT", [CORRUPT_HASH]: "INDEX_CORRUPT", [STORAGE_HASH]: "STORAGE_UNAVAILABLE" };
const lookup = (hash) => {
  const reason = REASONS[hash];
  if (reason) return `"error":{"code":-32603,"message":"${NODE_TEXT}","data":{"reason":"${reason}"}}`;
  const position = hash === FALSE_HASH ? 0 : TX_HASHES.indexOf(hash);
  const head = `"transaction_hash":"${hash}","chain_id":"${CHAIN_ID}"`;
  if (position < 0) return `"result":{"status":"UNKNOWN",${head}}`;
  return `"result":{"status":"INCLUDED",${head},"block_height":2,"block_hash":"${HASH(2n)}","position":${position}}`;
};

const stub = createServer((req, res) => {
  let body = "";
  req.on("data", (c) => (body += c));
  req.on("end", async () => {
    const m = /"method":"([^"]*)"/.exec(body)?.[1] ?? "?";
    const id = /"id":(\d+)/.exec(body)?.[1] ?? "null";
    seen.push(m);
    if (node.delayMs) await new Promise((r) => setTimeout(r, node.delayMs));
    const h = /"height":(\d+)/.exec(body)?.[1];
    let payload;
    if (m === "get_block_height") payload = `"result":${TIP}`;
    else if (m === "get_latest_block_hash") payload = `"result":"${HASH(TIP)}"`;
    else if (m === "get_chain_info") payload = `"result":{"chain_id":"${CHAIN_ID}","genesis_hash":"${node.genesis}","authorities":["${AUTHORITY}"]}`;
    else if (m === "get_transaction_location" && node.lookup) payload = lookup(/"params":\{"hash":"(0x[0-9a-f]{64})"\}/.exec(body)?.[1]);
    else if (m === "get_block_by_height" && h !== undefined && BigInt(h) <= TIP) payload = `"result":${block(BigInt(h))}`;
    else if (m === "get_block_by_height") payload = `"error":{"code":-32603,"message":"internal backend error: block not found at height ${h}"}`;
    else payload = `"error":{"code":-32601,"message":"Method not found: ${m}"}`;
    res.writeHead(200, { "content-type": "application/json" });
    res.end(`{"jsonrpc":"2.0","id":${id},${payload}}`);
  });
});

let failed = 0;
let checks = 0;
function check(label, ok, detail = "") {
  checks++;
  console.log(`  ${ok ? "ok  " : "FAIL"} ${label}${ok || !detail ? "" : " -- " + detail}`);
  if (!ok) failed++;
}

await new Promise((r) => stub.listen(0, "127.0.0.1", r));
const stubUrl = `http://127.0.0.1:${stub.address().port}`;
const base = `http://127.0.0.1:${PORT}`;
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

/** Starts `next start` with this identity configuration; returns a stop function. */
async function startExplorer(identityEnv) {
  const next = spawn(
    process.execPath,
    [path.join(DIR, "node_modules", "next", "dist", "bin", "next"), "start", "-p", String(PORT), "-H", "127.0.0.1"],
    {
      cwd: DIR,
      env: { ...process.env, MBONGO_RPC_URL: stubUrl, MBONGO_EXPECTED_CHAIN_ID: "", MBONGO_EXPECTED_GENESIS_HASH: "", ...identityEnv },
      stdio: ["ignore", "pipe", "pipe"],
    },
  );
  let serverLog = "";
  next.stdout.on("data", (d) => (serverLog += d));
  next.stderr.on("data", (d) => (serverLog += d));
  const exited = new Promise((r) => next.once("exit", r));
  const deadline = Date.now() + 60_000;
  for (;;) {
    try {
      if ((await fetch(base + "/")).status === 200) break;
    } catch {}
    if (Date.now() > deadline) throw new Error("next start did not come up:\n" + serverLog);
    await wait(300);
  }
  return {
    log: () => serverLog,
    stop: async () => {
      next.kill();
      await exited;
    },
  };
}

async function page(p) {
  const res = await fetch(base + p);
  return { status: res.status, html: await res.text() };
}
const text = (html) => html.replace(/<!-- -->/g, "");
// Next.js writes the build id, 21 random characters, into the script data of
// every page. No reader sees it, and it can spell a word looked for here, "tPs"
// for one. Only the id is left out: the rest of the page is searched as before.
const BUILD_ID = readFileSync(path.join(DIR, ".next", "BUILD_ID"), "utf8").trim();
const showsStatistics = (html, buildId) => /peers|throughput|TPS|block time avg|interval/i.test(text(html).replaceAll(buildId, " "));
// The value cell of the "Transaction hash" detail row, or null if there is none.
const hashRow = (html) => /<dt class="detail-label">Transaction hash<\/dt><dd class="detail-value">([\s\S]*?)<\/dd>/.exec(html)?.[1] ?? null;
const short = (x) => `${x.slice(0, 10)}…${x.slice(-8)}`;
const badge = (html) => /data-identity="([A-Z]+)"/.exec(html)?.[1];
// Heights as rendered cell text, `>#3<`, each present and in this order: a bare
// "#0" would also match a colour such as #000 in the framework's own styles.
const inOrder = (t, heights) => {
  const at = heights.map((h) => t.indexOf(`>#${h}<`));
  return at.every((i, k) => i >= 0 && (k === 0 || i > at[k - 1]));
};

let explorer;
try {
  // ── Verified: the stub's chain id is the configured one ────────────────
  explorer = await startExplorer({ MBONGO_EXPECTED_CHAIN_ID: CHAIN_ID });
  console.log(`explorer route check (next start on ${PORT}, stub node at tip ${TIP})`);
  console.log(" configured identity matches the node");

  let r = await page("/");
  let t = text(r.html);
  check("/ renders the tip height", r.status === 200 && t.includes(">3<") && t.includes("Current block height"));
  check("/ lists the 4 blocks, newest first", inOrder(t, [3, 2, 1, 0]));
  check("/ shows each block hash the node states", [0n, 1n, 2n, 3n].every((h) => r.html.includes(HASH(h)) && t.includes(short(HASH(h)))));
  check("/ never shows a state root as a hash", [0n, 1n, 2n, 3n].every((h) => !r.html.includes(STATE(h))));
  check("/ badge is Verified, and the old devnet tag is gone", badge(r.html) === "VERIFIED" && t.includes("Verified") && !t.includes(">devnet<"));
  check("/ shows the tip hash in full, with a copy control", t.includes(`>${HASH(TIP)}</code>`) && r.html.includes('aria-label="Copy block hash"'));
  check("/ shows the latest producer and block time", t.includes(`>${AUTHORITY}</code>`) && t.includes("2023-11-14 22:13:23 UTC"));
  check("/ shows the network status with its explanation", t.includes("Network status") && t.includes("chain ID matches the configured network"));
  check("/ invents no statistics", !showsStatistics(r.html, BUILD_ID));
  {
    // Both ways, on this same page: a build id that spells TPS changes nothing,
    // where a search that kept it would find it; and a statistic put before the
    // reader is found, with either build id.
    const unlucky = "q7Zk_tPsW2x-Vb9LmR4eY";
    const renamed = r.html.replaceAll(BUILD_ID, unlucky);
    check(
      "/ carries its build id, and one that spells TPS changes nothing",
      BUILD_ID.length > 0 &&
        r.html.includes(BUILD_ID) &&
        showsStatistics(renamed, "not the build id") &&
        showsStatistics(renamed, unlucky) === showsStatistics(r.html, BUILD_ID),
    );
    const shown = ["Peers 4", "Throughput 12", "TPS 12", "12 tps", "Block time avg 1 s", "Interval 1 s"];
    const withText = (html, s) => html.replace("</main>", `<p>${s}</p></main>`);
    check(
      "/ a statistic shown to the reader is still found",
      shown.every((s) => withText(r.html, s) !== r.html && showsStatistics(withText(r.html, s), BUILD_ID) && showsStatistics(withText(renamed, s), unlucky)),
    );
  }
  check(
    "/ table is a labelled, focusable scroll region with header cells",
    /class="table-scroll" role="region" aria-label="[^"]+" tabindex="0"/.test(r.html) &&
      r.html.includes("<caption") &&
      r.html.includes('scope="col"') &&
      r.html.includes('scope="row"'),
  );
  check(
    "/ has a viewport, a skip link, navigation and a main landmark",
    r.html.includes('name="viewport" content="width=device-width, initial-scale=1"') &&
      r.html.includes('href="#content"') &&
      r.html.includes('aria-label="Main"') &&
      r.html.includes('<main id="content"'),
  );
  check("/ links every block to its page", [0n, 1n, 2n, 3n].every((h) => r.html.includes(`href="/block/${h}"`)));

  r = await page("/blocks");
  t = text(r.html);
  check("/blocks lists the chain newest first, at the current tip", t.includes("Blocks 3 to 0") && inOrder(t, [3, 2, 1, 0]));
  check("/blocks shows block hashes, never state roots", [0n, 1n, 2n, 3n].every((h) => r.html.includes(HASH(h)) && !r.html.includes(STATE(h))));
  check("/blocks at genesis offers no older or newer page", !r.html.includes('rel="next"') && !r.html.includes('rel="prev"') && r.html.includes('aria-label="Pagination"'));
  r = await page("/blocks?tip=2&page=0");
  t = text(r.html);
  check("/blocks?tip=2 keeps its snapshot and reports the newer block", t.includes("Blocks 2 to 0") && inOrder(t, [2, 1, 0]) && !t.includes(">#3<") && t.includes("1 newer block has been produced"));
  r = await page("/blocks?tip=9");
  check("/blocks above the tip is unavailable", text(r.html).includes("Page unavailable") && text(r.html).includes("tip at height 3"));
  r = await page("/blocks?page=1");
  check("/blocks past block 0 is not found", text(r.html).includes("Page not found"));
  for (const bad of ["page=abc", "tip=-1", "tip=18446744073709551616", "page=1&page=2"]) {
    r = await page(`/blocks?${bad}`);
    check(`/blocks?${bad} is an invalid page`, text(r.html).includes("Invalid page"));
  }

  r = await page("/block/0");
  t = text(r.html);
  check("/block/0 renders the genesis block", r.status === 200 && t.includes("Block #0") && t.includes("genesis"));
  check("/block/0 has no producer to compare", t.includes("Not applicable: the genesis block has no producer"));
  r = await page("/block/3");
  t = text(r.html);
  check("/block/3 renders the tip block with its raw JSON control", t.includes("Block #3") && t.includes("raw JSON"));
  check("/block/3 shows its hash in full, and the parent hash", t.includes(`>${HASH(3n)}</code>`) && t.includes(`>${HASH(2n)}</code>`));
  check("/block/3 labels the state root as not the block hash", t.includes("State root (not the block hash)") && t.includes(`>${STATE(3n)}</code>`));
  check("/block/3 producer matches the declared authority", t.includes("Matches declared authority") && r.html.includes('data-producer-check="MATCHES"'));
  check("/block/3 shows the producer signature", t.includes("Producer signature") && t.includes(`0x${"44".repeat(64)}`));
  check(
    "/block/3 calls the check consistency, never cryptographic verification",
    t.includes("not a cryptographic verification") && !/cryptographically verified|signature verified/i.test(t),
  );
  r = await page("/block/2");
  check("/block/2 producer differs from the declared authority", text(r.html).includes("Differs from declared authority"));

  // ── EXP-3: transactions by position ───────────────────────────────────────
  t = text(r.html);
  check(
    "/block/2 lists its 3 transactions in block order, as positions",
    t.includes(">Transactions</h2>") &&
      [0, 1, 2].every((i) => r.html.includes(`href="/block/2/tx/${i}?block=${HASH(2n)}"`)) &&
      t.indexOf(">Transfer<") < t.indexOf(">ComputeTask<") &&
      t.indexOf(">ComputeTask<") < t.indexOf(">AnchorReceipt<"),
  );
  check("/block/2 says a position is not a transaction hash", t.includes("it is a positional reference, not a transaction hash"));
  check(
    "/block/2 transaction table is a labelled scroll region with header cells",
    /aria-label="Transactions 0 to 2 of 3, in block order" tabindex="0"/.test(r.html) && t.includes(">Position</th>"),
  );
  r = await page("/block/3");
  check("/block/3 has an empty transactions state", text(r.html).includes("This block contains no transactions."));
  r = await page(`/block/2/tx/1?block=${HASH(2n)}`);
  t = text(r.html);
  check("/block/2/tx/1 renders the ComputeTask at position 1 of 3", t.includes("Transaction at position 1 in block #2") && t.includes("position 1 of 3") && t.includes(">ComputeTask<"));
  check("/block/2/tx/1 shows the sender and signature in full, as recorded", t.includes(`>${TX_FIXTURE[1].sender}</code>`) && t.includes(`>${TX_FIXTURE[1].signature}</code>`));
  check("/block/2/tx/1 shows the task id the vector expects", t.includes(`>${MINIMAL_TASK_ID}</code>`));
  check("/block/2/tx/1 shows the block hash, never the state root", t.includes(`>${HASH(2n)}</code>`) && !r.html.includes(STATE(2n)));
  check(
    "/block/2/tx/1 names what the protocol or node does not provide",
    t.includes("Not provided by the protocol") && t.includes("Not exposed by the node") && t.includes("success is not inferred from inclusion"),
  );
  // EXP-4A2: the placeholder is replaced by the canonical hash, which is none of the other identifiers.
  check("/block/2/tx/1 no longer shows the hash placeholder", !t.includes("Not shown in this version") && !t.includes("does not derive it yet"));
  check(
    "/block/2/tx/1 keeps the transaction hash, task id and block hash distinct",
    TX_HASHES[1] !== MINIMAL_TASK_ID && TX_HASHES[1] !== HASH(2n) && t.includes(`>${TX_HASHES[1]}</code>`) && t.includes(`>${MINIMAL_TASK_ID}</code>`) && t.includes(`>${HASH(2n)}</code>`),
  );
  for (const i of [0, 1, 2]) {
    const d = await page(`/block/2/tx/${i}?block=${HASH(2n)}`);
    const dt = text(d.html);
    check(
      `/block/2/tx/${i} shows the vector's transaction hash in full, with a labelled copy control and its note`,
      d.html.includes('data-tx-hash="OK"') &&
        !d.html.includes('data-tx-hash="UNAVAILABLE"') &&
        dt.includes(`>${TX_HASHES[i]}</code>`) &&
        (hashRow(d.html) ?? "").includes(`>${TX_HASHES[i]}</code>`) &&
        TX_HASHES.every((h, k) => k === i || !d.html.includes(h)) &&
        d.html.includes('aria-label="Copy transaction hash"') &&
        dt.includes("computed locally by the SDK from the complete signed transaction") &&
        dt.includes("It is not a signature verification or an execution result."),
    );
  }
  check("/block/2/tx/1 never calls the position a hash, and claims no verification", t.includes("Not a transaction hash") && t.includes("the Explorer does not verify it") && !/signature (is )?valid|verified transaction/i.test(t));
  check("/block/2/tx/1 with its own block hash shows no change warning", !t.includes("has changed since this link was made"));
  r = await page(`/block/2/tx/0?block=${HASH(7n)}`);
  check("/block/2/tx/0 made from another block warns that the block changed", text(r.html).includes("has changed since this link was made") && text(r.html).includes(">Transfer<"));
  check(
    "/block/2/tx/0 made from another block keeps its warning, with the hash of what the position holds now",
    r.html.includes('role="alert"') && text(r.html).indexOf("has changed since this link was made") < text(r.html).indexOf(`>${TX_HASHES[0]}</code>`),
  );
  r = await page(`/block/1/tx/0?block=${HASH(1n)}`);
  t = text(r.html);
  check(
    "/block/1/tx/0 with a payload version the SDK does not implement: Hash unavailable, explained, nothing in its place",
    r.html.includes('data-tx-hash="UNAVAILABLE"') &&
      !r.html.includes('data-tx-hash="OK"') &&
      t.includes("Hash unavailable") &&
      t.includes("This does not mean the transaction is invalid.") &&
      !r.html.includes('aria-label="Copy transaction hash"') &&
      !TX_HASHES.some((h) => r.html.includes(h)) &&
      hashRow(r.html) !== null &&
      !/<code|0x[0-9a-f]{64}/.test(hashRow(r.html)),
  );
  check(
    "/block/1/tx/0 still shows the transaction's recorded fields and its block",
    t.includes(">ComputeTask<") &&
      t.includes("ComputeTask (version 2)") &&
      t.includes(`>${UNSUPPORTED_TX.sender}</code>`) &&
      t.includes(`>${UNSUPPORTED_TX.signature}</code>`) &&
      t.includes(`>${HASH(1n)}</code>`) &&
      !t.includes("has changed since this link was made"),
  );
  r = await page("/block/2");
  check("/block/2 transaction table shows no transaction hash (detail pages only)", !TX_HASHES.some((h) => r.html.includes(h)));
  r = await page("/block/2/tx/3");
  check("/block/2/tx/3 is past the block's transactions", text(r.html).includes("No transaction at this position") && text(r.html).includes("positions 0 to 2"));
  r = await page("/block/3/tx/0");
  check("/block/3/tx/0 in an empty block is not found", text(r.html).includes("Block #3 contains no transactions."));
  for (const bad of ["abc", "-1", "1e3", "4294967296", "%3Cscript%3Ealert(1)%3C%2Fscript%3E"]) {
    r = await page(`/block/2/tx/${bad}`);
    check(`/block/2/tx/${bad} is an invalid position`, text(r.html).includes("Invalid transaction position") && !r.html.includes("<script>alert(1)"));
  }
  r = await page("/block/2/tx/0?block=0xZZ");
  check("/block/2/tx/0 with a malformed block reference is refused", text(r.html).includes("Invalid block reference"));
  r = await page("/block/2?txpage=1");
  check("/block/2?txpage=1 past the last transaction page is not found", text(r.html).includes("Transaction page not found"));
  r = await page("/block/2?txpage=x");
  check("/block/2?txpage=x is an invalid transaction page", text(r.html).includes("Invalid transaction page"));
  r = await page("/transactions");
  t = text(r.html);
  check(
    "/transactions offers a lookup by hash and one by position, each labelled",
    t.includes("Find a transaction") &&
      ["hash", "height", "position"].every((n) => r.html.includes(`for="lookup-${n}"`) && r.html.includes(`id="lookup-${n}"`) && r.html.includes(`name="${n}"`)) &&
      !t.includes("There is no search by transaction hash") &&
      !r.html.includes("data-lookup"),
  );
  let go = await fetch(base + "/transactions/find?height=2&position=2", { redirect: "manual" });
  check("/transactions/find with a valid pair is a 303 to that transaction", go.status === 303 && go.headers.get("location") === "/block/2/tx/2");
  const found = await fetch(base + "/transactions/find?height=2&position=2");
  check("following it renders that transaction", found.url.endsWith("/block/2/tx/2") && text(await found.text()).includes("Transaction at position 2 in block #2"));
  go = await fetch(base + "/transactions/find?height=abc&position=1", { redirect: "manual" });
  check("/transactions/find with an invalid height goes back to the form", go.status === 303 && go.headers.get("location") === "/transactions?height=abc&position=1");
  r = await page("/transactions?height=abc&position=1");
  check("/transactions with an invalid height explains, and links nowhere", text(r.html).includes("A block height is a non-negative integer") && !r.html.includes("/block/abc"));
  go = await fetch(base + "/transactions/find?height=2&height=3&position=1", { redirect: "manual" });
  check("/transactions/find with a repeated height is not a lookup", go.status === 303 && go.headers.get("location").startsWith("/transactions?"));

  // ── EXP-4B3: transactions by hash ────────────────────────────────────────
  const find = async (query) => {
    const res = await fetch(`${base}/transactions/find?${query}`, { redirect: "manual" });
    return { status: res.status, to: res.headers.get("location") };
  };
  const outcome = (html) => /data-lookup="([A-Z_]+)"/.exec(html)?.[1];
  for (const [i, hash] of TX_HASHES.entries()) {
    seen.length = 0;
    const f = await find(`hash=${hash}`);
    check(`INCLUDED ${i}: the form's target is a 303 to the block and position, with the block hash`, f.status === 303 && f.to === `/block/2/tx/${i}?block=${HASH(2n)}`, JSON.stringify(f));
    check(
      `INCLUDED ${i}: one lookup, then two block reads, and no scan`,
      seen.join() === "get_transaction_location,get_block_height,get_block_by_height,get_block_by_height",
      seen.join(),
    );
  }
  const landed = await fetch(`${base}/transactions/find?hash=${TX_HASHES[2]}`);
  t = text(await landed.text());
  check(
    "INCLUDED: following it shows the block, the position and that same hash, with no change warning",
    landed.url.endsWith(`/block/2/tx/2?block=${HASH(2n)}`) &&
      t.includes("Transaction at position 2 in block #2") &&
      t.includes("position 2 of 3") &&
      t.includes(`>${TX_HASHES[2]}</code>`) &&
      !t.includes("has changed since this link was made"),
  );
  r = await page(`/transactions?hash=${TX_HASHES[1]}`);
  t = text(r.html);
  check(
    "/transactions?hash= for an included transaction gives its block, position and link",
    outcome(r.html) === "INCLUDED" && t.includes("Block #2, position 1") && r.html.includes(`href="/block/2/tx/1?block=${HASH(2n)}"`),
  );

  seen.length = 0;
  let f = await find(`hash=${UNKNOWN_HASH}`);
  check("UNKNOWN: the form's target goes back to the form, for the same hash", f.status === 303 && f.to === `/transactions?hash=${UNKNOWN_HASH}`);
  check("UNKNOWN: one lookup, and no block is read", seen.join() === "get_transaction_location", seen.join());
  r = await page(`/transactions?hash=${UNKNOWN_HASH}`);
  // The rendered outcome alone. Not all of <main>: the page is streamed, so the
  // outcome can arrive after that element and after the forms, in a segment
  // that a script ends.
  const result = (html) => {
    const block = /<div class="lookup-result[^>]*data-lookup=[\s\S]*?(?=<form|<script)/.exec(html)?.[0];
    if (block === undefined) throw new Error("no rendered lookup outcome");
    return text(block);
  };
  t = result(r.html);
  check(
    "UNKNOWN: a clear status, not an error, that claims nothing more",
    outcome(r.html) === "UNKNOWN" &&
      t.includes("Transaction not known to this node") &&
      t.includes("may still be pending") &&
      t.includes("may never have existed") &&
      t.includes(`>${UNKNOWN_HASH}</code>`) &&
      /role="status" data-lookup="UNKNOWN"/.test(r.html) &&
      !t.includes('role="alert"') &&
      !r.html.includes('href="/block/'),
  );

  f = await find(`hash=${INCONSISTENT_HASH}`);
  check("INDEX_INCONSISTENT: goes back to the form, for the same hash", f.status === 303 && f.to === `/transactions?hash=${INCONSISTENT_HASH}`);
  const failures = {
    [INCONSISTENT_HASH]: ["INDEX_INCONSISTENT", "The node reports inconsistent data"],
    [CORRUPT_HASH]: ["INDEX_CORRUPT", "The node reports damaged data"],
    [STORAGE_HASH]: ["STORAGE_UNAVAILABLE", "The node could not read its storage"],
    [FALSE_HASH]: ["CONTRADICTED", "The node&#x27;s answers do not agree"],
  };
  check("four failures are checked", Object.keys(failures).length === 4);
  for (const [hash, [state, title]] of Object.entries(failures)) {
    r = await page(`/transactions?hash=${hash}`);
    t = result(r.html);
    check(
      `${state}: its own error, never "unknown", no location and no node text`,
      outcome(r.html) === state &&
        t.includes(title) &&
        t.includes('role="alert"') &&
        !t.includes("not known to this node") &&
        !r.html.includes('href="/block/') &&
        !r.html.includes("10.0.0.5") &&
        !r.html.includes("secret"),
      `${outcome(r.html)}`,
    );
  }
  check("the server log names the reason, and never the node's text", explorer.log().includes("get_transaction_location rpc-error -32603 INDEX_INCONSISTENT") && !explorer.log().includes("10.0.0.5"));
  node.lookup = false;
  r = await page(`/transactions?hash=${TX_HASHES[0]}`);
  check("a node without the method: says lookup is not supported, never unknown", outcome(r.html) === "LOOKUP_UNSUPPORTED" && text(r.html).includes("Lookup by hash not supported by this node"));
  node.lookup = true;

  // Malformed: explained, and never sent to the node.
  seen.length = 0;
  const malformed = [
    ["hash=", ""],
    ["hash=abc", "abc"],
    [`hash=${TX_HASHES[0].slice(2)}`, TX_HASHES[0].slice(2)],
    [`hash=0x${TX_HASHES[0].slice(2).toUpperCase()}`, "0x" + TX_HASHES[0].slice(2).toUpperCase()],
    // Cutting an over-long value must not make a valid hash of it.
    [`hash=${TX_HASHES[0]}${"f".repeat(100)}`, TX_HASHES[0] + "f".repeat(14)],
    [`hash=${TX_HASHES[0]}&hash=${TX_HASHES[1]}`, ""],
  ];
  for (const [query, echo] of malformed) {
    f = await find(query);
    const p = await page(f.to);
    check(
      `malformed (${query.slice(0, 24)}…): back to the form, which explains`,
      f.status === 303 && f.to === `/transactions?hash=${echo}` && text(p.html).includes("A transaction hash is 0x followed by exactly 64 characters") && !p.html.includes("data-lookup"),
      f.to,
    );
  }
  check("malformed: no lookup reached the node", !seen.includes("get_transaction_location"));
  f = await find(`hash=%20${TX_HASHES[0]}%20`);
  check("a hash pasted with spaces around it is found", f.to === `/block/2/tx/0?block=${HASH(2n)}`);
  r = await page("/transactions?hash=%3Cscript%3Ealert(1)%3C%2Fscript%3E");
  check("a hash that is markup is not rendered as markup", !r.html.includes("<script>alert(1)"));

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
  check("no node message text reached a page", !r.html.includes("internal backend error"));

  // A genesis hash the node's chain information contradicts: block 0's hash
  // cannot be established, and nothing stands in for it.
  node.genesis = HASH(99n);
  await wait(2_100); // the recent-blocks cache (lib/cache.ts) expires
  r = await page("/block/0");
  t = text(r.html);
  check("/block/0 with a contradicted genesis hash shows Hash unavailable", t.includes("Hash unavailable") && !r.html.includes(HASH(0n)) && t.includes("did not agree"));
  r = await page("/");
  t = text(r.html);
  check("/ shows Hash unavailable for block 0, never its state root", t.includes("Hash unavailable") && !r.html.includes(STATE(0n)));
  node.genesis = HASH(0n);

  // Too many reads at once: the process-wide limiter (2 running, 8 waiting)
  // refuses the excess at once, and those pages say the Explorer is busy.
  node.delayMs = 100;
  const burst = await Promise.all(Array.from({ length: 14 }, () => page("/block/1")));
  node.delayMs = 0;
  const busy = burst.filter((p) => text(p.html).includes("Explorer busy")).length;
  const served = burst.filter((p) => text(p.html).includes("Block #1")).length;
  check(`a burst of 14 reads: some served, the excess busy (${served} served, ${busy} busy)`, busy > 0 && served > 0 && busy + served === 14);
  check("busy pages carry no internal detail", burst.every((p) => !/127\.0\.0\.1|MBONGO_|-32603/.test(text(p.html))));

  const forbidden = seen.filter((m) => !READ.has(m));
  check("only allow-listed read methods reached the node", seen.length > 0 && forbidden.length === 0, forbidden.join(","));

  // EXP-4A2: transaction hashing stays on the server, and so does the SDK's
  // RPC client (EXP-4B3: its method name, and one of its messages). Each marker is a string
  // of the hashing code (the SDK's transaction encoder, its task-id domain, and
  // the Explorer's own hash check). It must be found in the server build, so
  // the scan can find it, and must be absent from what is sent to browsers.
  const MARKERS = ["unknown transaction type", "mbongo:compute-task:v1", "transactionHash returned", "get_transaction_location", "is not the hash that was asked for"];
  const scan = (dir) => {
    const hits = new Map(MARKERS.map((m) => [m, 0]));
    const walk = (d) => {
      for (const e of readdirSync(d, { withFileTypes: true })) {
        const p = path.join(d, e.name);
        if (e.isDirectory()) walk(p);
        else if (/\.(js|mjs|cjs|json|html|rsc|txt)$/.test(e.name)) {
          const body = readFileSync(p, "utf8");
          for (const m of MARKERS) if (body.includes(m)) hits.set(m, hits.get(m) + 1);
        }
      }
    };
    walk(dir);
    return hits;
  };
  const inServer = scan(path.join(DIR, ".next", "server"));
  const inStatic = scan(path.join(DIR, ".next", "static"));
  check(
    `the ${MARKERS.length} server-only markers are in the server build, and none in browser assets`,
    MARKERS.length === 5 && MARKERS.every((m) => inServer.get(m) > 0 && inStatic.get(m) === 0),
    JSON.stringify({ server: [...inServer], static: [...inStatic] }),
  );

  // ── Node down ───────────────────────────────────────────────────────────
  await new Promise((res) => stub.close(res));
  stub.closeAllConnections?.();
  r = await page("/block/1");
  check("/block/1 with the node down is unavailable", text(r.html).includes("Node unavailable"));
  // The recent-blocks and identity caches hold good answers for up to 2 s:
  // wait that out, so the page has to ask the node again.
  await wait(2_100);
  r = await page("/");
  check("/ with the node down is unavailable", text(r.html).includes("Node unavailable") && badge(r.html) === "UNAVAILABLE");
  r = await page("/blocks");
  check("/blocks with the node down is unavailable", text(r.html).includes("Node unavailable"));
  r = await page("/block/2/tx/0");
  check("/block/2/tx/0 with the node down is unavailable", text(r.html).includes("Node unavailable"));
  r = await page(`/transactions?hash=${TX_HASHES[0]}`);
  check("a lookup with the node down is unavailable, never unknown", outcome(r.html) === "NODE_UNAVAILABLE" && text(r.html).includes("Node unavailable"));
  await explorer.stop();
  explorer = undefined;
  await new Promise((r) => stub.listen(Number(new URL(stubUrl).port), "127.0.0.1", r));

  // ── The other identity states, each on a fresh process ──────────────────
  const scenarios = [
    { name: "no identity configured", env: {}, status: "UNVERIFIED", label: "Unverified", producer: "Matches declared authority" },
    { name: "another chain id configured", env: { MBONGO_EXPECTED_CHAIN_ID: H("3f") }, status: "MISMATCH", label: "Chain mismatch", producer: "Authority unavailable" },
    { name: "a malformed chain id configured", env: { MBONGO_EXPECTED_CHAIN_ID: "0x1234" }, status: "MISCONFIGURED", label: "Configuration error", producer: "Authority unavailable" },
  ];
  for (const s of scenarios) {
    explorer = await startExplorer(s.env);
    console.log(` ${s.name}`);
    r = await page("/");
    t = text(r.html);
    check(`/ badge is ${s.label}`, badge(r.html) === s.status && t.includes(s.label));
    check(`/ is never Verified here`, !t.includes(">Verified<") && !r.html.includes("badge-ok"));
    if (s.status === "MISMATCH") check("/ warns that the node is on another chain", t.includes("not on the configured network"));
    if (s.status === "MISCONFIGURED") {
      check("/ names no configuration value or variable", !r.html.includes("0x1234") && !r.html.includes("MBONGO_"));
      check("/ is not reported as a mismatch", !t.includes("Chain mismatch"));
    }
    r = await page("/block/3");
    check(`/block/3 producer check: ${s.producer}`, text(r.html).includes(s.producer));
    if (s.status === "MISMATCH") {
      r = await page("/block/2/tx/0");
      check("/block/2/tx/0 warns that the transaction is from another chain", text(r.html).includes("The transaction below is the node"));
      r = await page(`/transactions?hash=${TX_HASHES[0]}`);
      check("a lookup answered for another chain gives no location", outcome(r.html) === "OTHER_NETWORK" && text(r.html).includes("The node is on another network") && !r.html.includes('href="/block/2'));
    }
    if (s.status === "MISCONFIGURED") {
      seen.length = 0;
      r = await page(`/transactions?hash=${TX_HASHES[0]}`);
      check("a lookup with a malformed configuration asks the node nothing about it", outcome(r.html) === "MISCONFIGURED" && !seen.includes("get_transaction_location"));
    }
    await explorer.stop();
    explorer = undefined;
  }

  const forbiddenAll = seen.filter((m) => !READ.has(m));
  check("across every scenario, only read methods reached the node", forbiddenAll.length === 0, forbiddenAll.join(","));
} finally {
  await explorer?.stop();
  stub.close();
}

console.log(failed ? `\nexplorer route check FAILED (${failed} of ${checks})` : `\nexplorer route check passed (${checks} checks)`);
process.exit(failed ? 1 : 0);
