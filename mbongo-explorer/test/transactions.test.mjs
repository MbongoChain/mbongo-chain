// EXP-3 Phase 1: transactions by position. Runs against lib/ compiled to
// .test-build/ as ESM, with an in-process stub node serving blocks built from
// the shared wire fixture test-vectors/rpc/compute-task-rpc-v3.json (a real
// rpc_v0.3 block: Transfer, ComputeTask, AnchorReceipt, in body order).
// No real node is contacted, and nothing is submitted.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

import * as rpc from "../.test-build/lib/rpc.js";
import { ConcurrencyLimiter } from "../.test-build/lib/limiter.js";
import { parseExact, stringifyExact } from "../.test-build/lib/exact-json.js";
import { formatInteger } from "../.test-build/lib/format.js";
import { normalizeBlock } from "../.test-build/lib/blocks.js";
import {
  getTransactionAt,
  MAX_POSITION,
  parseBlockRef,
  parseIndex,
  transactionHref,
  transactionPage,
  transactionView,
  TX_PAGE_SIZE,
} from "../.test-build/lib/transactions.js";

const read = (p) => readFileSync(new URL(`../../test-vectors/${p}`, import.meta.url), "utf8");
const V3 = parseExact(read("rpc/compute-task-rpc-v3.json"));
const CHAIN = JSON.parse(read("rpc/chain-info-rpc-v1.json")).chains.dev.result;
assert.equal(V3.fixture_version, 3n);
const FIXTURE_TXS = V3.block.object.body.transactions;
assert.equal(FIXTURE_TXS.length, 3);
const MINIMAL_TASK_ID = "0x" + V3.transactions.find((t) => t.name === "minimal").expected.task_id;
// The fixture block's AnchorReceipt answers the vector's canonical task (see the vector's block note).
const CANONICAL_TASK_ID = "0x" + V3.transactions.find((t) => t.name === "canonical").expected.task_id;

const U64_MAX = 2n ** 64n - 1n;
const U128_MAX = 2n ** 128n - 1n;
const URL_A = "http://stub-a.test:9944";
const H = (h) => "0x" + "ab" + BigInt(h).toString(16).padStart(62, "0");
const STATE = (h) => "0x" + "5e" + BigInt(h).toString(16).padStart(62, "0");
const ZERO = "0x" + "00".repeat(32);
const clone = (o) => parseExact(stringifyExact(o));

const blockAt = (h, transactions) => ({
  header: {
    parent_hash: h === 0n ? ZERO : H(h - 1n),
    state_root: STATE(h),
    transactions_root: "0x" + "77".repeat(32),
    timestamp: h === 0n ? 0n : 1_700_000_000n + h,
    height: h,
    producer: h === 0n ? ZERO : CHAIN.authorities[0],
  },
  body: { transactions },
  producer_signature: h === 0n ? "0x" + "00".repeat(64) : "0x" + "99".repeat(64),
});

/** A stub node over a chain whose block bodies come from `bodies(h)`. Counts calls and calls in flight. */
function stubNode({ tip = 3n, bodies = () => [], genesisHash = H(0n), delayMs = 0 } = {}) {
  const calls = [];
  const state = { inFlight: 0, maxInFlight: 0 };
  const fetch = async (_u, init) => {
    const req = parseExact(init.body);
    calls.push(req.method);
    state.inFlight++;
    state.maxInFlight = Math.max(state.maxInFlight, state.inFlight);
    try {
      if (delayMs) await new Promise((r) => setTimeout(r, delayMs));
      const reply = (result) => new Response(stringifyExact({ jsonrpc: "2.0", result, id: req.id }), { status: 200 });
      switch (req.method) {
        case "get_block_height":
          return reply(tip);
        case "get_latest_block_hash":
          return reply(H(tip));
        case "get_chain_info":
          return reply({ ...CHAIN, genesis_hash: genesisHash });
        case "get_block_by_height": {
          const h = req.params.height;
          if (h > tip) return new Response(stringifyExact({ jsonrpc: "2.0", error: { code: -32603n, message: "x" }, id: req.id }), { status: 500 });
          return reply(blockAt(h, bodies(h)));
        }
        default:
          throw new Error("unexpected method " + req.method);
      }
    } finally {
      state.inFlight--;
    }
  };
  return { fetch, calls, state };
}
const opts = (node, extra = {}) => ({ url: URL_A, fetch: node.fetch, limiter: new ConcurrencyLimiter(2, 8), ...extra });

