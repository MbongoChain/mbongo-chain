// EXP-2 Explorer UI: the network badge, the producer check, failure states,
// /blocks pagination against a snapshot tip, the identity cache, and the read-
// only boundary. Pure view logic and data reads only; rendering is checked by
// test/routes.mjs against the built Explorer.
//
// Runs against lib/ compiled to .test-build/ as ESM, with in-process stub
// nodes and the shared chain-info vector. No real node is contacted.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

import * as rpc from "../.test-build/lib/rpc.js";
import { ConcurrencyLimiter } from "../.test-build/lib/limiter.js";
import { BoundedCache } from "../.test-build/lib/cache.js";
import { getChainIdentityStatus, identityLookupsInFlight } from "../.test-build/lib/chain.js";
import { BLOCKS_PAGE_SIZE, getBlockPage, getRecentBlocks, MAX_SHARED_WAITERS, sharedReadsInFlight } from "../.test-build/lib/blocks.js";
import { parseExact, stringifyExact } from "../.test-build/lib/exact-json.js";
import {
  blocksHref,
  compareProducer,
  describeFailure,
  failureLogLine,
  identityView,
  IDENTITY_LABELS,
  parseBlocksQuery,
  PRODUCER_LABELS,
} from "../.test-build/lib/view.js";

const CHAIN_INFO = JSON.parse(readFileSync(new URL("../../test-vectors/rpc/chain-info-rpc-v1.json", import.meta.url), "utf8"));
assert.equal(CHAIN_INFO.fixture_version, 1);
const DEV = CHAIN_INFO.chains.dev.result;
const OTHER = CHAIN_INFO.chains.other.result;

const U64_MAX = 2n ** 64n - 1n;
const URL_A = "http://stub-a.test:9944";
const URL_B = "http://stub-b.test:9944";
const ZERO = "0x" + "00".repeat(32);
const H = (h) => "0x" + "ab" + BigInt(h).toString(16).padStart(62, "0");
const STATE = (h) => "0x" + "5e" + BigInt(h).toString(16).padStart(62, "0");
const PRODUCER = DEV.authorities[0];

const blockAt = (h) => ({
  header: {
    parent_hash: h === 0n ? ZERO : H(h - 1n),
    state_root: STATE(h),
    transactions_root: "0x" + "77".repeat(32),
    // Within u64 at any height, including u64::MAX.
    timestamp: h === 0n ? 0n : 1_700_000_000n + (h % 1_000_000n),
    height: h,
    producer: h === 0n ? ZERO : PRODUCER,
  },
  body: { transactions: [] },
  producer_signature: h === 0n ? "0x" + "00".repeat(64) : "0x" + "99".repeat(64),
});

/**
 * A stub node over a consistent chain at `state.tip`, which a test may move.
 * Records every method; counts the calls in flight; can delay each answer.
 */
function stubNode({ tip = 3n, chainInfo = DEV, delayMs = 0 } = {}) {
  const calls = [];
  const state = { tip, inFlight: 0, maxInFlight: 0 };
  const fetch = async (_url, init) => {
    const req = parseExact(init.body);
    calls.push(req.method);
    state.inFlight++;
    state.maxInFlight = Math.max(state.maxInFlight, state.inFlight);
    try {
      if (delayMs) await new Promise((r) => setTimeout(r, delayMs));
      const reply = (result) => new Response(stringifyExact({ jsonrpc: "2.0", result, id: req.id }), { status: 200 });
      const error = () =>
        new Response(stringifyExact({ jsonrpc: "2.0", error: { code: -32603n, message: "x" }, id: req.id }), { status: 500 });
      switch (req.method) {
        case "get_block_height":
          return reply(state.tip);
        case "get_latest_block_hash":
          return reply(H(state.tip));
        case "get_chain_info":
          return reply({ ...chainInfo, genesis_hash: chainInfo === DEV ? H(0n) : chainInfo.genesis_hash });
        case "get_block_by_height":
          return req.params.height <= state.tip ? reply(blockAt(req.params.height)) : error();
        default:
          return error();
      }
    } finally {
      state.inFlight--;
    }
  };
  return { fetch, calls, state };
}

const heightsOf = (page) => page.blocks.map((b) => b.block.header.height);
const VERIFIED = { status: "VERIFIED", genesisChecked: false, chainId: DEV.chain_id, genesisHash: H(0n), authorities: [PRODUCER] };
const UNVERIFIED = { status: "UNVERIFIED", chainId: DEV.chain_id, genesisHash: H(0n), authorities: [PRODUCER] };

// ── 1, 2. Network identity: five states, configuration ───────────────────

test("each of the five identity states has its approved label, and only VERIFIED is green", async () => {
  const env = { MBONGO_EXPECTED_CHAIN_ID: DEV.chain_id };
  const node = stubNode();
  const states = {
    VERIFIED: await getChainIdentityStatus({ url: URL_A, fetch: node.fetch, env, cache: new BoundedCache() }),
    MISMATCH: await getChainIdentityStatus({ url: URL_A, fetch: stubNode({ chainInfo: OTHER }).fetch, env, cache: new BoundedCache() }),
    UNVERIFIED: await getChainIdentityStatus({ url: URL_A, fetch: node.fetch, env: {}, cache: new BoundedCache() }),
    UNAVAILABLE: await getChainIdentityStatus({
      url: URL_A,
      fetch: async () => {
        throw new TypeError("fetch failed");
      },
      env,
      cache: new BoundedCache(),
    }),
    MISCONFIGURED: await getChainIdentityStatus({ url: URL_A, fetch: node.fetch, env: { MBONGO_EXPECTED_CHAIN_ID: "0x12" } }),
  };
  const expected = {
    VERIFIED: "Verified",
    MISMATCH: "Chain mismatch",
    UNVERIFIED: "Unverified",
    UNAVAILABLE: "Node unavailable",
    MISCONFIGURED: "Configuration error",
  };
  assert.equal(Object.keys(states).length, 5);
  assert.deepEqual({ ...IDENTITY_LABELS }, expected);
  const views = Object.entries(states).map(([name, s]) => {
    assert.equal(s.status, name);
    const v = identityView(s);
    assert.equal(v.label, expected[name]);
    assert.ok(v.symbol.length > 0 && v.explanation.length > 0, "a symbol and text, never colour alone");
    return v;
  });
  assert.equal(views.length, 5);
  assert.deepEqual(
    views.filter((v) => v.tone === "ok").map((v) => v.status),
    ["VERIFIED"],
  );
  assert.equal(new Set(views.map((v) => v.symbol)).size, 5, "each state has its own symbol");
  assert.match(identityView({ ...VERIFIED, genesisChecked: true }).explanation, /genesis hash/);
  assert.match(identityView({ status: "UNAVAILABLE", reason: "overloaded" }).explanation, /busy/);
});

