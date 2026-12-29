// Rendered-layout regression check (EXP-2-FIX-1): the built Explorer (`npm run
// build` first), served by `next start` against a local stub node, measured in
// a real headless Chromium at 375, 640, 768 and 1280 px.
//
// No browser-testing dependency: the system Chrome, Chromium or Edge is driven
// over the DevTools protocol on a pipe (--remote-debugging-pipe), which needs
// neither a WebSocket client nor a download. Set CHROME_PATH to choose the
// browser. With LAYOUT_REQUIRE_BROWSER=1 (CI), a missing browser is a failure,
// never a skip. With LAYOUT_SCREENSHOTS_DIR set, it also saves a screenshot of
// each page at each width there, for review; nothing is saved by default.
//
// For /, /blocks and /block/3, at each width, it checks that:
// - the document is no wider than the viewport;
// - a table wider than its region scrolls inside that region;
// - no hash or other value pushes the page wider than the viewport;
// - the screen-reader texts (caption, copy-button live regions) are present,
//   clipped rather than removed, and inside the page;
// - keyboard focus shows a visible outline;
// - no detail label overlaps its value, and no label is clipped;
// - on transaction pages (EXP-4A2), the full transaction hash is rendered and
//   readable with a labelled copy control, or shown as unavailable.

import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const PORT = Number(process.env.EXPLORER_LAYOUT_PORT ?? 27392);
const WIDTHS = [375, 640, 768, 1280];
// EXP-3: block 2 carries the shared rpc_v0.3 fixture's three transactions.
const RPC_V3 = JSON.parse(readFileSync(new URL("../../test-vectors/rpc/compute-task-rpc-v3.json", import.meta.url), "utf8"));
const TX_FIXTURE = RPC_V3.block.object.body.transactions;
const TX_FIXTURE_JSON = JSON.stringify(TX_FIXTURE);
// EXP-4A2: block 1 carries one ComputeTask with a payload version the SDK does
// not implement, so its detail page shows the hash as unavailable.
const UNSUPPORTED_JSON = JSON.stringify([{ ...TX_FIXTURE[1], payload: { ComputeTask: { ...TX_FIXTURE[1].payload.ComputeTask, version: 2 } } }]);
// The transaction detail pages, and the transaction hash each must show.
const TX_PAGES = {
  "/block/2/tx/1": "0x" + RPC_V3.block.expected.transaction_hashes[1],
  "/block/2/tx/2": "0x" + RPC_V3.block.expected.transaction_hashes[2],
  "/block/1/tx/0": null,
};
// EXP-4B3: a lookup by hash, and the outcome each page must show.
const LOOKUPS = {
  ["/transactions?hash=0x" + RPC_V3.block.expected.transaction_hashes[2]]: "INCLUDED",
  ["/transactions?hash=0x" + "5e".repeat(32)]: "UNKNOWN",
  ["/transactions?hash=0x" + "e1".repeat(32)]: "INDEX_INCONSISTENT",
};
const PAGES = ["/", "/blocks", "/block/3", "/block/2", "/block/2/tx/1", "/block/2/tx/2", "/block/1/tx/0", "/transactions", ...Object.keys(LOOKUPS)];
const TIP = 3n;
// Once per run, /transactions is loaded with a slow identity that is no longer
// in the Explorer's cache (2 s, lib/cache.ts). React then shows the header's
// network badge some 100 to 300 ms after the load event. It used to happen by
// chance, on whichever page the cache expired, and failed one run in a while.
const SLOW = { page: "/transactions", width: WIDTHS[0], identityMs: 150, cacheMs: 2_100 };
let identityDelayMs = 0;

