// EXP-4B3: lookup of a transaction by its hash (RFC 0007 §4.1, §5).
//
// Runs against lib/ compiled to .test-build/ as ESM, with an in-process stub
// node. Its block 2 holds the three transactions of the shared rpc_v0.3
// fixture, whose hashes the transaction-location vector also states. No real
// node is contacted.
//
// What these tests hold the Explorer to: the node is asked once; its answer is
// used only once the block it names has been read and matches; no other block is
// read; a failure keeps its reason and never reads as "unknown".

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

import * as rpc from "../.test-build/lib/rpc.js";
import { ExplorerConfigError } from "../.test-build/lib/config.js";
import { ConcurrencyLimiter } from "../.test-build/lib/limiter.js";
import { parseExact, stringifyExact } from "../.test-build/lib/exact-json.js";
import { lookupTransaction, parseTransactionHash } from "../.test-build/lib/transactions.js";
import { describeLookupFailure, describeLookupOutcome, failureLogLine } from "../.test-build/lib/view.js";

const read = (p) => readFileSync(new URL(`../../test-vectors/${p}`, import.meta.url), "utf8");
const V3 = parseExact(read("rpc/compute-task-rpc-v3.json"));
const LOC = JSON.parse(read("rpc/transaction-location-v1.json"));
assert.equal(LOC.fixture_version, 1);
assert.equal(LOC.included.length, 3);
assert.equal(LOC.errors.length, 4);

const TXS = V3.block.object.body.transactions;
const HASHES = LOC.included.map((c) => c.request.params.hash);
assert.deepEqual(HASHES, V3.block.expected.transaction_hashes.map((h) => "0x" + h), "the two vectors name the same transactions");
const UNKNOWN = LOC.unknown.request.params.hash;
const CHAIN_ID = LOC.chain_id;
const OTHER_CHAIN = "0x" + "3f".repeat(32);
const H = (h) => "0x" + "ab" + BigInt(h).toString(16).padStart(62, "0");
const ZERO = "0x" + "00".repeat(32);
const TIP = 5n;

const block = (h, txs) => ({
  header: {
    parent_hash: h === 0n ? ZERO : H(h - 1n),
    state_root: "0x" + "5e".repeat(32),
    transactions_root: "0x" + "77".repeat(32),
    timestamp: 1_700_000_000n + h,
    height: h,
    producer: "0x" + "33".repeat(32),
  },
  body: { transactions: txs },
  producer_signature: "0x" + "99".repeat(64),
});
const included = (position, change = {}) => ({
  status: "INCLUDED",
  transaction_hash: HASHES[position],
  chain_id: CHAIN_ID,
  block_height: 2n,
  block_hash: H(2n),
  position: BigInt(position),
  ...change,
});
const unknown = (change = {}) => ({ status: "UNKNOWN", transaction_hash: UNKNOWN, chain_id: CHAIN_ID, ...change });

/**
 * A stub node at tip 5. `location` is the lookup's result, `error` its error
 * object instead; `bodies` and `successor` change the blocks it serves.
 */
function stubNode({ location, error, tip = TIP, bodies = (h) => (h === 2n ? TXS : []), parentOf3 = H(2n) } = {}) {
  const calls = [];
  const fetch = async (url, init) => {
    const req = parseExact(init.body);
    calls.push({ method: req.method, params: req.params, url, init });
    const answer = (o, status = 200) => new Response(stringifyExact({ jsonrpc: "2.0", id: req.id, ...o }), { status });
    switch (req.method) {
      case "get_transaction_location":
        return error === undefined ? answer({ result: location }) : answer({ error }, 500);
      case "get_block_height":
        return answer({ result: tip });
      case "get_latest_block_hash":
        return answer({ result: H(tip) });
      case "get_block_by_height": {
        const h = req.params.height;
        const b = block(h, bodies(h));
        if (h === 3n) b.header.parent_hash = parentOf3;
        return answer({ result: b });
      }
      default:
        throw new Error("unexpected method " + req.method);
    }
  };
  return { fetch, calls, methods: () => calls.map((c) => c.method) };
}
const opts = (node, extra = {}) => ({
  url: "http://stub.test:9944",
  fetch: node.fetch,
  limiter: new ConcurrencyLimiter(2, 8),
  env: { MBONGO_EXPECTED_CHAIN_ID: CHAIN_ID },
  ...extra,
});

/**
 * A referenced deadline, as in data.test.mjs and ui.test.mjs. A call that waits
 * only on `AbortSignal.timeout` holds nothing open: before Node 24 the test
 * runner lets the event loop drain, and cancels this test and every later one.
 */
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

test("INCLUDED: one lookup, then only the named block and its successor, gives the checked location", async () => {
  for (const [i, hash] of HASHES.entries()) {
    const node = stubNode({ location: included(i) });
    const r = await lookupTransaction(hash, opts(node));
    assert.deepEqual(r, { status: "INCLUDED", hash, height: 2n, position: i, blockHash: H(2n) });
    assert.deepEqual(node.methods(), ["get_transaction_location", "get_block_height", "get_block_by_height", "get_block_by_height"]);
    assert.deepEqual(node.calls[0].params, { hash }, "exactly the contract's request");
    assert.deepEqual(node.calls.slice(2).map((c) => c.params.height), [2n, 3n], "no scan: the block, and the next one for its hash");
  }
});

