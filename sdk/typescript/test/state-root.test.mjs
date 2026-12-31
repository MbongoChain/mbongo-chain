// TypeScript side of the shared state commitment vectors
// (test-vectors/state/state-root-v1.json, RFC 0006 section 4 and rule (w)).
// Rust reads the same file: crates/mbongo-core/tests/state_root_vectors.rs
// recomputes the roots, and crates/mbongo-node/src/backend_state_tests.rs
// produces the blocks on a node.
//
// The SDK has no state-root function: the node computes the root. So this file
// recomputes it from the vector's inputs, with SCALE laid out here by hand.
// The bytes of a task and of a receipt come from the SDK's own encoders, fed
// with the fields of their own fixtures. No expected value is ever hashed in
// place of a derived one: the parent of each block is the root derived for the
// block before it.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { blake3 } from "@noble/hashes/blake3.js";

import { computeTaskId, encodeComputeTask, encodeReceipt } from "../dist/index.js";

const load = (rel) => JSON.parse(readFileSync(new URL(rel, import.meta.url), "utf8"));
const S = load("../../../test-vectors/state/state-root-v1.json");
const CT = load("../../../test-vectors/compute-task/compute-task-v2.json");
const BIND = load("../../../test-vectors/compute-task/anchor-binding-v2.json");
assert.equal(S.fixture_version, 1, "state-root fixture: unsupported schema version");
assert.equal(CT.fixture_version, 2, "compute-task fixture: unsupported schema version");
assert.equal(BIND.fixture_version, 2, "binding fixture: unsupported schema version");

const unhex = (s) => {
  assert.ok(/^([0-9a-f]{2})*$/.test(s), "lowercase even-length hex");
  return Uint8Array.from(s.match(/../g) ?? [], (b) => parseInt(b, 16));
};
const hex = (u8) => Array.from(u8, (b) => b.toString(16).padStart(2, "0")).join("");
const cat = (...parts) => Uint8Array.from(parts.flatMap((p) => [...p]));
const ascii = (s) => new TextEncoder().encode(s);
const uint = (value, width) => {
  let v = BigInt(value);
  const out = new Uint8Array(width);
  for (let i = 0; i < width; i++, v >>= 8n) out[i] = Number(v & 0xffn);
  assert.equal(v, 0n, `${value} fits in ${width} bytes`);
  return out;
};
/** A SCALE compact length: the one- and two-byte modes are all this file needs. */
const compact = (n) => {
  assert.ok(n < 2 ** 14, "compact length");
  return n < 64 ? uint(n * 4, 1) : uint(n * 4 + 1, 2);
};
const vec = (bytes) => cat(compact(bytes.length), bytes);

const DOMAIN = ascii("mbongo:state:v1");
const stateRoot = (previous, encoded) => blake3(cat(DOMAIN, previous, encoded));

const one = (list, name) => {
  const found = list.filter((x) => x.name === name);
  assert.equal(found.length, 1, `exactly one entry named ${name}`);
  return found[0];
};

/** The registered tasks and the anchored receipt, as their entries hold them. */
const REGISTERED = ["canonical", "empty-spec"].map((name) => {
  const t = one(CT.tasks, name).task;
  const s = t.execution_spec;
  const task = {
    version: t.version,
    submitter: unhex(t.submitter),
    executor: unhex(t.executor),
    salt: unhex(t.salt),
    inputCommitment: unhex(t.input_commitment),
    executionSpec: s.pattern === "repeat" ? new Uint8Array(s.length).fill(unhex(s.byte)[0]) : unhex(s.hex),
  };
  return { key: hex(computeTaskId(task)), value: encodeComputeTask(task) };
});
const ANCHORED = (() => {
  const v = one(BIND.vectors, "bound-named-executor");
  const r = v.receipt;
  assert.equal(r.metadata.length, 0, "the anchored receipt has empty metadata");
  const receipt = {
    version: r.version,
    taskId: unhex(r.task_id),
    inputCommitment: unhex(r.input_commitment),
    outputCommitment: unhex(r.output_commitment),
    executor: unhex(r.executor),
    metadata: new Uint8Array(0),
    signature: unhex(v.expected.executor_signature),
  };
  return [{ key: r.task_id, value: encodeReceipt(receipt) }];
})();

/** An entry's value, built from what the entry states and never from `value`. */
function entryValue(e) {
  if (e.kind === 0) return cat(unhex(e.key), uint(e.balance, 16), uint(e.nonce, 8));
  const known = { 1: REGISTERED, 2: ANCHORED }[e.kind];
  assert.ok(known, `unknown kind ${e.kind}`);
  const found = known.filter((k) => k.key === e.key);
  assert.equal(found.length, 1, `one kind ${e.kind} entry for ${e.key}`);
  return found[0].value;
}
const encodeChanges = (changes) =>
  cat(compact(changes.length), ...changes.map((e) => cat(uint(e.kind, 1), unhex(e.key), vec(entryValue(e)))));