// ── Stub node: a consistent four-block chain with full-length values ─────
const H = (b) => "0x" + b.repeat(32);
const HASH = (h) => "0x" + "ab" + BigInt(h).toString(16).padStart(62, "0");
const STATE = (h) => "0x" + "5e" + BigInt(h).toString(16).padStart(62, "0");
const block = (h) =>
  `{"header":{"parent_hash":"${h === 0n ? H("00") : HASH(h - 1n)}","state_root":"${STATE(h)}","transactions_root":"${H("22")}","timestamp":${h === 0n ? 0 : 1_700_000_000n + h},"height":${h},"producer":"${H("33")}"},"body":{"transactions":${h === 2n ? TX_FIXTURE_JSON : h === 1n ? UNSUPPORTED_JSON : "[]"}},"producer_signature":"0x${"44".repeat(64)}"}`;
const stub = createServer((req, res) => {
  let body = "";
  req.on("data", (c) => (body += c));
  req.on("end", () => {
    const m = /"method":"([^"]*)"/.exec(body)?.[1] ?? "?";
    const id = /"id":(\d+)/.exec(body)?.[1] ?? "null";
    const h = /"height":(\d+)/.exec(body)?.[1];
    let payload;
    if (m === "get_block_height") payload = `"result":${TIP}`;
    else if (m === "get_latest_block_hash") payload = `"result":"${HASH(TIP)}"`;
    else if (m === "get_chain_info") payload = `"result":{"chain_id":"${H("2f")}","genesis_hash":"${HASH(0n)}","authorities":["${H("33")}"]}`;
    else if (m === "get_block_by_height" && h !== undefined && BigInt(h) <= TIP) payload = `"result":${block(BigInt(h))}`;
    else if (m === "get_transaction_location") {
      const hash = /"hash":"(0x[0-9a-f]{64})"/.exec(body)?.[1];
      const head = `"transaction_hash":"${hash}","chain_id":"${H("2f")}"`;
      const position = RPC_V3.block.expected.transaction_hashes.indexOf(hash.slice(2));
      if (hash === H("e1")) payload = `"error":{"code":-32603,"message":"x","data":{"reason":"INDEX_INCONSISTENT"}}`;
      else if (position < 0) payload = `"result":{"status":"UNKNOWN",${head}}`;
      else payload = `"result":{"status":"INCLUDED",${head},"block_height":2,"block_hash":"${HASH(2n)}","position":${position}}`;
    } else payload = `"error":{"code":-32603,"message":"not found"}`;
    const answer = () => {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(`{"jsonrpc":"2.0","id":${id},${payload}}`);
    };
    if (m === "get_chain_info" && identityDelayMs > 0) setTimeout(answer, identityDelayMs);
    else answer();
  });
});

// ── Browser ──────────────────────────────────────────────────────────────
function findBrowser() {
  if (process.env.CHROME_PATH) return existsSync(process.env.CHROME_PATH) ? process.env.CHROME_PATH : undefined;
  const candidates =
    process.platform === "win32"
      ? [
          "C:/Program Files/Google/Chrome/Application/chrome.exe",
          "C:/Program Files (x86)/Google/Chrome/Application/chrome.exe",
          "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
        ]
      : process.platform === "darwin"
        ? ["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"]
        : ["/usr/bin/google-chrome", "/usr/bin/google-chrome-stable", "/usr/bin/chromium", "/usr/bin/chromium-browser"];
  return candidates.find((p) => existsSync(p));
}

