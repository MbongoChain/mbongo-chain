// EXP-1 data layer: chain identity, block hashes, exact types, SDK helpers,
// the RPC limiter and the bounded cache.
//
// Runs against lib/ compiled to .test-build/ as ESM, with an in-process stub
// node and the shared vectors under test-vectors/. No real node is contacted.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

import * as rpc from "../.test-build/lib/rpc.js";
import { ConcurrencyLimiter } from "../.test-build/lib/limiter.js";
import { BoundedCache, MAX_CACHE_TTL_MS } from "../.test-build/lib/cache.js";
import { readExpectedIdentity, ExplorerConfigError } from "../.test-build/lib/config.js";
import { getChainIdentityStatus as identityStatus } from "../.test-build/lib/chain.js";
import { blockContents, getBlockWithHash, getRecentBlocks, normalizeBlock } from "../.test-build/lib/blocks.js";
import { parseExact, stringifyExact } from "../.test-build/lib/exact-json.js";
import { formatInteger, shortHash } from "../.test-build/lib/format.js";

// Identity answers are cached per endpoint (EXP-2): each call here gets its own
// cache, so one stub node's answer is never served for another's.
const getChainIdentityStatus = (o) => identityStatus({ cache: new BoundedCache(), ...o });

const vector = (p) => JSON.parse(readFileSync(new URL(`../../test-vectors/${p}`, import.meta.url), "utf8"));
const CHAIN_INFO = vector("rpc/chain-info-rpc-v1.json");
const BLOCK_SIG = vector("block/block-signature-v1.json");
const RPC_V3 = vector("rpc/compute-task-rpc-v3.json");
assert.equal(CHAIN_INFO.fixture_version, 1);
const DEV = CHAIN_INFO.chains.dev.result;
const OTHER = CHAIN_INFO.chains.other.result;

const U64_MAX = 2n ** 64n - 1n;
const U128_MAX = 2n ** 128n - 1n;
const URL_A = "http://stub-a.test:9944";
const URL_B = "http://stub-b.test:9944";
const ZERO = "0x" + "00".repeat(32);
// A recognizable hash per height, never equal to a state root or to zero.
const H = (h) => "0x" + "ab" + BigInt(h).toString(16).padStart(62, "0");
const STATE = (h) => "0x" + "5e" + BigInt(h).toString(16).padStart(62, "0");

const header = (h) => ({
  parent_hash: h === 0n ? ZERO : H(h - 1n),
  state_root: STATE(h),
  transactions_root: "0x" + "77".repeat(32),
  timestamp: h === 0n ? 0n : 1_700_000_000n + h,
  height: h,
  producer: DEV.authorities[0],
});
const blockAt = (h, transactions = []) => ({
  header: header(h),
  body: { transactions },
  producer_signature: "0x" + "99".repeat(64),
});

/**
 * A stub node over a consistent chain of `tip + 1` blocks, answering the five
 * read methods. `hooks` can perturb it. Records every method called.
 */
function stubNode({ tip = 3n, chainInfo = DEV, genesisHash, hooks = {} } = {}) {
  const calls = [];
  const state = { tip };
  const fetch = async (_url, init) => {
    const req = parseExact(init.body);
    calls.push(req.method);
    const reply = (result) =>
      new Response(stringifyExact({ jsonrpc: "2.0", result, id: req.id }), { status: 200 });
    const error = () => new Response(stringifyExact({ jsonrpc: "2.0", error: { code: -32603n, message: "x" }, id: req.id }), { status: 500 });
    const override = hooks[req.method]?.(req, state, calls);
    if (override !== undefined) return reply(override);
    switch (req.method) {
      case "get_block_height":
        return reply(state.tip);
      case "get_latest_block_hash":
        return reply(H(state.tip));
      case "get_chain_info":
        return reply({ ...chainInfo, genesis_hash: genesisHash ?? (chainInfo === DEV ? H(0n) : chainInfo.genesis_hash) });
      case "get_block_by_height": {
        const h = req.params.height;
        return h <= state.tip ? reply(blockAt(h)) : error();
      }
      default:
        return error();
    }
  };
  return { fetch, calls, state };
}

// ── Chain identity ───────────────────────────────────────────────────────