test("a block's transactions are read in body order, with every recorded field exact and associated to their block", async () => {
  const node = stubNode({ tip: 3n, bodies: (h) => (h === 2n ? clone(FIXTURE_TXS) : []) });
  const types = [];
  for (let i = 0; i < 3; i++) {
    const r = await getTransactionAt(2n, i, undefined, opts(node));
    assert.equal(r.status, "OK");
    assert.equal(r.count, 3);
    assert.equal(r.block.header.height, 2n, "the transaction comes from the block at the asked height");
    assert.deepEqual(r.hash, { status: "OK", hash: H(2n) }, "the block hash from its successor, never the state root");
    assert.notEqual(r.hash.hash, r.block.header.state_root);
    const f = FIXTURE_TXS[i];
    assert.equal(r.tx.position, i);
    assert.equal(r.tx.sender, f.sender);
    assert.equal(r.tx.receiver, f.receiver);
    assert.equal(r.tx.amount, f.amount);
    assert.equal(r.tx.nonce, f.nonce);
    assert.equal(r.tx.signature, f.signature);
    types.push(r.tx.type);
  }
  assert.deepEqual(types, ["Transfer", "ComputeTask", "AnchorReceipt"]);
  const [transfer, task, anchor] = await Promise.all([0, 1, 2].map((i) => getTransactionAt(2n, i, undefined, opts(node))));
  assert.deepEqual(transfer.tx.payload, { kind: "None" });
  assert.equal(transfer.tx.amount, 5n);
  assert.equal(task.tx.payload.kind, "ComputeTask");
  assert.equal(task.tx.payload.taskId, MINIMAL_TASK_ID, "the task id the shared vector expects, derived by the SDK");
  assert.equal(task.tx.payload.executionSpecBytes, 0);
  assert.equal(anchor.tx.payload.kind, "AnchorReceipt");
  const receipt = FIXTURE_TXS[2].payload.AnchorReceipt;
  assert.equal(anchor.tx.payload.taskId, "0x" + receipt.task_id.map((b) => Number(b).toString(16).padStart(2, "0")).join(""));
  assert.equal(anchor.tx.payload.executor, receipt.executor);
  assert.equal(anchor.tx.payload.metadataBytes, 0);
  assert.equal(anchor.tx.payload.taskId, CANONICAL_TASK_ID, "the receipt carries the canonical task id it answers, as the vector states");
});

test("zero, one and many transactions: pages of 50 in body order, each position exactly once", async () => {
  const many = Array.from({ length: 120 }, (_, i) => ({ ...clone(FIXTURE_TXS[0]), nonce: BigInt(i) }));
  const empty = transactionPage(blockAt(1n, []), 0);
  assert.deepEqual(empty, { status: "OK", total: 0, page: 0, pageCount: 1, rows: [] });
  assert.equal(transactionPage(blockAt(1n, []), 1).status, "OUT_OF_RANGE");
  const one = transactionPage(blockAt(1n, [clone(FIXTURE_TXS[0])]), 0);
  assert.equal(one.total, 1);
  assert.deepEqual(one.rows.map((r) => r.position), [0]);
  assert.equal(TX_PAGE_SIZE, 50);
  const pages = [0, 1, 2].map((p) => transactionPage(blockAt(3n, many), p));
  assert.deepEqual(pages.map((p) => p.rows.length), [50, 50, 20]);
  assert.ok(pages.every((p) => p.pageCount === 3 && p.total === 120));
  const positions = pages.flatMap((p) => p.rows.map((r) => r.position));
  assert.deepEqual(positions, Array.from({ length: 120 }, (_, i) => i), "every position once, in order");
  assert.deepEqual(pages.flatMap((p) => p.rows.map((r) => r.nonce)), Array.from({ length: 120 }, (_, i) => BigInt(i)), "row i is body transaction i");
  assert.deepEqual(transactionPage(blockAt(3n, many), 3), { status: "OUT_OF_RANGE", total: 120, page: 3, pageCount: 3 });
});