const encodeAllocations = (allocations) =>
  cat(compact(allocations.length), ...allocations.map((a) => cat(unhex(a.address), uint(a.amount, 16))));

/** Every root of a document, recomputed in chain order. */
function roots(doc) {
  const file = ascii(doc.genesis.file);
  const chainId = blake3(cat(ascii("mbongo:chain-id:v1"), file));
  const out = [stateRoot(chainId, encodeAllocations(JSON.parse(doc.genesis.file).allocations))];
  for (const b of [...doc.blocks, doc.production]) out.push(stateRoot(out.at(-1), encodeChanges(b.changes)));
  return out.map(hex);
}
const expectedRoots = [S.genesis, ...S.blocks, S.production].map((x) => x.state_root);

test("the fixture holds the cases it states", () => {
  assert.deepEqual({ ...S.domain }, { ascii: "mbongo:state:v1", hex: hex(DOMAIN), length: DOMAIN.length });
  assert.equal(S.genesis.allocations.length, 5);
  assert.deepEqual(S.blocks.map((b) => b.changes.length), [0, 2, 1, 2, 2, 4, 2, 0, 4]);
  assert.deepEqual(S.blocks.map((b) => b.height), [1, 2, 3, 4, 5, 6, 7, 8, 9]);
  assert.equal(S.production.height, 10);
  assert.equal(S.production.changes.length, 3);
  assert.deepEqual(S.production.candidates.filter((c) => c.included).map((c) => c.id), ["p2", "p4"]);
  assert.equal(S.production.candidates.length, 5);
  const kinds = [...S.blocks, S.production].flatMap((b) => b.changes.map((e) => e.kind));
  assert.deepEqual([0, 1, 2].map((k) => kinds.filter((x) => x === k).length), [17, 2, 1]);
});

test("state_root(0) is that of the genesis file", () => {
  const g = S.genesis;
  const file = JSON.parse(g.file);
  assert.deepEqual(
    file.allocations,
    g.allocations.map(({ address, amount }) => ({ address, amount })),
  );
  assert.equal(file.allocations.reduce((sum, a) => sum + BigInt(a.amount), 0n), 2n ** 128n - 1n);
  assert.equal(hex(blake3(cat(ascii("mbongo:chain-id:v1"), ascii(g.file)))), g.chain_id);
  assert.equal(hex(encodeAllocations(file.allocations)), g.allocations_encoding);
  assert.equal(roots(S)[0], g.state_root);
});

test("each entry's value is the encoding of what it states", () => {
  let entries = 0;
  for (const b of [...S.blocks, S.production]) {
    for (const e of b.changes) {
      assert.equal(hex(entryValue(e)), e.value, `${b.name ?? "production"} ${e.kind} ${e.key}`);
      entries += 1;
    }
  }
  assert.equal(entries, 17 + 3);
});

test("entries are sorted by kind then key, one per key", () => {
  for (const b of [...S.blocks, S.production]) {
    const order = b.changes.map((e) => hex(uint(e.kind, 1)) + e.key);
    assert.deepEqual(order, [...new Set(order)].sort(), b.name ?? "production");
  }
});

test("every state_root is recomputed from the entries, chained from the genesis", () => {
  const derived = roots(S);
  assert.equal(derived.length, 1 + 9 + 1);
  assert.deepEqual(derived, expectedRoots);
  [...S.blocks, S.production].forEach((b, i) => {
    assert.equal(hex(encodeChanges(b.changes)), b.changes_encoding, `${b.name ?? "production"} changes`);
    assert.equal(derived[i], b.parent_state_root, `${b.name ?? "production"} parent`);
  });
});

test("one altered input changes the root of its block and of every later one", () => {
  const firstDifference = (alter) => {
    const doc = structuredClone(S);
    alter(doc);
    const derived = roots(doc);
    const changed = derived.map((r, i) => r !== expectedRoots[i]);
    const first = changed.indexOf(true);
    assert.ok(changed.slice(first).every(Boolean), "later roots all differ");
    return first;
  };
  assert.equal(firstDifference((d) => (d.genesis.file = d.genesis.file.replace('"timestamp":', '"timestamp":1'))), 0);
  assert.equal(firstDifference((d) => (d.blocks[1].changes[0].balance = "106")), 2);
  assert.equal(firstDifference((d) => (d.blocks[4].changes[0].nonce += 1)), 5);
  assert.equal(firstDifference((d) => d.blocks[5].changes.reverse()), 6);
  assert.equal(firstDifference((d) => d.blocks[8].changes.pop()), 9);
});