test("missing configuration is Unverified; malformed configuration is a Configuration error, distinct from a mismatch", async () => {
  for (const env of [{}, { MBONGO_EXPECTED_CHAIN_ID: "" }]) {
    const s = await getChainIdentityStatus({ url: URL_A, fetch: stubNode().fetch, env, cache: new BoundedCache() });
    assert.equal(identityView(s).label, "Unverified");
    assert.notEqual(identityView(s).tone, "ok", "a node's own identity is never shown as verified");
  }
  const malformed = [
    { MBONGO_EXPECTED_CHAIN_ID: "0xnot-hex" },
    { MBONGO_EXPECTED_CHAIN_ID: DEV.chain_id.slice(0, 18) },
    { MBONGO_EXPECTED_CHAIN_ID: DEV.chain_id, MBONGO_EXPECTED_GENESIS_HASH: "0x1234" },
    { MBONGO_EXPECTED_GENESIS_HASH: DEV.genesis_hash },
  ];
  assert.equal(malformed.length, 4);
  for (const env of malformed) {
    const node = stubNode();
    const s = await getChainIdentityStatus({ url: URL_A, fetch: node.fetch, env, cache: new BoundedCache() });
    const v = identityView(s);
    assert.equal(v.label, "Configuration error", JSON.stringify(env));
    assert.notEqual(v.label, IDENTITY_LABELS.MISMATCH);
    assert.equal(node.calls.length, 0, "the node is not asked");
    for (const value of Object.values(env)) assert.ok(!v.explanation.includes(value), "the configured value is not shown");
    assert.ok(!v.explanation.includes("MBONGO_"), "no variable name on the page");
  }
  const mismatch = identityView({ status: "MISMATCH", field: "genesis_hash", expected: H(1n), reported: H(2n) });
  assert.equal(mismatch.label, "Chain mismatch");
  assert.match(mismatch.explanation, /genesis hash/);
});

// ── 4. Producer against the declared authority ───────────────────────────

test("the producer check: matches, differs, authority unavailable, and genesis", () => {
  assert.deepEqual(Object.values(PRODUCER_LABELS).slice(0, 3), [
    "Matches declared authority",
    "Differs from declared authority",
    "Authority unavailable",
  ]);
  assert.equal(compareProducer(5n, PRODUCER, VERIFIED), "MATCHES");
  assert.equal(compareProducer(5n, PRODUCER, UNVERIFIED), "MATCHES");
  assert.equal(compareProducer(5n, H(77n), VERIFIED), "DIFFERS");
  // A one-byte difference is a difference.
  assert.equal(compareProducer(5n, PRODUCER.slice(0, -1) + (PRODUCER.endsWith("0") ? "1" : "0"), VERIFIED), "DIFFERS");
  const noAuthority = [
    { status: "MISMATCH", field: "chain_id", expected: DEV.chain_id, reported: OTHER.chain_id },
    { status: "UNAVAILABLE", reason: "unavailable" },
    { status: "UNAVAILABLE", reason: "overloaded" },
    { status: "MISCONFIGURED", variable: "MBONGO_EXPECTED_CHAIN_ID" },
    { ...VERIFIED, authorities: [] },
  ];
  assert.equal(noAuthority.length, 5);
  for (const s of noAuthority) assert.equal(compareProducer(5n, PRODUCER, s), "AUTHORITY_UNAVAILABLE", s.status);
  assert.equal(compareProducer(0n, ZERO, VERIFIED), "GENESIS");
  // Never a claim of cryptographic verification.
  for (const label of Object.values(PRODUCER_LABELS)) assert.ok(!/verif|signature valid|cryptograph/i.test(label), label);
});

// ── 7, 8. Failure states ─────────────────────────────────────────────────

test("failures are described by kind: busy, node unavailable, malformed, data unavailable", () => {
  const e = (kind, code) => new rpc.RpcError(kind, "get_block_height", code);
  const cases = [
    ["overloaded", "BUSY", "Explorer busy"],
    ["unavailable", "NODE_UNAVAILABLE", "Node unavailable"],
    ["timeout", "NODE_UNAVAILABLE", "Node unavailable"],
    ["malformed", "MALFORMED", "Malformed response"],
    ["rpc-error", "DATA_UNAVAILABLE", "Data unavailable"],
    ["refused", "DATA_UNAVAILABLE", "Data unavailable"],
  ];
  assert.equal(cases.length, 6);
  for (const [kind, state, title] of cases) {
    const f = describeFailure(e(kind, -32603));
    assert.equal(f.state, state, kind);
    assert.equal(f.title, title, kind);
    assert.ok(!/-32603|http|127\.0\.0\.1|MBONGO_/.test(f.message), "no code, URL or variable in the message");
  }
  assert.equal(describeFailure(new Error("secret detail")).state, "UNEXPECTED");
  assert.ok(!describeFailure(new Error("secret detail")).message.includes("secret"));
  assert.equal(failureLogLine(e("rpc-error", -32603)), "explorer: get_block_height rpc-error -32603");
  assert.equal(failureLogLine(new Error("secret")), "explorer: unexpected failure");
});

test("an overloaded limiter surfaces as the busy state, with nothing sent", async () => {
  const limiter = new ConcurrencyLimiter(1, 0);
  let release;
  const gate = new Promise((r) => (release = r));
  let sent = 0;
  const fetch = async (_u, init) => {
    sent++;
    await gate;
    const req = parseExact(init.body);
    return new Response(stringifyExact({ jsonrpc: "2.0", result: 3n, id: req.id }));
  };
  const first = rpc.getBlockHeight({ url: URL_A, fetch, limiter });
  await new Promise((r) => setTimeout(r, 0));
  const err = await getBlockPage(undefined, 0n, { url: URL_A, fetch, limiter }).catch((x) => x);
  assert.equal(describeFailure(err).state, "BUSY");
  assert.equal(sent, 1, "the refused read sent nothing");
  release();
  assert.equal(await first, 3n);
});

test("a node that is down is Node unavailable on every read", async () => {
  const down = async () => {
    throw new TypeError("fetch failed");
  };
  const o = { url: URL_A, fetch: down, limiter: new ConcurrencyLimiter(2, 8) };
  for (const read of [() => getBlockPage(undefined, 0n, o), () => getRecentBlocks(10, { ...o, cache: new BoundedCache(), env: {} })]) {
    const err = await read().catch((x) => x);
    assert.equal(describeFailure(err).title, "Node unavailable");
  }
  const s = await getChainIdentityStatus({ ...o, env: {}, cache: new BoundedCache() });
  assert.equal(identityView(s).label, "Node unavailable");
});