test("a position outside its block, or a block above the tip, is not found and never wraps", async () => {
  const node = stubNode({ tip: 3n, bodies: (h) => (h === 2n ? clone(FIXTURE_TXS) : []) });
  const past = await getTransactionAt(2n, 3, undefined, opts(node));
  assert.equal(past.status, "POSITION_NOT_FOUND");
  assert.equal(past.count, 3);
  const none = await getTransactionAt(1n, 0, undefined, opts(node));
  assert.equal(none.status, "POSITION_NOT_FOUND");
  assert.equal(none.count, 0);
  assert.deepEqual(await getTransactionAt(4n, 0, undefined, opts(node)), { status: "BLOCK_NOT_FOUND", tip: 3n });
  assert.deepEqual(await getTransactionAt(U64_MAX, 0, undefined, opts(node)), { status: "BLOCK_NOT_FOUND", tip: 3n });
});

test("a positional reference carries its block hash and reports when that block has changed", async () => {
  const node = stubNode({ tip: 3n, bodies: () => clone(FIXTURE_TXS) });
  assert.equal((await getTransactionAt(2n, 1, undefined, opts(node))).reference, "NONE");
  assert.equal((await getTransactionAt(2n, 1, H(2n), opts(node))).reference, "SAME");
  assert.equal((await getTransactionAt(2n, 1, H(77n), opts(node))).reference, "CHANGED", "a different block at the same height");
  assert.equal((await getTransactionAt(2n, 9, H(77n), opts(node))).reference, "CHANGED", "also reported when the position is gone");
  // Block 0's hash cannot be established when the node's genesis hash contradicts it.
  const contradicted = stubNode({ tip: 3n, bodies: () => clone(FIXTURE_TXS), genesisHash: H(99n) });
  const g = await getTransactionAt(0n, 0, H(0n), opts(contradicted));
  assert.equal(g.hash.status, "HASH_UNAVAILABLE");
  assert.equal(g.reference, "UNKNOWN", "never SAME without an established hash");
  // Links carry the block hash only when it was established.
  assert.equal(transactionHref(2n, 1, { status: "OK", hash: H(2n) }), `/block/2/tx/1?block=${H(2n)}`);
  assert.equal(transactionHref(0n, 0, { status: "HASH_UNAVAILABLE", reason: "inconsistent" }), "/block/0/tx/0");
});

test("u64 and u128 transaction fields stay exact bigints", () => {
  const block = normalizeBlock(blockAt(2n, [{ ...clone(FIXTURE_TXS[0]), amount: U128_MAX, nonce: U64_MAX }]));
  const v = transactionView(block.body.transactions[0], 0);
  assert.equal(v.amount, U128_MAX);
  assert.equal(v.nonce, U64_MAX);
  assert.equal(formatInteger(v.amount), "340282366920938463463374607431768211455");
  assert.equal(formatInteger(v.nonce), "18446744073709551615");
});

test("malformed transaction data is refused as malformed, never shown", async () => {
  const bad = [
    ["unknown type", { tx_type: "Mint" }],
    ["sender not hex", { sender: "<script>alert(1)</script>" }],
    ["short receiver", { receiver: "0x1234" }],
    ["amount above u128", { amount: U128_MAX + 1n }],
    ["negative nonce", { nonce: -1n }],
    ["nonce above u64", { nonce: U64_MAX + 1n }],
    ["unknown payload variant", { payload: { Foo: {} } }],
    ["short signature", { signature: "0x12" }],
    ["uppercase hex", { sender: FIXTURE_TXS[0].sender.toUpperCase().replace("0X", "0x") }],
  ];
  assert.equal(bad.length, 9);
  for (const [name, change] of bad) {
    const node = stubNode({ tip: 3n, bodies: (h) => (h === 2n ? [{ ...clone(FIXTURE_TXS[0]), ...change }] : []) });
    await assert.rejects(getTransactionAt(2n, 0, undefined, opts(node)), { kind: "malformed" }, name);
  }
  // A missing field is malformed too, not filled in.
  const missing = clone(FIXTURE_TXS[0]);
  delete missing.nonce;
  await assert.rejects(getTransactionAt(2n, 0, undefined, opts(stubNode({ tip: 3n, bodies: () => [missing] }))), { kind: "malformed" });
});