test("a configured identity that matches the node is VERIFIED", async () => {
  const node = stubNode({ genesisHash: DEV.genesis_hash });
  const s = await getChainIdentityStatus({ url: URL_A, fetch: node.fetch, env: { MBONGO_EXPECTED_CHAIN_ID: DEV.chain_id } });
  assert.equal(s.status, "VERIFIED");
  assert.equal(s.chainId, DEV.chain_id);
  assert.equal(s.genesisChecked, false);
  const g = await getChainIdentityStatus({
    url: URL_A,
    fetch: node.fetch,
    env: { MBONGO_EXPECTED_CHAIN_ID: DEV.chain_id.toUpperCase().replace("0X", "0x"), MBONGO_EXPECTED_GENESIS_HASH: DEV.genesis_hash },
  });
  assert.equal(g.status, "VERIFIED");
  assert.equal(g.genesisChecked, true);
  assert.deepEqual(node.calls, ["get_chain_info", "get_chain_info"]);
});

test("a node on another network is a MISMATCH, on all 32 bytes", async () => {
  const node = stubNode({ chainInfo: OTHER });
  const s = await getChainIdentityStatus({ url: URL_A, fetch: node.fetch, env: { MBONGO_EXPECTED_CHAIN_ID: DEV.chain_id } });
  assert.deepEqual(s, { status: "MISMATCH", field: "chain_id", expected: DEV.chain_id, reported: OTHER.chain_id });
  // The same 8-byte P2P prefix, different after it.
  const twin = { ...DEV, chain_id: CHAIN_INFO.prefix_twin.chain_id };
  const t = await getChainIdentityStatus({
    url: URL_A,
    fetch: stubNode({ chainInfo: twin, genesisHash: DEV.genesis_hash }).fetch,
    env: { MBONGO_EXPECTED_CHAIN_ID: DEV.chain_id },
  });
  assert.equal(t.status, "MISMATCH");
  assert.equal(t.reported, CHAIN_INFO.prefix_twin.chain_id);
});

test("a configured genesis hash that differs is a MISMATCH on genesis_hash", async () => {
  const node = stubNode({ genesisHash: DEV.genesis_hash });
  const s = await getChainIdentityStatus({
    url: URL_A,
    fetch: node.fetch,
    env: { MBONGO_EXPECTED_CHAIN_ID: DEV.chain_id, MBONGO_EXPECTED_GENESIS_HASH: OTHER.genesis_hash },
  });
  assert.deepEqual(s, { status: "MISMATCH", field: "genesis_hash", expected: OTHER.genesis_hash, reported: DEV.genesis_hash });
});

test("no configuration is UNVERIFIED: the node's values are reported, not trusted", async () => {
  for (const env of [{}, { MBONGO_EXPECTED_CHAIN_ID: "" }, { MBONGO_EXPECTED_CHAIN_ID: "", MBONGO_EXPECTED_GENESIS_HASH: "" }]) {
    const s = await getChainIdentityStatus({ url: URL_A, fetch: stubNode({ genesisHash: DEV.genesis_hash }).fetch, env });
    assert.equal(s.status, "UNVERIFIED", JSON.stringify(env));
    assert.equal(s.chainId, DEV.chain_id);
  }
});

test("malformed configuration is MISCONFIGURED, and the node is not asked", async () => {
  const bad = [
    { MBONGO_EXPECTED_CHAIN_ID: DEV.chain_id.slice(2) },
    { MBONGO_EXPECTED_CHAIN_ID: DEV.chain_id.slice(0, 65) },
    { MBONGO_EXPECTED_CHAIN_ID: DEV.chain_id + "0" },
    { MBONGO_EXPECTED_CHAIN_ID: DEV.chain_id.slice(0, 65) + "g" },
    { MBONGO_EXPECTED_CHAIN_ID: " " + DEV.chain_id },
    { MBONGO_EXPECTED_CHAIN_ID: DEV.chain_id.slice(0, 18) },
    { MBONGO_EXPECTED_CHAIN_ID: DEV.chain_id, MBONGO_EXPECTED_GENESIS_HASH: "0x1234" },
    { MBONGO_EXPECTED_GENESIS_HASH: DEV.genesis_hash },
  ];
  assert.equal(bad.length, 8);
  for (const env of bad) {
    const node = stubNode();
    const s = await getChainIdentityStatus({ url: URL_A, fetch: node.fetch, env });
    assert.equal(s.status, "MISCONFIGURED", JSON.stringify(env));
    assert.equal(node.calls.length, 0, "no request for a malformed configuration");
    assert.throws(() => readExpectedIdentity(env), ExplorerConfigError);
  }
});