// ── 9–13. /blocks pagination ─────────────────────────────────────────────

test("pagination at genesis: the last page ends at block 0 and has no older page", async () => {
  assert.equal(BLOCKS_PAGE_SIZE, 20);
  const node = stubNode({ tip: 25n });
  const o = { url: URL_A, fetch: node.fetch, limiter: new ConcurrencyLimiter(2, 8) };
  const p0 = await getBlockPage(undefined, 0n, o);
  assert.equal(p0.status, "OK");
  assert.equal(p0.snapshot, 25n);
  assert.deepEqual(heightsOf(p0), Array.from({ length: 20 }, (_, i) => 25n - BigInt(i)));
  assert.equal(p0.hasOlder, true);
  const p1 = await getBlockPage(25n, 1n, o);
  assert.deepEqual(heightsOf(p1), [5n, 4n, 3n, 2n, 1n, 0n]);
  assert.equal(p1.hasOlder, false);
  assert.equal(p1.blocks.at(-1).hash.status, "OK", "block 0's hash, checked against the genesis hash");
  assert.equal(p1.blocks.at(-1).hash.hash, H(0n));
  assert.deepEqual(await getBlockPage(25n, 2n, o), { status: "OUT_OF_RANGE", snapshot: 25n, currentTip: 25n, page: 2n });
  // A chain of one block: one page, holding block 0.
  const single = await getBlockPage(undefined, 0n, { ...o, fetch: stubNode({ tip: 0n }).fetch });
  assert.deepEqual(heightsOf(single), [0n]);
  assert.equal(single.hasOlder, false);
  assert.equal(single.blocks[0].hash.hash, H(0n));
});

test("pagination near u64::MAX stays exact", async () => {
  const node = stubNode({ tip: U64_MAX });
  const o = { url: URL_A, fetch: node.fetch, limiter: new ConcurrencyLimiter(2, 8) };
  const p0 = await getBlockPage(undefined, 0n, o);
  assert.equal(p0.snapshot, U64_MAX);
  assert.deepEqual(heightsOf(p0), Array.from({ length: 20 }, (_, i) => U64_MAX - BigInt(i)));
  assert.equal(p0.blocks[0].hash.hash, H(U64_MAX), "the tip's hash");
  assert.equal(p0.blocks[1].hash.hash, H(U64_MAX - 1n), "a successor's parent hash");
  const p1 = await getBlockPage(U64_MAX, 1n, o);
  assert.equal(heightsOf(p1)[0], U64_MAX - 20n);
  assert.equal(blocksHref(U64_MAX, 1n), "/blocks?tip=18446744073709551615&page=1");
  // The query is read exactly, and anything past u64 is refused.
  assert.deepEqual(parseBlocksQuery({ tip: "18446744073709551615", page: "18446744073709551615" }), {
    ok: true,
    snapshot: U64_MAX,
    page: U64_MAX,
  });
  assert.equal((await getBlockPage(U64_MAX, U64_MAX, o)).status, "OUT_OF_RANGE");
  // The last page of a chain at u64::MAX: page floor(u64::MAX / 20) holds block 0.
  const last = U64_MAX / 20n;
  assert.equal(U64_MAX - 20n * last, 15n);
  const lp = await getBlockPage(U64_MAX, last, o);
  assert.deepEqual(heightsOf(lp), Array.from({ length: 16 }, (_, i) => 15n - BigInt(i)));
  assert.equal(lp.hasOlder, false);
  for (const bad of [
    { tip: "18446744073709551616" },
    { page: "18446744073709551616" },
    { tip: "-1" },
    { page: "1e3" },
    { page: "0x1" },
    { tip: " 1" },
    { page: ["1", "2"] },
  ]) {
    assert.equal(parseBlocksQuery(bad).ok, false, JSON.stringify(bad));
  }
  assert.deepEqual(parseBlocksQuery({}), { ok: true, snapshot: undefined, page: 0n });
});

test("pagination while the tip advances: no height repeated or skipped, and the newer count is reported", async () => {
  const node = stubNode({ tip: 45n });
  const o = { url: URL_A, fetch: node.fetch, limiter: new ConcurrencyLimiter(2, 8) };
  const p0 = await getBlockPage(undefined, 0n, o);
  const snapshot = p0.snapshot;
  assert.equal(snapshot, 45n);
  node.state.tip = 52n; // seven blocks produced between pages
  const p1 = await getBlockPage(snapshot, 1n, o);
  node.state.tip = 70n;
  const p2 = await getBlockPage(snapshot, 2n, o);
  assert.equal(p1.currentTip, 52n);
  assert.equal(p2.currentTip, 70n);
  const seen = [...heightsOf(p0), ...heightsOf(p1), ...heightsOf(p2)];
  assert.equal(seen.length, 46, "46 blocks, 45 down to 0");
  assert.deepEqual(seen, Array.from({ length: 46 }, (_, i) => 45n - BigInt(i)), "each height exactly once, in order");
  assert.equal(p2.hasOlder, false);
  // Page 0 of the old snapshot, read after the tip moved: its top hash now
  // comes from block 46's parent hash, and is the same hash.
  const again = await getBlockPage(snapshot, 0n, o);
  assert.deepEqual(heightsOf(again), heightsOf(p0));
  assert.equal(again.blocks[0].hash.hash, H(45n));
  // A snapshot above the node's tip is not a page of this node.
  assert.deepEqual(await getBlockPage(71n, 0n, o), { status: "AHEAD", snapshot: 71n, currentTip: 70n });
  // Never more than 20 on any page.
  for (const p of [p0, p1, p2, again]) assert.ok(p.blocks.length <= BLOCKS_PAGE_SIZE);
});

test("a page is read at most 2 at a time, within the 2-running, 8-waiting limiter", async () => {
  const node = stubNode({ tip: 100n, delayMs: 3 });
  const limiter = new ConcurrencyLimiter(2, 8);
  let maxQueued = 0;
  const watch = setInterval(() => (maxQueued = Math.max(maxQueued, limiter.stats().queued)), 1);
  try {
    const p = await getBlockPage(60n, 1n, { url: URL_A, fetch: node.fetch, limiter });
    assert.equal(p.blocks.length, 20);
    assert.deepEqual(heightsOf(p), Array.from({ length: 20 }, (_, i) => 40n - BigInt(i)));
  } finally {
    clearInterval(watch);
  }
  assert.equal(node.state.maxInFlight, 2, "two in flight, never 20");
  assert.ok(maxQueued <= 1, `a page alone never fills the queue (saw ${maxQueued})`);
  // 1 tip read + 20 blocks + block 41 for the top block's hash.
  assert.equal(node.calls.length, 22);
  assert.equal(node.calls.filter((m) => m === "get_block_by_height").length, 21);
  assert.deepEqual(limiter.stats(), { active: 0, queued: 0 });
  assert.equal(rpc.RPC_LIMITER.maxActive, 2);
  assert.equal(rpc.RPC_LIMITER.maxQueued, 8);
});

