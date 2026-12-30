// EXP-3 Phase 1: transactions by position. EXP-4A2: the canonical transaction
// hash a detail page shows, derived by the SDK, against the shared vectors.
// Runs against lib/ compiled to .test-build/ as ESM, with an in-process stub
// node serving blocks built from the shared wire fixture
// test-vectors/rpc/compute-task-rpc-v3.json (a real rpc_v0.3 block: Transfer,
// ComputeTask, AnchorReceipt, in body order).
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
  canonicalTransactionHash,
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
  assert.deepEqual([...rpc.READ_METHODS], ["ping", "get_block_height", "get_latest_block_hash", "get_block_by_height", "get_chain_info", "get_transaction_location"]);
});

// ── EXP-4A2: canonical transaction hashes ────────────────────────────────

const NB = JSON.parse(read("transaction/nonce-boundary-v2.json"));
const RX = JSON.parse(read("receipt/receipt-v1.json"));
assert.equal(NB.fixture_version, 2);
assert.equal(RX.fixture_version, 1);
const TX_HASH = /^0x[0-9a-f]{64}$/;

/** A nonce-boundary-v2 plain vector as a wire transaction, built from its declared fields. */
const plainVector = (name) => {
  const c = NB.plain.find((v) => v.name === name);
  assert.ok(c, `vector ${name} exists`);
  const t = c.transaction;
  assert.equal(t.sender, "<test_key>");
  return {
    tx: {
      tx_type: t.tx_type,
      sender: "0x" + RX.test_key.public_key,
      receiver: "0x" + t.receiver,
      amount: BigInt(t.amount),
      nonce: BigInt(t.nonce),
      payload: "None",
      signature: "0x" + c.expected.transaction_signature,
    },
    hash: "0x" + c.expected.transaction_hash,
  };
};

// The shared vectors with an authoritative transaction hash used here: the
// three transactions of the rpc_v0.3 block (as a node serves them), and three
// nonce-boundary-v2 cases for Stake and the u128 and u64 extremes. The SDK's
// own suite covers every vector; these check the Explorer's path to it.
const HASH_VECTORS = [
  ...FIXTURE_TXS.map((tx, i) => ({
    name: `rpc-v3 block ${V3.block.transactions[i]}`,
    tx: clone(tx),
    hash: "0x" + V3.block.expected.transaction_hashes[i],
  })),
  ...["stake-nonce-seven", "transfer-amount-u128-max", "transfer-nonce-u64-max"].map((name) => ({ name, ...plainVector(name) })),
];

test("each transaction type's hash, read through the block data layer, equals the shared vector", async () => {
  assert.equal(HASH_VECTORS.length, 6, "six vector transactions");
  const node = stubNode({ tip: 3n, bodies: (h) => (h === 2n ? HASH_VECTORS.map((v) => clone(v.tx)) : []) });
  const seen = [];
  for (const [i, v] of HASH_VECTORS.entries()) {
    const r = await getTransactionAt(2n, i, H(2n), opts(node));
    assert.equal(r.status, "OK", v.name);
    assert.equal(r.reference, "SAME");
    assert.match(r.tx.hash, TX_HASH, `${v.name}: 0x and 64 lowercase hex`);
    assert.equal(r.tx.hash.length, 66);
    assert.equal(r.tx.hash, v.hash, `${v.name}: the vector's transaction hash`);
    seen.push([r.tx.type, r.tx.hash]);
  }
  assert.deepEqual([...new Set(seen.map(([type]) => type))].sort(), ["AnchorReceipt", "ComputeTask", "Stake", "Transfer"], "all four types");
  assert.equal(new Set(seen.map(([, h]) => h)).size, 6, "six distinct hashes");
  assert.equal(HASH_VECTORS[4].tx.amount, U128_MAX, "u128::MAX amount, not truncated");
  assert.equal(HASH_VECTORS[5].tx.nonce, U64_MAX);
  for (const m of new Set(node.calls)) assert.ok(rpc.READ_METHODS.includes(m), m);
});

test("the transaction hash is never a task id, a block hash, a header root or a signature", async () => {
  const node = stubNode({ tip: 3n, bodies: (h) => (h === 2n ? clone(FIXTURE_TXS) : []) });
  const [transfer, task, anchor] = await Promise.all([0, 1, 2].map((i) => getTransactionAt(2n, i, undefined, opts(node))));
  assert.equal(task.tx.payload.taskId, MINIMAL_TASK_ID);
  assert.notEqual(task.tx.hash, task.tx.payload.taskId, "not the ComputeTask id");
  assert.notEqual(anchor.tx.hash, anchor.tx.payload.taskId, "not the receipt's task id");
  for (const r of [transfer, task, anchor]) {
    assert.match(r.tx.hash, TX_HASH);
    const header = r.block.header;
    for (const other of [r.hash.hash, header.parent_hash, header.state_root, header.transactions_root, ZERO, r.tx.sender, r.tx.receiver]) {
      assert.notEqual(r.tx.hash, other);
    }
    assert.ok(!r.tx.signature.startsWith(r.tx.hash), "not a slice of the signature");
  }
});