test("an unreachable or malformed node is UNAVAILABLE, never a MISMATCH", async () => {
  const env = { MBONGO_EXPECTED_CHAIN_ID: DEV.chain_id };
  const down = async () => {
    throw new TypeError("fetch failed");
  };
  assert.deepEqual(await getChainIdentityStatus({ url: URL_A, fetch: down, env }), { status: "UNAVAILABLE", reason: "unavailable" });
  const weird = stubNode({ hooks: { get_chain_info: () => ({ chain_id: "0x12", genesis_hash: H(0n), authorities: [] }) } });
  assert.deepEqual(await getChainIdentityStatus({ url: URL_A, fetch: weird.fetch, env }), { status: "UNAVAILABLE", reason: "malformed" });
});

// ── Block hashes ─────────────────────────────────────────────────────────

test("recent blocks carry the hash the node states, never the state root", async () => {
  const node = stubNode({ tip: 3n });
  const r = await getRecentBlocks(10, { url: URL_A, fetch: node.fetch, cache: new BoundedCache() });
  assert.equal(r.tip, 3n);
  assert.deepEqual(r.blocks.map((b) => b.block.header.height), [3n, 2n, 1n, 0n]);
  for (const { block, hash } of r.blocks) {
    assert.deepEqual(hash, { status: "OK", hash: H(block.header.height) });
    assert.notEqual(hash.hash, block.header.state_root);
  }
  // Only read methods, and the tip hash from get_latest_block_hash.
  assert.ok(node.calls.includes("get_latest_block_hash"));
  assert.ok(node.calls.every((m) => rpc.READ_METHODS.includes(m)));
});

test("a single block's hash: from its successor below the tip, from the tip check at the tip", async () => {
  const node = stubNode({ tip: 3n });
  const o = { url: URL_A, fetch: node.fetch };
  const below = await getBlockWithHash(1n, o);
  assert.deepEqual(below.hash, { status: "OK", hash: H(1n) });
  const atTip = await getBlockWithHash(3n, o);
  assert.deepEqual(atTip.hash, { status: "OK", hash: H(3n) });
  const genesis = await getBlockWithHash(0n, o);
  assert.deepEqual(genesis.hash, { status: "OK", hash: H(0n) });
  assert.deepEqual(await getBlockWithHash(4n, o), { tip: 3n, found: false });
});

test("when the tip moves during the read, the hash comes from the new block's parent", async () => {
  // The height is 3 when read first; by the time it is read again, block 4
  // exists. get_latest_block_hash already answered for block 4, which must not
  // be taken as block 3's hash.
  const node = stubNode({
    tip: 3n,
    hooks: {
      get_latest_block_hash: (req, state) => {
        state.tip = 4n;
        return H(4n);
      },
    },
  });
  const r = await getBlockWithHash(3n, { url: URL_A, fetch: node.fetch });
  assert.deepEqual(r.hash, { status: "OK", hash: H(3n) });

  // The height going back is impossible: nothing is accepted.
  let n = 0;
  const back = stubNode({ tip: 3n, hooks: { get_block_height: () => (++n === 1 ? 3n : 2n) } });
  const b = await getBlockWithHash(3n, { url: URL_A, fetch: back.fetch });
  assert.deepEqual(b.hash, { status: "HASH_UNAVAILABLE", reason: "inconsistent" });
});