test("a ComputeTask whose task id the SDK cannot derive shows it as unavailable, not guessed", () => {
  // Through normalizeBlock, as every block the Explorer reads: a u8 version the SDK does not implement.
  const task = clone(FIXTURE_TXS[1]);
  task.payload.ComputeTask.version = 200n;
  const block = normalizeBlock(blockAt(2n, [clone(FIXTURE_TXS[0]), task]));
  const v = transactionView(block.body.transactions[1], 1);
  assert.equal(v.payload.kind, "ComputeTask");
  assert.equal(v.payload.taskId, null);
  assert.equal(v.payload.version, 200);
});

test("route parameters are strict: positions, pages and block references", () => {
  const ok = { 0: "0", 7: "007", 42: "42", [MAX_POSITION]: String(MAX_POSITION) };
  for (const [value, input] of Object.entries(ok)) assert.deepEqual(parseIndex(input), { ok: true, value: Number(value) }, input);
  for (const input of [String(MAX_POSITION + 1), "99999999999", "-1", "1e3", "0x1", " 1", "1 ", "", "1.0", "%31", ["1", "2"], undefined, "<script>"]) {
    assert.equal(parseIndex(input).ok, false, JSON.stringify(input));
  }
  assert.deepEqual(parseBlockRef(undefined), { ok: true });
  assert.deepEqual(parseBlockRef(H(2n)), { ok: true, hash: H(2n) });
  for (const input of [H(2n).toUpperCase(), "0x12", H(2n) + "0", "ab".repeat(32), [H(2n), H(3n)], "<script>"]) {
    assert.equal(parseBlockRef(input).ok, false, JSON.stringify(input));
  }
});

test("an unreachable node is unavailable and an overloaded limiter is overloaded, with nothing sent past the limit", async () => {
  const down = async () => {
    throw new TypeError("fetch failed");
  };
  await assert.rejects(getTransactionAt(2n, 0, undefined, { url: URL_A, fetch: down, limiter: new ConcurrencyLimiter(2, 8) }), { kind: "unavailable" });
  let sent = 0;
  let release;
  const gate = new Promise((r) => (release = r));
  const held = async (_u, init) => {
    sent++;
    await gate;
    const req = parseExact(init.body);
    return new Response(stringifyExact({ jsonrpc: "2.0", result: 3n, id: req.id }));
  };
  const limiter = new ConcurrencyLimiter(1, 0);
  const first = rpc.getBlockHeight({ url: URL_A, fetch: held, limiter });
  await new Promise((r) => setImmediate(r));
  await assert.rejects(getTransactionAt(2n, 0, undefined, { url: URL_A, fetch: held, limiter }), { kind: "overloaded" });
  assert.equal(sent, 1, "the refused read sent nothing");
  release();
  await first;
});

test("concurrent transaction reads stay within the limiter, read-only, and never confuse the state root with a hash", async () => {
  const node = stubNode({ tip: 5n, bodies: () => clone(FIXTURE_TXS), delayMs: 3 });
  const limiter = new ConcurrencyLimiter(2, 8);
  const results = await Promise.all(
    [0, 1, 2].flatMap((i) => [getTransactionAt(4n, i, undefined, { url: URL_A, fetch: node.fetch, limiter })]),
  );
  assert.equal(results.length, 3);
  assert.ok(results.every((r) => r.status === "OK" && r.hash.hash === H(4n) && r.hash.hash !== r.block.header.state_root));
  assert.ok(node.state.maxInFlight <= 2, `at most 2 in flight (saw ${node.state.maxInFlight})`);
  assert.deepEqual(limiter.stats(), { active: 0, queued: 0 });
  for (const m of new Set(node.calls)) assert.ok(rpc.READ_METHODS.includes(m), m);
  assert.ok(!node.calls.includes("submit_transaction") && !node.calls.includes("produce_block"));
  assert.deepEqual([...rpc.READ_METHODS], ["ping", "get_block_height", "get_latest_block_hash", "get_block_by_height", "get_chain_info"]);
});