test("a transaction the SDK cannot encode is shown with every field and its hash unavailable", async () => {
  const task = (change) => {
    const t = clone(FIXTURE_TXS[1]);
    change(t.payload.ComputeTask);
    return t;
  };
  const anchor = (change) => {
    const t = clone(FIXTURE_TXS[2]);
    change(t.payload.AnchorReceipt);
    return t;
  };
  const cases = [
    ["ComputeTask version 2", task((p) => (p.version = 2n))],
    ["ComputeTask version 0", task((p) => (p.version = 0n))],
    ["ComputeTask execution_spec of 1025 bytes", task((p) => (p.execution_spec = new Array(1025).fill(7n)))],
    ["AnchorReceipt version 2", anchor((p) => (p.version = 2n))],
    ["AnchorReceipt metadata of 4097 bytes", anchor((p) => (p.metadata = new Array(4097).fill(1n)))],
  ];
  assert.equal(cases.length, 5);
  for (const [name, bad] of cases) {
    // The refused transaction sits between two the SDK encodes.
    const node = stubNode({ tip: 3n, bodies: (h) => (h === 2n ? [clone(FIXTURE_TXS[0]), bad, clone(FIXTURE_TXS[0])] : []) });
    const r = await getTransactionAt(2n, 1, H(2n), opts(node));
    assert.equal(r.status, "OK", `${name}: the transaction is still shown`);
    assert.strictEqual(r.tx.hash, null, `${name}: unavailable, never invented`);
    assert.equal(r.tx.type, bad.tx_type);
    assert.equal(r.tx.sender, bad.sender);
    assert.equal(r.tx.receiver, bad.receiver);
    assert.equal(r.tx.amount, bad.amount);
    assert.equal(r.tx.nonce, bad.nonce);
    assert.equal(r.tx.signature, bad.signature);
    assert.equal(r.tx.payload.kind, Object.keys(bad.payload)[0]);
    assert.equal(r.reference, "SAME", `${name}: the block reference is still checked`);
    assert.deepEqual(r.hash, { status: "OK", hash: H(2n) }, "the block hash is unaffected");
    const neighbour = await getTransactionAt(2n, 0, H(2n), opts(node));
    assert.equal(neighbour.tx.hash, "0x" + V3.block.expected.transaction_hashes[0], `${name}: its neighbours still hash`);
  }
});

test("structurally malformed input is refused as unavailable, never hashed into a value", () => {
  const base = clone(FIXTURE_TXS[0]);
  assert.equal(canonicalTransactionHash(base), "0x" + V3.block.expected.transaction_hashes[0], "the control hashes");
  const multi = clone(FIXTURE_TXS[1]);
  multi.payload.AnchorReceipt = clone(FIXTURE_TXS[2].payload.AnchorReceipt);
  const missing = clone(base);
  delete missing.receiver;
  const bad = [
    ["unknown type", { ...base, tx_type: "Mint" }],
    ["uppercase sender", { ...base, sender: base.sender.toUpperCase().replace("0X", "0x") }],
    ["short receiver", { ...base, receiver: "0x1234" }],
    ["amount as a number", { ...base, amount: 5 }],
    ["amount above u128", { ...base, amount: U128_MAX + 1n }],
    ["nonce above u64", { ...base, nonce: U64_MAX + 1n }],
    ["two payload variants", multi],
    ["short signature", { ...base, signature: "0x12" }],
    ["missing receiver", missing],
  ];
  assert.equal(bad.length, 9);
  for (const [name, tx] of bad) {
    const before = stringifyExact(tx);
    assert.strictEqual(canonicalTransactionHash(tx), null, name);
    assert.equal(stringifyExact(tx), before, `${name}: input unchanged`);
  }
});

test("a failure that is not an SDK refusal is thrown, not shown as an unavailable hash", () => {
  const tx = clone(FIXTURE_TXS[0]);
  Object.defineProperty(tx, "sender", {
    enumerable: true,
    get() {
      throw new Error("unrelated failure");
    },
  });
  assert.throws(() => canonicalTransactionHash(tx), { message: "unrelated failure" });
});

test("hashes change nothing else: table rows are not hashed, links stay positional, a changed block is still reported", async () => {
  const many = Array.from({ length: 120 }, (_, i) => ({ ...clone(FIXTURE_TXS[0]), nonce: BigInt(i) }));
  const pages = [0, 1, 2].map((p) => transactionPage(blockAt(3n, many), p));
  assert.deepEqual(pages.map((p) => p.rows.length), [50, 50, 20]);
  assert.ok(pages.every((p) => p.rows.every((row) => !("hash" in row))), "no table row carries or computes a hash");
  assert.deepEqual(pages.flatMap((p) => p.rows.map((r) => r.position)), Array.from({ length: 120 }, (_, i) => i));
  assert.equal(
    transactionHref(2n, 1, { status: "OK", hash: H(2n) }),
    `/block/2/tx/1?block=${H(2n)}`,
    "the link is a position and its block, never a transaction hash",
  );
  // A link made from another block: the warning holds, and the hash shown is
  // that of what the position holds now.
  const node = stubNode({ tip: 3n, bodies: () => clone(FIXTURE_TXS) });
  const moved = await getTransactionAt(2n, 0, H(77n), opts(node));
  assert.equal(moved.reference, "CHANGED");
  assert.equal(moved.tx.hash, "0x" + V3.block.expected.transaction_hashes[0]);
  const gone = await getTransactionAt(2n, 9, H(77n), opts(node));
  assert.equal(gone.status, "POSITION_NOT_FOUND");
  assert.equal(gone.reference, "CHANGED");
  assert.ok(!("tx" in gone), "no hash where there is no transaction");
  for (const m of new Set(node.calls)) assert.ok(rpc.READ_METHODS.includes(m), m);
});