test("parent-hash inconsistencies give HASH_UNAVAILABLE, never a guess", async () => {
  // Block 1's parent is not the genesis hash the node reports.
  const node = stubNode({ tip: 2n, genesisHash: H(9n) });
  const g = await getBlockWithHash(0n, { url: URL_A, fetch: node.fetch });
  assert.deepEqual(g.hash, { status: "HASH_UNAVAILABLE", reason: "inconsistent" });
  // The successor reports another height.
  const wrong = stubNode({
    tip: 3n,
    hooks: { get_block_by_height: (req) => (req.params.height === 2n ? { ...blockAt(2n), header: { ...header(2n), height: 7n } } : undefined) },
  });
  const w = await getBlockWithHash(1n, { url: URL_A, fetch: wrong.fetch });
  assert.deepEqual(w.hash, { status: "HASH_UNAVAILABLE", reason: "inconsistent" });
  // In a recent-blocks list, a block that is not the height it was asked for
  // makes the list itself malformed.
  await assert.rejects(getRecentBlocks(10, { url: URL_A, fetch: wrong.fetch, cache: new BoundedCache() }), { kind: "malformed" });
});

// ── Exact types and the SDK ──────────────────────────────────────────────

test("u64 and u128 fields stay exact bigints; out-of-range values are refused", () => {
  const tx = (amount, nonce) => ({
    tx_type: "Transfer",
    sender: H(1n),
    receiver: H(2n),
    amount,
    nonce,
    payload: "None",
    signature: "0x" + "11".repeat(64),
  });
  const raw = (b) => parseExact(stringifyExact(b));
  const max = normalizeBlock(raw({ ...blockAt(U64_MAX, [tx(U128_MAX, U64_MAX)]), header: { ...header(5n), height: U64_MAX, timestamp: U64_MAX } }));
  assert.equal(max.header.height, U64_MAX);
  assert.equal(max.header.timestamp, U64_MAX);
  assert.equal(max.body.transactions[0].amount, U128_MAX);
  assert.equal(max.body.transactions[0].nonce, U64_MAX);
  assert.equal(formatInteger(max.body.transactions[0].amount), "340282366920938463463374607431768211455");
  assert.equal(shortHash(H(5n)), `${H(5n).slice(0, 10)}…${H(5n).slice(-8)}`);
  for (const bad of [tx(U128_MAX + 1n, 0n), tx(0n, U64_MAX + 1n), tx(-1n, 0n), { ...tx(0n, 0n), tx_type: "Mint" }]) {
    assert.throws(() => normalizeBlock(raw(blockAt(1n, [bad]))), { kind: "malformed" });
  }
  assert.throws(() => normalizeBlock(raw({ ...blockAt(1n), header: { ...header(1n), height: U64_MAX + 1n } })), { kind: "malformed" });
});

test("the SDK helpers read the shared vector's task and receipt", () => {
  const block = normalizeBlock(parseExact(JSON.stringify(RPC_V3.block.object)));
  const contents = blockContents(block);
  const minimal = RPC_V3.transactions.find((t) => t.name === "minimal");
  const canonical = RPC_V3.transactions.find((t) => t.name === "canonical");
  assert.equal(contents.tasks.length, 1);
  assert.equal(contents.tasks[0].taskId, "0x" + minimal.expected.task_id);
  assert.equal(contents.receipts.length, 1);
  assert.equal(contents.receipts[0].taskId, "0x" + canonical.expected.task_id);
  assert.equal(contents.receipts[0].signatureValid, true);
  // A byte of the receipt signature changed: decoded, but the signature fails.
  const tampered = JSON.parse(JSON.stringify(RPC_V3.block.object));
  const r = tampered.body.transactions.find((t) => t.payload.AnchorReceipt).payload.AnchorReceipt;
  r.signature = r.signature.slice(0, -2) + (r.signature.endsWith("00") ? "01" : "00");
  assert.equal(blockContents(normalizeBlock(parseExact(JSON.stringify(tampered)))).receipts[0].signatureValid, false);
  // Byte arrays reach the SDK as numbers only after a range check.
  const big = JSON.parse(JSON.stringify(RPC_V3.block.object));
  big.body.transactions.find((t) => t.payload.AnchorReceipt).payload.AnchorReceipt.metadata = [256];
  assert.throws(() => normalizeBlock(parseExact(JSON.stringify(big))), { kind: "malformed" });
});

test("the genesis vector's block hash is what a node at genesis states", async () => {
  const devGenesis = BLOCK_SIG.chains.dev.genesis_block_hash;
  assert.equal("0x" + devGenesis, CHAIN_INFO.chains.dev.result.genesis_hash);
  const node = stubNode({
    tip: 0n,
    genesisHash: "0x" + devGenesis,
    hooks: { get_latest_block_hash: () => "0x" + devGenesis },
  });
  const r = await getBlockWithHash(0n, { url: URL_A, fetch: node.fetch });
  assert.deepEqual(r.hash, { status: "OK", hash: "0x" + devGenesis });
});