/** A DevTools-protocol client over the browser's pipe (fd 3 in, fd 4 out). */
function cdp(child) {
  const pending = new Map();
  const listeners = [];
  let nextId = 1;
  let buffer = "";
  child.stdio[4].on("data", (chunk) => {
    buffer += chunk.toString("utf8");
    let end;
    while ((end = buffer.indexOf("\0")) !== -1) {
      const msg = JSON.parse(buffer.slice(0, end));
      buffer = buffer.slice(end + 1);
      if (msg.id !== undefined && pending.has(msg.id)) {
        const { resolve, reject } = pending.get(msg.id);
        pending.delete(msg.id);
        msg.error ? reject(new Error(`${msg.error.message} (${msg.error.code})`)) : resolve(msg.result);
      } else {
        for (const l of [...listeners]) l(msg);
      }
    }
  });
  const send = (method, params = {}, sessionId) =>
    new Promise((resolve, reject) => {
      const id = nextId++;
      pending.set(id, { resolve, reject });
      child.stdio[3].write(JSON.stringify({ id, method, params, ...(sessionId ? { sessionId } : {}) }) + "\0");
    });
  const once = (method, sessionId, timeoutMs = 15_000) =>
    new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error(`timed out waiting for ${method}`)), timeoutMs);
      const l = (msg) => {
        if (msg.method === method && msg.sessionId === sessionId) {
          clearTimeout(timer);
          listeners.splice(listeners.indexOf(l), 1);
          resolve(msg.params);
        }
      };
      listeners.push(l);
    });
  return { send, once };
}

// Runs in the page: waits for the streamed content, then measures. Two parts are
// streamed separately: the page's content in main, and the network badge in the
// header, which holds the only screen-reader text of /transactions. The badge is
// recognised by data-identity and not by that text, so a badge without the text
// still fails the check on it.
const MEASURE = `(async () => {
  const deadline = Date.now() + 10000;
  const ready = () => {
    const m = document.querySelector("main");
    const target = m && m.querySelector(".table-scroll, .detail-table, .error-card, .lookup-form");
    return target && target.getBoundingClientRect().width > 0 && !document.querySelector("main [hidden] .table-scroll, main [hidden] .detail-table");
  };
  const badge = () => document.querySelector("header [data-identity]");
  while (!ready() || !badge()) {
    if (Date.now() > deadline) return { error: ready() ? "the header's network badge never rendered" : "content never rendered" };
    await new Promise((r) => setTimeout(r, 50));
  }
  await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
  const vw = document.documentElement.clientWidth;
  const rect = (e) => e.getBoundingClientRect();
  const out = { vw, docScrollWidth: document.documentElement.scrollWidth, bodyScrollWidth: document.body.scrollWidth };
  // Tables: each wide table scrolls inside its own region.
  out.tables = [...document.querySelectorAll("main .table-scroll")].map((t) => ({
    overflowX: getComputedStyle(t).overflowX,
    position: getComputedStyle(t).position,
    regionWidth: Math.round(t.clientWidth),
    contentWidth: t.scrollWidth,
    rightEdge: Math.round(rect(t).right),
  }));
  // Values outside scroll regions must stay inside the viewport.
  out.valuesOutside = [...document.querySelectorAll("main code, main .detail-value, main .stat-card")]
    .filter((e) => !e.closest(".table-scroll") && rect(e).right > vw + 0.5)
    .map((e) => e.className + ":" + Math.round(rect(e).right));
  // Screen-reader texts: present, clipped (not display:none or hidden), inside the page.
  const sr = [...document.querySelectorAll("main .sr-only, header .sr-only")];
  out.srCount = sr.length;
  out.srRemoved = sr.filter((e) => { const s = getComputedStyle(e); return s.display === "none" || s.visibility === "hidden"; }).length;
  out.srNotClipped = sr.filter((e) => { const s = getComputedStyle(e); return s.position !== "absolute" || s.overflow !== "hidden" || !(s.clip.startsWith("rect(0") ); }).length;
  // Inside a table, an absolutely positioned text must be contained by the
  // table's own scroll region (its offsetParent), so it scrolls with the table
  // instead of widening the page. Elsewhere it must lie within the viewport.
  out.srEscaping = sr.filter((e) => {
    const region = e.closest(".table-scroll");
    return region ? e.offsetParent !== region : rect(e).right > vw + 0.5;
  }).length;
  out.srInTables = sr.filter((e) => e.closest(".table-scroll")).length;
  out.copyButtons = document.querySelectorAll("main .copy-button").length;
  out.copyButtonsLabelled = [...document.querySelectorAll("main .copy-button")].filter((b) => (b.getAttribute("aria-label") || "").startsWith("Copy ")).length;
  out.captions = [...document.querySelectorAll("main .table-scroll caption")].filter((c) => c.textContent.trim().length > 0).length;
  // EXP-4A2: the transaction hash row. Its full value must be rendered and
  // readable: every character inside the viewport, none clipped by its box.
  const txHash = document.querySelector("main [data-tx-hash]");
  if (txHash) {
    const code = txHash.querySelector("code");
    const copy = txHash.querySelector(".copy-button");
    out.txHash = {
      state: txHash.dataset.txHash,
      text: code ? code.textContent : txHash.textContent.trim(),
      visible: code ? code.clientWidth > 0 && code.scrollWidth <= code.clientWidth + 0.5 && rect(code).right <= vw + 0.5 && rect(code).left >= -0.5 : false,
      copyLabel: copy ? copy.getAttribute("aria-label") : null,
      copyFocusable: copy ? copy.tabIndex >= 0 && !copy.disabled : false,
    };
  }
  const looked = document.querySelector("main [data-lookup]");
  out.lookup = looked ? { state: looked.dataset.lookup, right: rect(looked).right, height: rect(looked).height } : null;
  // Detail rows: the label's text never reaches its value, and no label is
  // clipped. The text is measured, not the label's box, which is wider than
  // a short label. Side by side, the text must clear the value by 8px; stacked,
  // the value must start below the text.
  out.detailRows = [...document.querySelectorAll("main .detail-row")].map((r) => {
    const l = r.querySelector(".detail-label"), v = r.querySelector(".detail-value");
    const range = document.createRange();
    range.selectNodeContents(l);
    const text = range.getBoundingClientRect(), b = rect(v);
    const sideBySide = text.top < b.bottom && b.top < text.bottom;
    const gap = sideBySide ? b.left - text.right : b.top - text.bottom;
    return { label: l.textContent, layout: sideBySide ? "row" : "stacked", gap: Math.round(gap * 10) / 10, clipped: l.scrollWidth > l.clientWidth + 0.5, valueRight: Math.round(b.right) };
  });
  return out;
})()`;