// ── 3. Hashes, never state roots ─────────────────────────────────────────

test("pages and recent blocks carry block hashes, never state roots", async () => {
  const node = stubNode({ tip: 30n });
  const o = { url: URL_A, fetch: node.fetch, limiter: new ConcurrencyLimiter(2, 8) };
  const recent = await getRecentBlocks(10, { ...o, cache: new BoundedCache(), env: {} });
  const page = await getBlockPage(undefined, 0n, o);
  const all = [...recent.blocks, ...page.blocks];
  assert.equal(all.length, 30);
  for (const { block, hash } of all) {
    assert.equal(hash.status, "OK");
    assert.equal(hash.hash, H(block.header.height));
    assert.notEqual(hash.hash, block.header.state_root);
  }
  // Block 0's stated hash disagrees with the reported genesis hash: that one
  // hash is unavailable, never replaced by the state root; the others stand.
  const otherGenesis = { ...DEV };
  assert.notEqual(otherGenesis.genesis_hash, H(0n));
  const p = await getBlockPage(undefined, 0n, {
    url: URL_A,
    fetch: stubNode({ tip: 5n, chainInfo: otherGenesis }).fetch,
    limiter: new ConcurrencyLimiter(2, 8),
  });
  assert.equal(p.blocks.length, 6);
  assert.deepEqual(p.blocks.at(-1).hash, { status: "HASH_UNAVAILABLE", reason: "inconsistent" });
  assert.deepEqual(p.blocks.slice(0, 5).map((b) => b.hash.status), Array(5).fill("OK"));
});

// ── 14. Identity cache ───────────────────────────────────────────────────

test("the identity cache keeps good answers for 2 s, per endpoint and identity, and never stores failures", async () => {
  let now = 0;
  const cache = new BoundedCache({}, () => now);
  const env = { MBONGO_EXPECTED_CHAIN_ID: DEV.chain_id };
  const node = stubNode();
  const o = { url: URL_A, fetch: node.fetch, env, cache };
  assert.equal((await getChainIdentityStatus(o)).status, "VERIFIED");
  assert.equal((await getChainIdentityStatus(o)).status, "VERIFIED");
  assert.equal(node.calls.length, 1, "the second answer came from the cache");
  now = 1999;
  await getChainIdentityStatus(o);
  assert.equal(node.calls.length, 1);
  now = 2000;
  await getChainIdentityStatus(o);
  assert.equal(node.calls.length, 2, "expired at 2 s");
  // Another endpoint, another identity, or none: separate entries.
  await getChainIdentityStatus({ ...o, url: URL_B });
  await getChainIdentityStatus({ ...o, env: {} });
  await getChainIdentityStatus({ ...o, env: { ...env, MBONGO_EXPECTED_GENESIS_HASH: H(0n) } });
  assert.equal(node.calls.length, 5);
  assert.equal(cache.stats().entries, 4);
  // A cached VERIFIED answer for URL_A never answers for a node at URL_B on another chain.
  const other = stubNode({ chainInfo: OTHER });
  assert.equal((await getChainIdentityStatus({ ...o, url: "http://stub-c.test:9944", fetch: other.fetch })).status, "MISMATCH");

  // MISMATCH, UNAVAILABLE and MISCONFIGURED are never stored.
  const empty = new BoundedCache({}, () => now);
  const mismatch = { url: URL_A, fetch: other.fetch, env, cache: empty };
  await getChainIdentityStatus(mismatch);
  await getChainIdentityStatus(mismatch);
  assert.equal(other.calls.length, 3, "a mismatch is asked again");
  let downCalls = 0;
  const down = async () => {
    downCalls++;
    throw new TypeError("fetch failed");
  };
  await getChainIdentityStatus({ url: URL_A, fetch: down, env, cache: empty });
  await getChainIdentityStatus({ url: URL_A, fetch: down, env, cache: empty });
  assert.equal(downCalls, 2, "an unavailable node is asked again");
  await getChainIdentityStatus({ url: URL_A, fetch: node.fetch, env: { MBONGO_EXPECTED_CHAIN_ID: "0x1" }, cache: empty });
  assert.equal(empty.stats().entries, 0);
  // A malformed answer is not stored either.
  const weird = async (_u, init) => {
    const req = parseExact(init.body);
    return new Response(stringifyExact({ jsonrpc: "2.0", result: { chain_id: "0x12", genesis_hash: H(0n), authorities: [] }, id: req.id }));
  };
  const w = await getChainIdentityStatus({ url: URL_A, fetch: weird, env, cache: empty });
  assert.deepEqual(w, { status: "UNAVAILABLE", reason: "malformed" });
  assert.equal(empty.stats().entries, 0);
  assert.ok(cache.limits.ttlMs <= 2000);
});

// ── 15. Responsive and accessible styles ─────────────────────────────────