test("INCLUDED at the tip: the block hash comes from the node's tip hash", async () => {
  const node = stubNode({ location: included(1), tip: 2n });
  const r = await lookupTransaction(HASHES[1], opts(node));
  assert.equal(r.status, "INCLUDED");
  assert.equal(r.blockHash, H(2n));
});

test("UNKNOWN: one call, and nothing is read or searched", async () => {
  const node = stubNode({ location: unknown() });
  assert.deepEqual(await lookupTransaction(UNKNOWN, opts(node)), { status: "UNKNOWN", hash: UNKNOWN });
  assert.deepEqual(node.methods(), ["get_transaction_location"]);
  const text = describeLookupOutcome("UNKNOWN");
  assert.match(text.message, /pending.*refused.*not received yet.*never have existed/);
});

test("a location the served blocks contradict is never given", async () => {
  const cases = [
    ["another block hash", { location: included(0, { block_hash: H(9n) }) }],
    ["another transaction at that position", { location: included(0, { position: 1n }) }],
    ["a position past the body", { location: included(0, { position: 3n }) }],
    ["the largest position", { location: included(0, { position: 4294967295n }) }],
    ["an empty block", { location: included(0), bodies: () => [] }],
    ["a height above the tip", { location: included(0, { block_height: 6n }) }],
    ["the largest height", { location: included(0, { block_height: 2n ** 64n - 1n }) }],
    ["another block now at that height", { location: included(0), parentOf3: H(77n) }],
  ];
  assert.equal(cases.length, 8);
  for (const [name, node] of cases) {
    const r = await lookupTransaction(HASHES[0], opts(stubNode(node)));
    assert.deepEqual(r, { status: "CONTRADICTED", hash: HASHES[0] }, name);
  }
});

test("a location that cannot be checked is not given, and says what was missing", async () => {
  // The successor is malformed, so the block's hash is not established.
  const noHash = stubNode({ location: included(0), parentOf3: "0x12" });
  assert.deepEqual(await lookupTransaction(HASHES[0], opts(noHash)), { status: "NOT_VERIFIED", hash: HASHES[0], missing: "block-hash" });
  // A payload version the SDK does not implement: the transaction cannot be hashed.
  const task = TXS[1];
  const v2 = { ...task, payload: { ComputeTask: { ...task.payload.ComputeTask, version: 2n } } };
  const noTx = stubNode({ location: included(1), bodies: () => [TXS[0], v2] });
  assert.deepEqual(await lookupTransaction(HASHES[1], opts(noTx)), { status: "NOT_VERIFIED", hash: HASHES[1], missing: "transaction-hash" });
});

test("an answer for another chain is not used, INCLUDED or UNKNOWN", async () => {
  for (const [hash, location] of [
    [HASHES[0], included(0, { chain_id: OTHER_CHAIN })],
    [UNKNOWN, unknown({ chain_id: OTHER_CHAIN })],
  ]) {
    const node = stubNode({ location });
    assert.deepEqual(await lookupTransaction(hash, opts(node)), { status: "OTHER_NETWORK", hash });
    assert.deepEqual(node.methods(), ["get_transaction_location"], "no block is read");
  }
  // Nothing configured: nothing to compare with, as the network badge says.
  const node = stubNode({ location: included(0, { chain_id: OTHER_CHAIN }) });
  assert.equal((await lookupTransaction(HASHES[0], opts(node, { env: {} }))).status, "INCLUDED");
  // A malformed configuration: the node is not asked.
  const idle = stubNode({ location: included(0) });
  await assert.rejects(lookupTransaction(HASHES[0], opts(idle, { env: { MBONGO_EXPECTED_CHAIN_ID: "0x12" } })), (e) => {
    assert.ok(e instanceof ExplorerConfigError);
    const view = describeLookupFailure(e);
    assert.equal(view.state, "MISCONFIGURED");
    assert.ok(!/MBONGO_|0x12/.test(view.message));
    return true;
  });
  assert.equal(idle.calls.length, 0);
});