const FOCUS = `(() => { const a = document.activeElement; const s = getComputedStyle(a); return { tag: a.tagName, text: (a.textContent || "").trim().slice(0, 30), outlineStyle: s.outlineStyle, outlineWidth: parseFloat(s.outlineWidth) || 0 }; })()`;

let failed = 0;
let checks = 0;
function check(label, ok, detail = "") {
  checks++;
  console.log(`  ${ok ? "ok  " : "FAIL"} ${label}${ok || !detail ? "" : " -- " + detail}`);
  if (!ok) failed++;
}

const browserPath = findBrowser();
if (!browserPath) {
  const msg = "no Chrome, Chromium or Edge found; set CHROME_PATH";
  if (process.env.LAYOUT_REQUIRE_BROWSER === "1") {
    console.error("explorer layout check FAILED: " + msg);
    process.exit(1);
  }
  console.log("explorer layout check SKIPPED (not passed): " + msg);
  process.exit(0);
}

await new Promise((r) => stub.listen(0, "127.0.0.1", r));
const stubUrl = `http://127.0.0.1:${stub.address().port}`;
const next = spawn(
  process.execPath,
  [path.join(DIR, "node_modules", "next", "dist", "bin", "next"), "start", "-p", String(PORT), "-H", "127.0.0.1"],
  { cwd: DIR, env: { ...process.env, MBONGO_RPC_URL: stubUrl, MBONGO_EXPECTED_CHAIN_ID: H("2f"), MBONGO_EXPECTED_GENESIS_HASH: "" }, stdio: ["ignore", "pipe", "pipe"] },
);
let serverLog = "";
next.stdout.on("data", (d) => (serverLog += d));
next.stderr.on("data", (d) => (serverLog += d));
const nextExited = new Promise((r) => next.once("exit", r));