test("the stylesheet scrolls tables sideways, has a narrow-screen layout and visible focus", () => {
  const css = readFileSync(new URL("../app/globals.css", import.meta.url), "utf8");
  assert.match(css, /\.table-scroll\s*\{[^}]*overflow-x:\s*auto/);
  assert.match(css, /@media \(max-width: 640px\)/);
  assert.match(css, /:focus-visible/);
  assert.match(css, /\.sr-only\s*\{/);
  assert.match(css, /prefers-reduced-motion/);
});

// ── 16. Read-only ────────────────────────────────────────────────────────

test("the UI's reads send only allow-listed read methods, never a write", async () => {
  const node = stubNode({ tip: 30n });
  const o = { url: URL_A, fetch: node.fetch, limiter: new ConcurrencyLimiter(2, 8) };
  await getBlockPage(undefined, 0n, o);
  await getBlockPage(30n, 1n, o);
  await getRecentBlocks(10, { ...o, cache: new BoundedCache(), env: {} });
  await getChainIdentityStatus({ ...o, env: {}, cache: new BoundedCache() });
  assert.ok(node.calls.length > 40);
  const methods = new Set(node.calls);
  for (const m of methods) assert.ok(rpc.READ_METHODS.includes(m), m);
  assert.ok(!methods.has("submit_transaction") && !methods.has("produce_block"));
});

// ── EXP-2-FIX-2: single-flight identity lookups ──────────────────────────

/**
 * A stub node whose get_chain_info answers are held until `release()`, so
 * concurrent callers really overlap. `answer` decides each answer: a result
 * object, "fail" (network failure), or "hang" (never answers; ends only when
 * the caller's signal aborts). Records every method called.
 */
function heldChainInfo(answer = () => DEV) {
  const calls = [];
  const gates = [];
  const fetch = async (_u, init) => {
    const req = parseExact(init.body);
    calls.push(req.method);
    const a = answer(req);
    if (a === "hang") {
      return new Promise((_, reject) => init.signal.addEventListener("abort", () => reject(init.signal.reason), { once: true }));
    }
    await new Promise((r) => gates.push(r));
    if (a === "fail") throw new TypeError("fetch failed");
    const result = { ...a, genesis_hash: a.genesis_hash === DEV.genesis_hash ? H(0n) : a.genesis_hash };
    return new Response(stringifyExact({ jsonrpc: "2.0", result, id: req.id }), { status: 200 });
  };
  const release = () => gates.splice(0).forEach((g) => g());
  return { fetch, calls, release, held: () => gates.length };
}
const flush = () => new Promise((r) => setImmediate(r));
/** A referenced deadline: keeps Node 20's test runner alive, and fails instead of hanging. */
async function within(promise, ms, label) {
  let timer;
  const deadline = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(`${label} did not settle within ${ms} ms`)), ms);
  });
  try {
    return await Promise.race([promise, deadline]);
  } finally {
    clearTimeout(timer);
  }
}
const CONFIGURED = { MBONGO_EXPECTED_CHAIN_ID: DEV.chain_id };

test("ten concurrent callers with one configuration share one get_chain_info, in one limiter slot", async () => {
  let now = 0;
  const cache = new BoundedCache({}, () => now);
  const limiter = new ConcurrencyLimiter(2, 8);
  const node = heldChainInfo();
  const o = { url: URL_A, fetch: node.fetch, env: CONFIGURED, cache, limiter };
  const callers = Array.from({ length: 10 }, () => getChainIdentityStatus(o));
  await flush();
  assert.equal(node.calls.length, 1, "one underlying request for ten callers");
  assert.equal(identityLookupsInFlight(cache), 1);
  assert.deepEqual(limiter.stats(), { active: 1, queued: 0 }, "one limiter slot, nothing queued");
  node.release();
  const results = await within(Promise.all(callers), 2000, "the shared lookup");
  assert.equal(results.length, 10);
  for (const r of results) {
    assert.deepEqual(r, { status: "VERIFIED", genesisChecked: false, chainId: DEV.chain_id, genesisHash: H(0n), authorities: [...DEV.authorities] });
  }
  assert.equal(identityLookupsInFlight(cache), 0, "removed once settled");
  assert.deepEqual(limiter.stats(), { active: 0, queued: 0 });
  assert.equal(cache.stats().entries, 1, "stored once");
  // Then cached for 2 s, and asked again from 2 s.
  now = 1999;
  await getChainIdentityStatus(o);
  assert.equal(node.calls.length, 1, "a cache hit within 2 s");
  now = 2000;
  const again = getChainIdentityStatus(o);
  await flush();
  assert.equal(node.calls.length, 2, "a new lookup at 2 s");
  node.release();
  assert.equal((await within(again, 2000, "the second lookup")).status, "VERIFIED");
  assert.deepEqual([...new Set(node.calls)], ["get_chain_info"], "only get_chain_info, never a write");
});

test("concurrent lookups never share across endpoints, chain ids, genesis hashes or an unconfigured identity", async () => {
  const cache = new BoundedCache();
  const node = heldChainInfo();
  const at = (url, env) => getChainIdentityStatus({ url, fetch: node.fetch, env, cache, limiter: new ConcurrencyLimiter(2, 8) });
  const lookups = {
    a: at(URL_A, CONFIGURED),
    b: at(URL_B, CONFIGURED),
    otherChain: at(URL_A, { MBONGO_EXPECTED_CHAIN_ID: OTHER.chain_id }),
    withGenesis: at(URL_A, { ...CONFIGURED, MBONGO_EXPECTED_GENESIS_HASH: H(0n) }),
    otherGenesis: at(URL_A, { ...CONFIGURED, MBONGO_EXPECTED_GENESIS_HASH: H(9n) }),
    unconfigured: at(URL_A, {}),
  };
  // A second caller for two of the keys joins its lookup, not another one.
  const joinA = at(URL_A, CONFIGURED);
  const joinUnconfigured = at(URL_A, {});
  await flush();
  assert.equal(node.calls.length, 6, "six distinct keys, six lookups");
  assert.equal(identityLookupsInFlight(cache), 6);
  node.release();
  const entries = await within(Promise.all(Object.entries(lookups).map(async ([k, p]) => [k, await p])), 2000, "the lookups");
  const r = Object.fromEntries(entries);
  assert.equal(r.a.status, "VERIFIED");
  assert.equal(r.b.status, "VERIFIED");
  assert.deepEqual(r.otherChain, { status: "MISMATCH", field: "chain_id", expected: OTHER.chain_id, reported: DEV.chain_id });
  assert.equal(r.withGenesis.status, "VERIFIED");
  assert.equal(r.withGenesis.genesisChecked, true);
  assert.deepEqual(r.otherGenesis, { status: "MISMATCH", field: "genesis_hash", expected: H(9n), reported: H(0n) });
  assert.equal(r.unconfigured.status, "UNVERIFIED", "an unconfigured caller never receives a configured caller's VERIFIED");
  assert.equal((await joinA).status, "VERIFIED");
  assert.equal((await joinUnconfigured).status, "UNVERIFIED");
  assert.equal(identityLookupsInFlight(cache), 0);
  assert.equal(cache.stats().entries, 4, "VERIFIED and UNVERIFIED stored; the two mismatches not");
});