// ── Limiter ──────────────────────────────────────────────────────────────

/** A fetch whose answers wait until released. Tracks how many run at once. */
function gatedFetch() {
  const g = { inFlight: 0, maxInFlight: 0, started: 0, gates: [] };
  g.fetch = async (_url, init) => {
    const req = parseExact(init.body);
    g.started++;
    g.inFlight++;
    g.maxInFlight = Math.max(g.maxInFlight, g.inFlight);
    await new Promise((resolve) => g.gates.push(resolve));
    g.inFlight--;
    return new Response(stringifyExact({ jsonrpc: "2.0", result: 7n, id: req.id }));
  };
  g.releaseAll = () => g.gates.splice(0).forEach((r) => r());
  return g;
}
const tick = () => new Promise((r) => setTimeout(r, 20));

/**
 * Awaits `promise`, and fails if it has not settled within `ms`.
 *
 * The deadline is a referenced timer, so it also keeps the event loop alive
 * meanwhile, as an Explorer server's sockets do. `AbortSignal.timeout`'s own
 * timer is unreferenced, and before Node 24 the test runner lets the loop
 * drain when nothing else is pending: a call waiting only on that timer would
 * be cancelled as "still pending" instead of timing out.
 */
async function settlesWithin(promise, ms, label) {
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

test("at most two RPC calls run at once, and the others wait their turn", async () => {
  const limiter = new ConcurrencyLimiter(2, 8);
  const g = gatedFetch();
  const calls = Array.from({ length: 6 }, () => rpc.getBlockHeight({ url: URL_A, fetch: g.fetch, limiter }));
  await tick();
  assert.equal(g.started, 2);
  assert.deepEqual(limiter.stats(), { active: 2, queued: 4 });
  for (let i = 0; i < 3; i++) {
    g.releaseAll();
    await tick();
  }
  assert.deepEqual(await Promise.all(calls), Array(6).fill(7n));
  assert.equal(g.maxInFlight, 2);
  assert.deepEqual(limiter.stats(), { active: 0, queued: 0 });
});

test("at most eight wait; the next is refused at once as overloaded, before any request", async () => {
  const limiter = new ConcurrencyLimiter(2, 8);
  const g = gatedFetch();
  const accepted = Array.from({ length: 10 }, () => rpc.getBlockHeight({ url: URL_A, fetch: g.fetch, limiter }));
  await tick();
  assert.deepEqual(limiter.stats(), { active: 2, queued: 8 });
  const started = Date.now();
  await assert.rejects(rpc.getBlockHeight({ url: URL_A, fetch: g.fetch, limiter }), { kind: "overloaded" });
  assert.ok(Date.now() - started < 100, "refused at once");
  assert.equal(g.started, 2, "the refused call sent nothing");
  while (g.gates.length || limiter.stats().queued) {
    g.releaseAll();
    await tick();
  }
  assert.equal((await Promise.all(accepted)).length, 10);
});

test("a waiting call that times out leaves the queue, and never runs later", async () => {
  const limiter = new ConcurrencyLimiter(1, 8);
  const g = gatedFetch();
  const first = rpc.getBlockHeight({ url: URL_A, fetch: g.fetch, limiter, timeoutMs: 5000 });
  await tick();
  const waiting = rpc.getBlockHeight({ url: URL_A, fetch: g.fetch, limiter, timeoutMs: 100 });
  await tick();
  assert.deepEqual(limiter.stats(), { active: 1, queued: 1 });
  await assert.rejects(settlesWithin(waiting, 2000, "the waiting call"), { kind: "timeout" });
  assert.deepEqual(limiter.stats(), { active: 1, queued: 0 }, "removed from the queue");
  g.releaseAll();
  assert.equal(await first, 7n);
  await tick();
  assert.equal(g.started, 1, "the timed-out call never reached the node");
  assert.deepEqual(limiter.stats(), { active: 0, queued: 0 });
  // Aborted before it could wait, and a release called twice, change nothing.
  const done = new AbortController();
  done.abort();
  await assert.rejects(limiter.acquire(done.signal), { name: "LimiterAbortedError" });
  const release = await limiter.acquire(new AbortController().signal);
  release();
  release();
  assert.deepEqual(limiter.stats(), { active: 0, queued: 0 });
});

test("the process-wide limiter is 2 running, 8 waiting; the boundary is unchanged", async () => {
  assert.equal(rpc.RPC_LIMITER.maxActive, 2);
  assert.equal(rpc.RPC_LIMITER.maxQueued, 8);
  assert.equal(rpc.MAX_RPC_RESPONSE_BYTES, 64 * 1024 * 1024);
  assert.deepEqual([...rpc.READ_METHODS], ["ping", "get_block_height", "get_latest_block_hash", "get_block_by_height", "get_chain_info", "get_transaction_location"]);
  let fetched = 0;
  const fetch = async () => {
    fetched++;
    throw new Error("must not be called");
  };
  for (const m of ["submit_transaction", "produce_block"]) {
    await assert.rejects(rpc.rpcCall(m, undefined, { url: URL_A, fetch, limiter: new ConcurrencyLimiter(2, 8) }), { kind: "refused" });
  }
  assert.equal(fetched, 0);
});

// ── Cache ────────────────────────────────────────────────────────────────

test("cache entries expire within 2 s and the cache stays within its bounds", () => {
  let now = 0;
  const c = new BoundedCache({ maxEntries: 2, maxBytes: 100, maxEntryBytes: 60 }, () => now);
  assert.equal(c.limits.ttlMs, MAX_CACHE_TTL_MS);
  assert.equal(MAX_CACHE_TTL_MS, 2000);
  assert.ok(c.set("a", 1, 10));
  now = 1999;
  assert.equal(c.get("a"), 1);
  now = 2000;
  assert.equal(c.get("a"), undefined, "expired at 2 s");
  assert.ok(c.set("a", 1, 10));
  assert.ok(c.set("b", 2, 10));
  assert.ok(c.set("c", 3, 10));
  assert.equal(c.get("a"), undefined, "the oldest was evicted at 2 entries");
  assert.deepEqual(c.stats(), { entries: 2, bytes: 20 });
  assert.equal(c.set("big", 4, 61), false, "an entry above maxEntryBytes is not kept");
  assert.ok(c.set("d", 5, 55));
  assert.ok(c.set("e", 6, 50));
  assert.ok(c.stats().bytes <= 100);
  assert.throws(() => new BoundedCache({ ttlMs: 2001 }), RangeError);
  assert.throws(() => new BoundedCache({ ttlMs: 0 }), RangeError);
});

test("consistent recent blocks are cached per endpoint and identity; inconsistent reads are not", async () => {
  const cache = new BoundedCache();
  const node = stubNode({ tip: 3n });
  const o = { url: URL_A, fetch: node.fetch, cache, env: {} };
  await getRecentBlocks(10, o);
  const calls = node.calls.length;
  await getRecentBlocks(10, o);
  assert.equal(node.calls.length, calls, "served from the cache");
  assert.equal(cache.stats().entries, 1);
  assert.ok(cache.stats().bytes > 0 && cache.stats().bytes < 64 * 1024);
  // Another endpoint, or another configured identity: not shared.
  await getRecentBlocks(10, { ...o, url: URL_B });
  await getRecentBlocks(10, { ...o, env: { MBONGO_EXPECTED_CHAIN_ID: DEV.chain_id } });
  assert.equal(cache.stats().entries, 3);
  // A genesis inconsistency: returned, never stored.
  const bad = new BoundedCache();
  const r = await getRecentBlocks(10, { url: URL_A, fetch: stubNode({ tip: 2n, genesisHash: H(9n) }).fetch, cache: bad, env: {} });
  assert.equal(r.blocks.at(-1).hash.status, "HASH_UNAVAILABLE");
  assert.equal(bad.stats().entries, 0);
  // An error: nothing stored either.
  const none = new BoundedCache();
  const down = async () => {
    throw new TypeError("fetch failed");
  };
  await assert.rejects(getRecentBlocks(10, { url: URL_A, fetch: down, cache: none, env: {} }), { kind: "unavailable" });
  assert.equal(none.stats().entries, 0);
});