const profile = mkdtempSync(path.join(tmpdir(), "explorer-layout-"));
const args = [
  "--headless=new",
  "--remote-debugging-pipe",
  "--no-first-run",
  "--no-default-browser-check",
  "--disable-extensions",
  "--disable-gpu",
  "--hide-scrollbars",
  `--user-data-dir=${profile}`,
];
// GitHub's Linux runners do not allow Chrome's user-namespace sandbox.
if (process.platform === "linux" && process.env.CI) args.push("--no-sandbox");
const browser = spawn(browserPath, args, { stdio: ["ignore", "ignore", "pipe", "pipe", "pipe"] });
const browserExited = new Promise((r) => browser.once("exit", r));
const base = `http://127.0.0.1:${PORT}`;

try {
  const deadline = Date.now() + 60_000;
  for (;;) {
    try {
      if ((await fetch(base + "/")).status === 200) break;
    } catch {}
    if (Date.now() > deadline) throw new Error("next start did not come up:\n" + serverLog);
    await new Promise((r) => setTimeout(r, 300));
  }
  const { send, once } = cdp(browser);
  const version = await send("Browser.getVersion");
  console.log(`explorer layout check (${version.product}, next start on ${PORT}, stub node at tip ${TIP})`);
  const { targetId } = await send("Target.createTarget", { url: "about:blank" });
  const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
  await send("Page.enable", {}, sessionId);
  await send("Runtime.enable", {}, sessionId);
  const evaluate = async (expression) => {
    const r = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }, sessionId);
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.text + " " + (r.exceptionDetails.exception?.description ?? ""));
    return r.result.value;
  };

  for (const width of WIDTHS) {
    await send("Emulation.setDeviceMetricsOverride", { width, height: 900, deviceScaleFactor: 1, mobile: width < 768 }, sessionId);
    for (const p of PAGES) {
      const slow = p === SLOW.page && width === SLOW.width;
      if (slow) await new Promise((r) => setTimeout(r, SLOW.cacheMs));
      identityDelayMs = slow ? SLOW.identityMs : 0;
      const loaded = once("Page.loadEventFired", sessionId);
      await send("Page.navigate", { url: base + p }, sessionId);
      await loaded;
      const m = await evaluate(MEASURE);
      const at = `${p} @${width}`;
      if (m.error) {
        check(`${at}: page rendered`, false, m.error);
        continue;
      }
      if (process.env.LAYOUT_SCREENSHOTS_DIR) {
        mkdirSync(process.env.LAYOUT_SCREENSHOTS_DIR, { recursive: true });
        const shot = await send("Page.captureScreenshot", { format: "png", captureBeyondViewport: true }, sessionId);
        const name = (p === "/" ? "overview" : p in LOOKUPS ? "lookup-" + LOOKUPS[p].toLowerCase() : p.slice(1).split("/").join("-")) + "-" + width + ".png";
        writeFileSync(path.join(process.env.LAYOUT_SCREENSHOTS_DIR, name), Buffer.from(shot.data, "base64"));
      }
      console.log(`  ${at}: document ${m.docScrollWidth}px in a ${m.vw}px viewport` + (m.tables.length ? `; table ${m.tables[0].contentWidth}px in a ${m.tables[0].regionWidth}px region` : ""));
      check(`${at}: the document is no wider than the viewport`, m.docScrollWidth <= m.vw && m.bodyScrollWidth <= m.vw, `${m.docScrollWidth} > ${m.vw}`);
      for (const t of m.tables) {
        check(`${at}: the table region scrolls sideways and stays inside the viewport`, t.overflowX === "auto" && t.rightEdge <= m.vw, JSON.stringify(t));
        if (t.contentWidth > t.regionWidth) check(`${at}: the wider table scrolls inside its region`, t.contentWidth > t.regionWidth && t.overflowX === "auto");
      }
      check(`${at}: no hash or value outside a table passes the viewport edge`, m.valuesOutside.length === 0, m.valuesOutside.join(", "));
      check(
        `${at}: screen-reader texts are present, clipped (not removed), and contained (${m.srCount}, ${m.srInTables} in tables)`,
        m.srCount > 0 && m.srRemoved === 0 && m.srNotClipped === 0 && m.srEscaping === 0,
        JSON.stringify({ removed: m.srRemoved, notClipped: m.srNotClipped, escaping: m.srEscaping }),
      );
      // Pages that show hashes must have copy buttons; on any page, every copy button is labelled.
      const needsCopy = p !== "/transactions" && LOOKUPS[p] !== "INDEX_INCONSISTENT";
      check(`${at}: every copy button is labelled (${m.copyButtons})`, (!needsCopy || m.copyButtons > 0) && m.copyButtonsLabelled === m.copyButtons);
      if (m.tables.length) check(`${at}: the table has a caption`, m.captions === m.tables.length);
      check(
        `${at}: the lookup outcome is ${LOOKUPS[p] ?? "absent"}${p in LOOKUPS ? ", inside the viewport" : ""}`,
        p in LOOKUPS ? m.lookup?.state === LOOKUPS[p] && m.lookup.height > 0 && m.lookup.right <= m.vw + 0.5 : m.lookup === null,
        JSON.stringify(m.lookup),
      );
      if (p in TX_PAGES) {
        const want = TX_PAGES[p];
        const h = m.txHash;
        if (want === null) {
          check(`${at}: the transaction hash is shown as unavailable, with nothing in its place`, h?.state === "UNAVAILABLE" && h.text === "Hash unavailable" && h.copyLabel === null, JSON.stringify(h));
        } else {
          check(
            `${at}: the full transaction hash is rendered, readable, with a labelled focusable copy control`,
            h?.state === "OK" && h.text === want && h.visible && h.copyLabel === "Copy transaction hash" && h.copyFocusable,
            JSON.stringify(h),
          );
        }
      }
      if (m.detailRows.length) {
        const bad = m.detailRows.filter((r) => r.gap < (r.layout === "row" ? 8 : 0) || r.clipped || r.valueRight > m.vw + 0.5);
        const layouts = [...new Set(m.detailRows.map((r) => r.layout))].join("/");
        check(`${at}: ${m.detailRows.length} detail labels (${layouts}) clear their values, none clipped`, bad.length === 0, JSON.stringify(bad));
      }
      // Keyboard: the first Tab reaches the skip link, the next ones the header links.
      const outlines = [];
      for (let i = 0; i < 3; i++) {
        await send("Input.dispatchKeyEvent", { type: "keyDown", key: "Tab", code: "Tab", windowsVirtualKeyCode: 9 }, sessionId);
        await send("Input.dispatchKeyEvent", { type: "keyUp", key: "Tab", code: "Tab", windowsVirtualKeyCode: 9 }, sessionId);
        outlines.push(await evaluate(FOCUS));
      }
      check(
        `${at}: keyboard focus shows an outline (${outlines.map((o) => o.text || o.tag).join(" > ")})`,
        outlines.every((o) => o.tag !== "BODY" && o.outlineStyle !== "none" && o.outlineWidth >= 1),
        JSON.stringify(outlines),
      );
    }
  }
} finally {
  browser.kill();
  next.kill();
  stub.close();
  await Promise.race([Promise.all([browserExited, nextExited]), new Promise((r) => setTimeout(r, 5000))]);
  try {
    rmSync(profile, { recursive: true, force: true });
  } catch {}
}

console.log(failed ? `\nexplorer layout check FAILED (${failed} of ${checks})` : `\nexplorer layout check passed (${checks} checks)`);
process.exit(failed ? 1 : 0);