test("a shared MISMATCH is never stored, and a malformed configuration never asks", async () => {
  const cache = new BoundedCache();
  const node = heldChainInfo(() => OTHER);
  const o = { url: URL_A, fetch: node.fetch, env: CONFIGURED, cache, limiter: new ConcurrencyLimiter(2, 8) };
  const callers = Array.from({ length: 3 }, () => getChainIdentityStatus(o));
  await flush();
  assert.equal(node.calls.length, 1);
  node.release();
  for (const r of await within(Promise.all(callers), 2000, "the mismatch")) assert.equal(r.status, "MISMATCH");
  assert.equal(identityLookupsInFlight(cache), 0);
  assert.equal(cache.stats().entries, 0, "a mismatch is not stored");
  const later = getChainIdentityStatus(o);
  await flush();
  assert.equal(node.calls.length, 2, "the next call asks again");
  node.release();
  assert.equal((await within(later, 2000, "the next lookup")).status, "MISMATCH");

  const mis = heldChainInfo();
  const bad = await Promise.all(
    Array.from({ length: 5 }, () => getChainIdentityStatus({ url: URL_A, fetch: mis.fetch, env: { MBONGO_EXPECTED_CHAIN_ID: "0x12" }, cache })),
  );
  assert.ok(bad.every((s) => s.status === "MISCONFIGURED"));
  assert.equal(mis.calls.length, 0, "no request, and no lookup registered");
  assert.equal(identityLookupsInFlight(cache), 0);
});

test("a shared failure (network, timeout, malformed) reaches every waiter, is not stored, and frees the lookup", async () => {
  const cache = new BoundedCache();
  const unhandled = [];
  const onUnhandled = (e) => unhandled.push(e);
  process.on("unhandledRejection", onUnhandled);
  try {
    const cases = [
      { name: "network failure", answer: () => "fail", reason: "unavailable", release: true },
      { name: "timeout", answer: () => "hang", reason: "timeout", release: false, timeoutMs: 60 },
      { name: "malformed answer", answer: () => ({ chain_id: "0x12", genesis_hash: H(0n), authorities: [] }), reason: "malformed", release: true },
    ];
    assert.equal(cases.length, 3);
    for (const c of cases) {
      const node = heldChainInfo(c.answer);
      const o = { url: URL_A, fetch: node.fetch, env: CONFIGURED, cache, limiter: new ConcurrencyLimiter(2, 8), timeoutMs: c.timeoutMs };
      const callers = Array.from({ length: 4 }, () => getChainIdentityStatus(o));
      await flush();
      assert.equal(node.calls.length, 1, `${c.name}: one lookup for four callers`);
      assert.equal(identityLookupsInFlight(cache), 1);
      if (c.release) node.release();
      const results = await within(Promise.all(callers), 2000, c.name);
      for (const r of results) assert.deepEqual(r, { status: "UNAVAILABLE", reason: c.reason }, c.name);
      assert.equal(identityLookupsInFlight(cache), 0, `${c.name}: the lookup is freed`);
      assert.equal(cache.stats().entries, 0, `${c.name}: nothing stored`);
      // The next call starts a fresh lookup.
      const ok = heldChainInfo();
      const fresh = getChainIdentityStatus({ ...o, fetch: ok.fetch, timeoutMs: undefined });
      await flush();
      assert.equal(ok.calls.length, 1, `${c.name}: a fresh lookup after the failure`);
      ok.release();
      assert.equal((await within(fresh, 2000, "the fresh lookup")).status, "VERIFIED");
      cache.clear();
    }
    // A lookup that rejects (a programming error, not an RPC failure): every
    // caller receives the rejection, the entry is freed, nothing is unhandled.
    let reads = 0;
    const throwing = {
      get url() {
        reads++;
        if (reads > 1) throw new Error("boom");
        return URL_A;
      },
      fetch: heldChainInfo().fetch,
      env: CONFIGURED,
      cache,
    };
    const first = getChainIdentityStatus(throwing);
    await assert.rejects(first, /boom/);
    await flush();
    assert.equal(identityLookupsInFlight(cache), 0, "a rejected lookup is freed too");
    await flush();
    await flush();
    assert.equal(unhandled.length, 0, `no unhandled rejection (${unhandled.map(String).join(", ")})`);
  } finally {
    process.off("unhandledRejection", onUnhandled);
  }
});

test("the in-flight registry is bounded by the cache's maxEntries; past it a call is refused without asking", async () => {
  const cache = new BoundedCache({ maxEntries: 3 });
  const node = heldChainInfo();
  const at = (url) => getChainIdentityStatus({ url, fetch: node.fetch, env: CONFIGURED, cache, limiter: new ConcurrencyLimiter(4, 8) });
  const held = ["http://n1.test:9944", "http://n2.test:9944", "http://n3.test:9944"].map(at);
  await flush();
  assert.equal(identityLookupsInFlight(cache), 3);
  assert.deepEqual(await at("http://n4.test:9944"), { status: "UNAVAILABLE", reason: "overloaded" }, "a fourth key is refused");
  assert.equal(node.calls.length, 3, "the refused call sent nothing");
  const join = at("http://n1.test:9944");
  await flush();
  assert.equal(node.calls.length, 3, "a key already in flight still joins its lookup");
  node.release();
  await within(Promise.all([...held, join]), 2000, "the held lookups");
  assert.equal(identityLookupsInFlight(cache), 0);
  const after = at("http://n4.test:9944");
  await flush();
  node.release();
  assert.equal((await within(after, 2000, "the fourth key")).status, "VERIFIED", "admitted once the registry has room");
  // The process-wide bounds are unchanged.
  assert.equal(rpc.RPC_LIMITER.maxActive, 2);
  assert.equal(rpc.RPC_LIMITER.maxQueued, 8);
  assert.equal(rpc.MAX_RPC_RESPONSE_BYTES, 64 * 1024 * 1024);
  assert.deepEqual([...rpc.READ_METHODS], ["ping", "get_block_height", "get_latest_block_hash", "get_block_by_height", "get_chain_info", "get_transaction_location"]);
});

// ── EXP-2-FIX-2B: shared recent-block and page reads ─────────────────────

/**
 * A stub node over a consistent chain whose answers are all held until
 * `release()`. Options: `fail` (network failure), `hang` (never answers;
 * ends when the caller's signal aborts), `malformedAt` (a block with an
 * invalid signature), `genesisHash` (what get_chain_info reports).
 */