test("each reason the node states keeps its own message, and none reads as unknown", async () => {
  const views = [];
  for (const { code, reason } of LOC.errors) {
    const node = stubNode({ error: { code: BigInt(code), message: "secret path C:\\data", data: { reason } } });
    await assert.rejects(lookupTransaction(HASHES[0], opts(node)), (e) => {
      assert.ok(e instanceof rpc.RpcError);
      assert.deepEqual([e.kind, e.method, e.code, e.reason], ["rpc-error", "get_transaction_location", -32603, reason]);
      assert.equal(failureLogLine(e), `explorer: get_transaction_location rpc-error -32603 ${reason}`);
      const view = describeLookupFailure(e);
      assert.equal(view.state, reason);
      assert.ok(!/secret|-32603/.test(view.title + view.message + e.message.replace("(-32603)", "")));
      views.push(view);
      return true;
    });
    assert.deepEqual(node.methods(), ["get_transaction_location"], "no fallback, no scan");
  }
  const others = [
    describeLookupOutcome("UNKNOWN"),
    describeLookupOutcome("CONTRADICTED"),
    describeLookupOutcome("NOT_VERIFIED"),
    describeLookupOutcome("OTHER_NETWORK"),
  ];
  const all = [...views, ...others];
  assert.equal(all.length, 8);
  assert.equal(new Set(all.map((v) => v.title)).size, 8, "eight distinct titles");
  assert.equal(new Set(all.map((v) => v.message)).size, 8, "eight distinct messages");
  const inconsistent = views.find((v) => v.state === "INDEX_INCONSISTENT");
  assert.match(inconsistent.message, /contradiction/);
  assert.match(inconsistent.message, /does not mean the transaction is unknown/);
});

test("a node without the method says so; a reason outside the contract is dropped", async () => {
  const run = async (error) => {
    try {
      await lookupTransaction(HASHES[0], opts(stubNode({ error })));
    } catch (e) {
      return e;
    }
    assert.fail("must reject");
  };
  const old = await run({ code: -32601n, message: "Method not found" });
  assert.equal(old.code, -32601);
  assert.equal(describeLookupFailure(old).state, "LOOKUP_UNSUPPORTED");
  const odd = await run({ code: -32603n, message: "x", data: { reason: "<b>10.0.0.5</b>" } });
  assert.equal(odd.reason, undefined);
  assert.equal(describeLookupFailure(odd).state, "DATA_UNAVAILABLE");
  assert.ok(!failureLogLine(odd).includes("10.0.0.5"));
});

test("the lookup goes through the Explorer's own transport: same request rules, limits and failures", async () => {
  const node = stubNode({ location: unknown() });
  await rpc.getTransactionLocation(UNKNOWN, opts(node));
  const { url, init } = node.calls[0];
  assert.equal(url, "http://stub.test:9944/rpc");
  assert.deepEqual([init.method, init.redirect, init.cache], ["POST", "error", "no-store"]);
  assert.ok(init.signal instanceof AbortSignal);

  const kind = (fetch, extra = {}) =>
    rpc.getTransactionLocation(UNKNOWN, { url: "http://stub.test:9944", fetch, limiter: new ConcurrencyLimiter(2, 8), ...extra }).then(
      () => "resolved",
      (e) => (e instanceof rpc.RpcError ? e.kind : `not an RpcError: ${e}`),
    );
  const text = (body, status = 200) => async (_u, init) => new Response(body(parseExact(init.body).id), { status });
  const ok = (id, result) => stringifyExact({ jsonrpc: "2.0", id, result });
  const hang = (_u, init) => new Promise((_, reject) => init.signal.addEventListener("abort", () => reject(init.signal.reason), { once: true }));
  const refused = async () => {
    throw new TypeError("fetch failed");
  };
  assert.equal(await kind(refused), "unavailable");
  assert.equal(await within(kind(hang, { timeoutMs: 50 }), 2000, "the hanging lookup"), "timeout");
  assert.equal(await kind(text(() => "<html>", 502)), "unavailable");
  assert.equal(await kind(text(() => "<html>")), "malformed");
  assert.equal(await kind(text((id) => ok(id + 1n, unknown()))), "malformed", "the answer to another request");
  assert.equal(await kind(text((id) => ok(id, included(0)))), "malformed", "an answer about another transaction");
  assert.equal(await kind(text((id) => ok(id, { ...unknown(), status: "PENDING" }))), "malformed");
  assert.equal(await kind(text((id) => ok(id, unknown()) + " ".repeat(64 * 1024))), "malformed", "over 64 KiB");
  assert.equal(await kind(text((id) => ok(id, unknown()))), "resolved", "the control");
  assert.equal(await kind(text((id) => ok(id, unknown())), { url: "file:///etc/passwd" }), "refused");

  // The process-wide limit applies: with no slot and no queue, nothing is sent.
  const full = new ConcurrencyLimiter(1, 0);
  const release = await full.acquire(new AbortController().signal);
  let sent = 0;
  assert.equal(await kind(async () => sent++, { limiter: full }), "overloaded");
  assert.equal(sent, 0);
  release();
  assert.deepEqual(full.stats(), { active: 0, queued: 0 });
});

test("a malformed hash is refused before any request", async () => {
  const good = HASHES[0];
  assert.deepEqual(parseTransactionHash(good), { ok: true, hash: good });
  const bad = [undefined, "", good.slice(2), good.slice(0, -1), good + "0", "0x" + good.slice(2).toUpperCase(), ` ${good}`, "0x" + "zz".repeat(32), [good], [good, good]];
  assert.equal(bad.length, 10);
  const node = stubNode({ location: included(0) });
  for (const h of bad) {
    assert.deepEqual(parseTransactionHash(h), { ok: false }, String(h));
    await assert.rejects(rpc.getTransactionLocation(h, opts(node)), { kind: "refused" }, String(h));
  }
  assert.equal(node.calls.length, 0);
});