function heldBlockNode({ tip = 3n, genesisHash = H(0n), fail, hang, malformedAt } = {}) {
  const calls = [];
  const gates = [];
  const state = { tip };
  const fetch = async (_u, init) => {
    const req = parseExact(init.body);
    calls.push(req.method);
    if (hang?.(req)) {
      return new Promise((_, reject) => init.signal.addEventListener("abort", () => reject(init.signal.reason), { once: true }));
    }
    await new Promise((r) => gates.push(r));
    if (fail?.(req)) throw new TypeError("fetch failed");
    const reply = (result) => new Response(stringifyExact({ jsonrpc: "2.0", result, id: req.id }), { status: 200 });
    switch (req.method) {
      case "get_block_height":
        return reply(state.tip);
      case "get_latest_block_hash":
        return reply(H(state.tip));
      case "get_chain_info":
        return reply({ ...DEV, genesis_hash: genesisHash });
      case "get_block_by_height": {
        const h = req.params.height;
        if (h === malformedAt) return reply({ ...blockAt(h), producer_signature: "0x12" });
        if (h <= state.tip) return reply(blockAt(h));
        return new Response(stringifyExact({ jsonrpc: "2.0", error: { code: -32603n, message: "x" }, id: req.id }), { status: 500 });
      }
      default:
        throw new Error("unexpected method " + req.method);
    }
  };
  return { fetch, calls, state, release: () => gates.splice(0).forEach((g) => g()) };
}
/** Releases held answers step by step until every promise settles. */
async function drain(node, promises, label) {
  let done = false;
  const all = Promise.allSettled(promises).then((r) => {
    done = true;
    return r;
  });
  for (let i = 0; i < 1000 && !done; i++) {
    node.release();
    await flush();
  }
  return within(all, 2000, label);
}
const count = (calls) => calls.reduce((m, c) => ((m[c] = (m[c] ?? 0) + 1), m), {});
const wide = () => new ConcurrencyLimiter(16, 16);

test("ten identical recent-block reads share one read; the result is cached for 2 s and stays exact", async () => {
  let now = 0;
  const cache = new BoundedCache({}, () => now);
  const node = heldBlockNode({ tip: 3n });
  const o = { url: URL_A, fetch: node.fetch, cache, env: CONFIGURED, limiter: wide() };
  const callers = Array.from({ length: 10 }, () => getRecentBlocks(10, o));
  await flush();
  assert.equal(sharedReadsInFlight(cache), 1, "one read in flight for ten callers");
  assert.deepEqual(node.calls, ["get_block_height"], "only the first read started");
  const settled = await drain(node, callers, "the shared read");
  assert.ok(settled.every((r) => r.status === "fulfilled"));
  const results = settled.map((r) => r.value);
  assert.ok(results.every((r) => r === results[0]), "every caller received the same read");
  assert.equal(results[0].tip, 3n);
  assert.deepEqual(results[0].blocks.map((b) => b.block.header.height), [3n, 2n, 1n, 0n]);
  assert.deepEqual(results[0].blocks.map((b) => b.hash.hash), [H(3n), H(2n), H(1n), H(0n)]);
  assert.deepEqual(count(node.calls), { get_block_height: 2, get_block_by_height: 4, get_latest_block_hash: 1, get_chain_info: 1 }, "exactly one read's calls");
  assert.equal(sharedReadsInFlight(cache), 0, "removed once settled");
  assert.equal(cache.stats().entries, 1);
  const before = node.calls.length;
  now = 1999;
  await getRecentBlocks(10, o);
  assert.equal(node.calls.length, before, "a cache hit within 2 s");
  now = 2000;
  const again = getRecentBlocks(10, o);
  await drain(node, [again], "the read after expiry");
  assert.ok(node.calls.length > before, "a new read at 2 s");
  for (const m of new Set(node.calls)) assert.ok(rpc.READ_METHODS.includes(m), m);
});

test("recent-block reads never share across endpoints, identities or counts", async () => {
  const cache = new BoundedCache();
  const node = heldBlockNode({ tip: 3n });
  const read = (url, env, n = 10) => getRecentBlocks(n, { url, fetch: node.fetch, cache, env, limiter: wide() });
  const reads = [
    read(URL_A, CONFIGURED),
    read(URL_B, CONFIGURED),
    read(URL_A, { MBONGO_EXPECTED_CHAIN_ID: OTHER.chain_id }),
    read(URL_A, { ...CONFIGURED, MBONGO_EXPECTED_GENESIS_HASH: H(0n) }),
    read(URL_A, {}),
    read(URL_A, CONFIGURED, 2),
  ];
  const joins = [read(URL_A, CONFIGURED), read(URL_A, CONFIGURED, 2)];
  await flush();
  assert.equal(sharedReadsInFlight(cache), 6, "six distinct keys, six reads");
  assert.equal(node.calls.length, 6, "joiners started nothing");
  const settled = await drain(node, [...reads, ...joins], "the isolated reads");
  const v = settled.map((r) => r.value);
  assert.equal(v[0].blocks.length, 4);
  assert.equal(v[5].blocks.length, 2, "a different count is a different read");
  assert.equal(v[6], v[0], "a joiner of key A received read A");
  assert.equal(v[7], v[5], "a joiner of count 2 received the count-2 read");
  for (let i = 1; i < 5; i++) assert.notEqual(v[i], v[0], `read ${i} is its own`);
  assert.equal(sharedReadsInFlight(cache), 0);
});

test("pages share a read only for the same snapshot and page; a moving tip never shares a wrong hash", async () => {
  const cache = new BoundedCache();
  const node = heldBlockNode({ tip: 45n });
  const page = (snap, p) => getBlockPage(snap, p, { url: URL_A, fetch: node.fetch, cache, env: CONFIGURED, limiter: wide() });
  const reads = [page(45n, 1n), page(44n, 1n), page(45n, 2n), page(undefined, 0n)];
  const joins = [page(45n, 1n), page(undefined, 0n)];
  await flush();
  assert.equal(sharedReadsInFlight(cache), 4, "four distinct snapshot/page keys");
  assert.deepEqual(node.calls, Array(4).fill("get_block_height"), "four reads started, joiners none");
  // Each read takes its tip (45); then the tip moves on while they are in flight.
  node.release();
  await flush();
  node.state.tip = 52n;
  const v = (await drain(node, [...reads, ...joins], "the page reads")).map((r) => r.value);
  const heights = (p) => p.blocks.map((b) => b.block.header.height);
  assert.deepEqual(heights(v[0]), Array.from({ length: 20 }, (_, i) => 25n - BigInt(i)), "snapshot 45, page 1");
  assert.deepEqual(heights(v[1]), Array.from({ length: 20 }, (_, i) => 24n - BigInt(i)), "snapshot 44, page 1");
  assert.deepEqual(heights(v[2]), Array.from({ length: 6 }, (_, i) => 5n - BigInt(i)), "snapshot 45, page 2");
  assert.equal(v[4], v[0], "a joiner of (45, 1) received that read");
  assert.equal(v[5], v[3], "a joiner of the latest page received that read");
  // The latest read began at tip 45; the tip moved to 52 before its tip check,
  // so block 45's hash comes from block 46's parent hash, never from the moved
  // get_latest_block_hash (EXP-1). Both callers received the same correct hash.
  assert.equal(v[3].snapshot, 45n);
  assert.equal(v[3].blocks[0].hash.hash, H(45n));
  assert.notEqual(v[3].blocks[0].hash.hash, H(52n));
  for (const p of [v[0], v[1], v[2], v[3]]) {
    for (const b of p.blocks) assert.notEqual(b.hash.hash, b.block.header.state_root);
  }
  assert.equal(sharedReadsInFlight(cache), 0);
  // After it settled, a new latest read starts afresh at the new tip.
  const fresh = page(undefined, 0n);
  const [r] = await drain(node, [fresh], "the fresh latest page");
  assert.equal(r.value.snapshot, 52n);
});

test("shared failures (network, timeout, malformed block) reach every waiter, free the read, and are retried fresh", async () => {
  const cache = new BoundedCache();
  const unhandled = [];
  const onUnhandled = (e) => unhandled.push(e);
  process.on("unhandledRejection", onUnhandled);
  try {
    const cases = [
      { name: "network failure", node: heldBlockNode({ fail: () => true }), kind: "unavailable" },
      { name: "timeout", node: heldBlockNode({ hang: (req) => req.method === "get_block_height" }), kind: "timeout", timeoutMs: 60 },
      { name: "malformed block", node: heldBlockNode({ malformedAt: 2n }), kind: "malformed" },
    ];
    assert.equal(cases.length, 3);
    for (const c of cases) {
      const o = { url: URL_A, fetch: c.node.fetch, cache, env: CONFIGURED, limiter: wide(), timeoutMs: c.timeoutMs };
      const callers = Array.from({ length: 4 }, () => getRecentBlocks(10, o));
      await flush();
      assert.equal(sharedReadsInFlight(cache), 1, `${c.name}: one read for four callers`);
      const settled = await drain(c.node, callers, c.name);
      for (const r of settled) {
        assert.equal(r.status, "rejected", c.name);
        assert.equal(r.reason.kind, c.kind, c.name);
      }
      assert.equal(sharedReadsInFlight(cache), 0, `${c.name}: the read is freed`);
      assert.equal(cache.stats().entries, 0, `${c.name}: nothing stored`);
      const good = heldBlockNode();
      const [retry] = await drain(good, [getRecentBlocks(10, { ...o, fetch: good.fetch, timeoutMs: undefined })], "the retry");
      assert.equal(retry.status, "fulfilled", `${c.name}: a later call reads afresh`);
      assert.ok(good.calls.length > 0);
      cache.clear();
    }
    await flush();
    await flush();
    assert.equal(unhandled.length, 0, `no unhandled rejection (${unhandled.map(String).join(", ")})`);
  } finally {
    process.off("unhandledRejection", onUnhandled);
  }
});

test("an inconsistent read is shared with its waiters, never stored, and never fills a hash with a state root", async () => {
  const cache = new BoundedCache();
  const node = heldBlockNode({ tip: 3n, genesisHash: H(9n) });
  const o = { url: URL_A, fetch: node.fetch, cache, env: CONFIGURED, limiter: wide() };
  const v = (await drain(node, Array.from({ length: 3 }, () => getRecentBlocks(10, o)), "the inconsistent read")).map((r) => r.value);
  assert.ok(v.every((r) => r === v[0]));
  assert.deepEqual(v[0].blocks.at(-1).hash, { status: "HASH_UNAVAILABLE", reason: "inconsistent" });
  assert.deepEqual(v[0].blocks.slice(0, 3).map((b) => b.hash.status), ["OK", "OK", "OK"]);
  assert.equal(cache.stats().entries, 0, "an inconsistent read is not stored");
  assert.equal(sharedReadsInFlight(cache), 0);
  const before = node.calls.length;
  await drain(node, [getRecentBlocks(10, o)], "the next read");
  assert.ok(node.calls.length > before, "the next call reads again");
});

test("shared reads are bounded: registry entries by the cache's maxEntries, waiters per read by maxSharedWaiters", async () => {
  const cache = new BoundedCache({ maxEntries: 2 });
  const node = heldBlockNode({ tip: 3n });
  const read = (url, extra = {}) => getRecentBlocks(10, { url, fetch: node.fetch, cache, env: CONFIGURED, limiter: wide(), ...extra });
  const first = read("http://n1.test:9944");
  const second = read("http://n2.test:9944");
  await flush();
  assert.equal(sharedReadsInFlight(cache), 2);
  const sent = node.calls.length;
  await assert.rejects(read("http://n3.test:9944"), { kind: "overloaded" }, "a third key is refused");
  assert.equal(node.calls.length, sent, "the refused read sent nothing");
  const join = read("http://n1.test:9944");
  await drain(node, [first, second, join], "the bounded reads");
  assert.equal(sharedReadsInFlight(cache), 0);
  await drain(node, [read("http://n3.test:9944")], "the third key, now admitted");

  // Waiters: at most 3 callers per read, the starter included.
  const small = new BoundedCache();
  const w = (u = URL_A) => getRecentBlocks(10, { url: u, fetch: node.fetch, cache: small, env: CONFIGURED, limiter: wide(), maxSharedWaiters: 3 });
  const three = [w(), w(), w()];
  await flush();
  await assert.rejects(w(), { kind: "overloaded" }, "a fourth waiter is refused");
  assert.equal(sharedReadsInFlight(small), 1, "the shared read continues");
  const ok = await drain(node, three, "the three waiters");
  assert.ok(ok.every((r) => r.status === "fulfilled"));
  assert.equal(MAX_SHARED_WAITERS, 64);
  assert.equal(rpc.RPC_LIMITER.maxActive, 2);
  assert.equal(rpc.RPC_LIMITER.maxQueued, 8);
});

test("a shared page near u64::MAX keeps every height exact for every waiter", async () => {
  const node = heldBlockNode({ tip: U64_MAX });
  const o = { url: URL_A, fetch: node.fetch, cache: new BoundedCache(), env: CONFIGURED, limiter: wide() };
  const v = (await drain(node, Array.from({ length: 3 }, () => getBlockPage(U64_MAX, 1n, o)), "the u64 page")).map((r) => r.value);
  assert.ok(v.every((p) => p === v[0]));
  assert.deepEqual(v[0].blocks.map((b) => b.block.header.height), Array.from({ length: 20 }, (_, i) => U64_MAX - 20n - BigInt(i)));
  assert.equal(v[0].blocks[0].hash.hash, H(U64_MAX - 20n));
  for (const m of new Set(node.calls)) assert.ok(rpc.READ_METHODS.includes(m), m);
});
