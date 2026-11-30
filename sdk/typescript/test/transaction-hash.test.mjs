// `transactionHash(tx)`: BLAKE3(SCALE(tx)) of any wire transaction, against
// every transaction case of the shared fixtures Rust also reads.
//
// Each wire transaction is built here from the fields a vector declares —
// never by decoding the vector's expected bytes — and then encoded by the
// SDK. Its bytes are compared with `full_transaction` wherever the vector
// carries them, and its hash with `transaction_hash` everywhere.
//
// Every entry of every section of the five files is accounted for in exactly
// one category, and each category's size is stated before it is checked.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

import * as sdk from "../dist/index.js";
import {
  transactionHash,
  computeTaskTransactionHash,
  anchorReceiptTransactionHash,
  wireComputeTaskToComputeTask,
  wireReceiptToReceipt,
  MbongoComputeTaskError,
  MbongoNumericRangeError,
  MbongoReceiptError,
  U64_MAX,
  U128_MAX,
} from "../dist/index.js";
// Internal: the package exports only the hash. Imported here by path so the
// encoded bytes themselves can be compared with the fixtures.
import { encodeTransaction } from "../dist/transaction.js";

const load = (rel) => JSON.parse(readFileSync(new URL(rel, import.meta.url), "utf8"));
const NB = load("../../../test-vectors/transaction/nonce-boundary-v2.json");
const AR = load("../../../test-vectors/transaction/anchor-receipt-v2.json");
const CT = load("../../../test-vectors/compute-task/compute-task-v2.json");
const AB = load("../../../test-vectors/compute-task/anchor-binding-v2.json");
const RPC = load("../../../test-vectors/rpc/compute-task-rpc-v3.json");
const RX = load("../../../test-vectors/receipt/receipt-v1.json");

for (const [name, doc, version] of [
  ["nonce-boundary", NB, 2],
  ["anchor-receipt", AR, 2],
  ["compute-task", CT, 2],
  ["anchor-binding", AB, 2],
  ["compute-task-rpc", RPC, 3],
  ["receipt", RX, 1],
]) {
  assert.equal(doc.fixture_version, version, `${name} fixture: unsupported schema version`);
}

const unhex = (s) => {
  assert.ok(/^[0-9a-f]*$/.test(s) && s.length % 2 === 0, `lowercase even-length hex: ${s.slice(0, 16)}`);
  return Uint8Array.from(s.match(/../g) ?? [], (b) => parseInt(b, 16));
};
const hex = (u8) => Array.from(u8, (b) => b.toString(16).padStart(2, "0")).join("");
const bare = (s) => s.replace(/^0x/, "");
const expand = (p) => {
  if (p.pattern === "literal") return Array.from(unhex(p.hex));
  assert.equal(p.pattern, "repeat", "byte pattern");
  return new Array(p.length).fill(parseInt(p.byte, 16));
};
/** A JSON number from a fixture, as the bigint the wire type requires. */
const big = (v) => {
  if (typeof v === "number") {
    assert.ok(Number.isSafeInteger(v), `fixture number ${v} is exact`);
    return BigInt(v);
  }
  return BigInt(v);
};
const clone = (tx) => structuredClone(tx);
const PUB = RX.test_key.public_key;
const ZERO = "00".repeat(32);

const receiptVector = (name) => {
  const v = RX.valid.find((r) => r.name === name);
  assert.ok(v, `receipt vector ${name} exists`);
  return v;
};
const wireReceipt = (r, signature) => ({
  version: r.version,
  task_id: Array.from(unhex(r.task_id)),
  input_commitment: Array.from(unhex(r.input_commitment)),
  output_commitment: Array.from(unhex(r.output_commitment)),
  executor: "0x" + r.executor,
  metadata: expand(r.metadata),
  signature: "0x" + signature,
});
const wireTask = (t) => ({
  version: t.version,
  submitter: "0x" + t.submitter,
  executor: "0x" + t.executor,
  salt: Array.from(unhex(t.salt)),
  input_commitment: Array.from(unhex(t.input_commitment)),
  execution_spec: expand(t.execution_spec),
});
const taskVector = (name) => {
  const v = CT.tasks.find((t) => t.name === name);
  assert.ok(v, `task vector ${name} exists`);
  return v;
};
/** A fixture's serde object, with its integer fields as bigint. */
const fromSerde = (o) => ({ ...o, amount: big(o.amount), nonce: big(o.nonce) });

// ── Inventory: every entry of every section, stated before it is checked ──

const SECTION_SIZES = {
  "nonce-boundary-v2 plain": [NB.plain, 9],
  "nonce-boundary-v2 anchor": [NB.anchor, 2],
  "nonce-boundary-v2 sdk_input_domain": [NB.sdk_input_domain, 2],
  "nonce-boundary-v2 malformed_encodings": [NB.malformed_encodings, 6],
  "nonce-boundary-v2 invalid_signatures": [NB.invalid_signatures, 4],
  "nonce-boundary-v2 state_transition": [NB.state_transition, 7],
  "anchor-receipt-v2 valid": [AR.valid, 2],
  "anchor-receipt-v2 encoding_only": [AR.encoding_only, 1],
  "anchor-receipt-v2 invalid": [AR.invalid, 2],
  "anchor-receipt-v2 serialized_transaction": [[AR.serialized_transaction], 1],
  "compute-task-v2 tasks": [CT.tasks, 4],
  "compute-task-v2 rejected": [CT.rejected, 1],
  "compute-task-v2 identity.variants": [CT.identity.variants, 5],
  "compute-task-v2 valid": [CT.valid, 3],
  "compute-task-v2 serialized_transaction": [[CT.serialized_transaction], 1],
  "anchor-binding-v2 vectors": [AB.vectors, 5],
  "compute-task-rpc-v3 transactions": [RPC.transactions, 3],
  "compute-task-rpc-v3 block transactions": [RPC.block.object.body.transactions, 3],
  "compute-task-rpc-v3 unknown_variant": [RPC.unknown_variant.examples, 3],
};
const TOTAL_ENTRIES = 64;

// Cases with a complete wire transaction and an authoritative hash.
const parity = [];
const add = (file, name, tx, full, hash) =>
  parity.push({ label: `${file} ${name}`, tx, full: full === null ? null : bare(full), hash: bare(hash) });

for (const c of NB.plain) {
  const t = c.transaction;
  add("nonce-boundary-v2 plain", c.name, {
    tx_type: t.tx_type,
    sender: "0x" + (t.sender === "<test_key>" ? PUB : t.sender),
    receiver: "0x" + t.receiver,
    amount: BigInt(t.amount),
    nonce: BigInt(t.nonce),
    payload: "None",
    signature: "0x" + c.expected.transaction_signature,
  }, c.expected.full_transaction, c.expected.transaction_hash);
}
const anchorTx = (rv, t, signature) => {
  const r = receiptVector(rv);
  assert.equal(t.sender, "<receipt.executor>");
  return {
    tx_type: "AnchorReceipt",
    sender: "0x" + r.receipt.executor,
    receiver: "0x" + t.receiver,
    amount: big(t.amount),
    nonce: big(t.nonce),
    payload: { AnchorReceipt: wireReceipt(r.receipt, r.expected.executor_signature) },
    signature: "0x" + signature,
  };
};
for (const c of NB.anchor) {
  add("nonce-boundary-v2 anchor", c.name, anchorTx(c.transaction.receipt_vector, c.transaction, c.expected.transaction_signature),
    c.expected.full_transaction, c.expected.transaction_hash);
}
for (const c of AR.valid) {
  add("anchor-receipt-v2 valid", c.name, anchorTx(c.transaction.receipt_vector, c.transaction, c.expected.transaction_signature),
    c.expected.full_transaction, c.expected.transaction_hash);
}
{
  const s = AR.serialized_transaction;
  const ref = AR.valid.find((c) => c.name === s.vector);
  add("anchor-receipt-v2 serialized_transaction", s.vector, fromSerde(s.object), ref.expected.full_transaction, ref.expected.transaction_hash);
}
for (const c of CT.valid) {
  const task = taskVector(c.task_vector).task;
  assert.equal(c.transaction.sender, "<task.submitter>");
  add("compute-task-v2 valid", c.name, {
    tx_type: "ComputeTask",
    sender: "0x" + task.submitter,
    receiver: "0x" + c.transaction.receiver,
    amount: big(c.transaction.amount),
    nonce: big(c.transaction.nonce),
    payload: { ComputeTask: wireTask(task) },
    signature: "0x" + c.expected.transaction_signature,
  }, c.expected.full_transaction, c.expected.transaction_hash);
}
{
  const s = CT.serialized_transaction;
  const ref = CT.valid.find((c) => c.name === s.vector);
  add("compute-task-v2 serialized_transaction", s.vector, fromSerde(s.object), ref.expected.full_transaction, ref.expected.transaction_hash);
}
for (const v of AB.vectors) {
  assert.equal(v.transaction.sender, "<receipt.executor>");
  add("anchor-binding-v2 vectors", v.name, {
    tx_type: "AnchorReceipt",
    sender: "0x" + v.receipt.executor,
    receiver: "0x" + v.transaction.receiver,
    amount: big(v.transaction.amount),
    nonce: big(v.transaction.nonce),
    payload: { AnchorReceipt: wireReceipt(v.receipt, v.expected.executor_signature) },
    signature: "0x" + v.expected.transaction_signature,
  }, v.expected.full_transaction, v.expected.transaction_hash);
}
for (const c of RPC.transactions) {
  add("compute-task-rpc-v3 transactions", c.name, fromSerde(c.object), c.expected.full_transaction, c.expected.transaction_hash);
}
RPC.block.object.body.transactions.forEach((o, i) =>
  add("compute-task-rpc-v3 block", `${RPC.block.transactions[i]} (${o.tx_type})`, fromSerde(o), null, RPC.block.expected.transaction_hashes[i]));

// Hashed without an authoritative hash: a different signature on a vector
// whose hash is authoritative. Checked as deterministic and distinct.
const signatureVariants = [
  ...NB.invalid_signatures.map((c) => ({ label: `nonce-boundary-v2 invalid_signatures ${c.name}`, base: `nonce-boundary-v2 plain ${c.base_vector}`, signature: c.transaction_signature })),
  ...AR.invalid.map((c) => ({ label: `anchor-receipt-v2 invalid ${c.name}`, base: `anchor-receipt-v2 valid ${c.base_vector}`, signature: c.transaction_signature })),
];

// Expected to be refused, from the fixtures.
const refusals = [
  ...NB.sdk_input_domain.map((c) => ({ label: `nonce-boundary-v2 sdk_input_domain ${c.name}`, kind: "nonce", value: BigInt(c.nonce) })),
  ...RPC.unknown_variant.examples.map((e, i) => ({ label: `compute-task-rpc-v3 unknown_variant[${i}]`, kind: "payload", value: e.payload })),
  ...CT.rejected.map((c) => ({ label: `compute-task-v2 rejected ${c.name}`, kind: "task", value: c.task })),
];

// No transaction to hash: byte strings, state scenarios and bare tasks.
const notApplicable = [
  ...NB.malformed_encodings.map((c) => `nonce-boundary-v2 malformed_encodings ${c.name} (raw bytes; the input here is a decoded wire object)`),
  ...NB.state_transition.map((c) => `nonce-boundary-v2 state_transition ${c.name} (names plain vectors; no new transaction)`),
  ...CT.tasks.map((c) => `compute-task-v2 tasks ${c.name} (a task, not a transaction)`),
  ...CT.identity.variants.map((c) => `compute-task-v2 identity ${c.changed_field} (a task, not a transaction)`),
];
// A field-level reference only: the u128 amount bytes.
const fieldLevel = AR.encoding_only.map((c) => `anchor-receipt-v2 encoding_only ${c.name}`);

test("inventory: every section has its stated size, and every entry has exactly one category", () => {
  let total = 0;
  for (const [section, [entries, expected]] of Object.entries(SECTION_SIZES)) {
    assert.equal(entries.length, expected, `${section}: expected ${expected} entries`);
    total += expected;
  }
  assert.equal(total, TOTAL_ENTRIES);
  assert.equal(parity.length, 29, "hash-parity cases");
  assert.equal(parity.filter((c) => c.full !== null).length, 26, "full-byte parity cases");
  assert.equal(parity.filter((c) => c.full === null).length, 3, "hash-only cases (no reference bytes)");
  assert.equal(signatureVariants.length, 6, "signature variants without a reference hash");
  assert.equal(refusals.length, 6, "refusals from the fixtures");
  assert.equal(notApplicable.length, 22, "entries with no transaction to hash");
  assert.equal(fieldLevel.length, 1, "field-level references");
  // The two serialized_transaction objects are counted once each, as parity cases.
  assert.equal(parity.length + signatureVariants.length + refusals.length + notApplicable.length + fieldLevel.length, TOTAL_ENTRIES);
});

test("vector parity: full SCALE bytes equal the fixture's, 26 of 26", () => {
  let checked = 0;
  for (const c of parity.filter((c) => c.full !== null)) {
    assert.equal(hex(encodeTransaction(c.tx)), c.full, `${c.label}: full_transaction`);
    checked++;
  }
  assert.equal(checked, 26);
});

test("vector parity: transactionHash equals the fixture's, 29 of 29", () => {
  let checked = 0;
  for (const c of parity) {
    const h = transactionHash(c.tx);
    assert.ok(h instanceof Uint8Array && h.length === 32, `${c.label}: 32 bytes`);
    assert.equal(hex(h), c.hash, `${c.label}: transaction_hash`);
    checked++;
  }
  assert.equal(checked, 29);
});

test("vector parity covers all four transaction types and both integer bounds", () => {
  assert.deepEqual(
    [...new Set(parity.map((c) => c.tx.tx_type))].sort(),
    ["AnchorReceipt", "ComputeTask", "Stake", "Transfer"],
  );
  const amounts = parity.map((c) => c.tx.amount);
  const nonces = parity.map((c) => c.tx.nonce);
  assert.ok(amounts.includes(0n) && amounts.includes(U128_MAX), "amount 0 and u128::MAX");
  assert.ok(amounts.some((a) => a > U64_MAX), "an amount above u64::MAX");
  assert.ok(nonces.includes(0n) && nonces.includes(U64_MAX), "nonce 0 and u64::MAX");
  // Consensus-invalid transactions still have a hash: three anchor-binding
  // vectors fail a binding rule and are hashed exactly like the rest.
  assert.equal(AB.vectors.filter((v) => v.consensus.valid === false).length, 3);
});

test("a u128 amount is encoded in full, never truncated to u64", () => {
  const base = parity.find((c) => c.label === "anchor-receipt-v2 valid canonical-diagnostic-nonce");
  const baseBytes = encodeTransaction(base.tx);
  const c = AR.encoding_only[0];
  const bytes = encodeTransaction({ ...clone(base.tx), amount: BigInt(c.amount_decimal) });
  assert.equal(hex(bytes.slice(65, 81)), c.expected.amount_u128_le, "amount field bytes");
  assert.equal(hex(bytes.slice(0, 65)), hex(baseBytes.slice(0, 65)), "bytes before the amount unchanged");
  assert.equal(hex(bytes.slice(81)), hex(baseBytes.slice(81)), "bytes after the amount unchanged");

  const max = parity.find((c) => c.label === "nonce-boundary-v2 plain transfer-amount-u128-max");
  assert.equal(hex(encodeTransaction(max.tx).slice(65, 81)), "ff".repeat(16));
  const asU64 = transactionHash({ ...clone(max.tx), amount: U64_MAX });
  assert.notEqual(hex(asU64), max.hash, "u64::MAX is a different amount");
});

test("a signature is hashed, never verified: 6 fixture variants are deterministic and distinct", () => {
  const seen = new Set(parity.map((c) => c.hash));
  for (const v of signatureVariants) {
    const base = parity.find((c) => c.label === v.base);
    assert.ok(base, `${v.label}: base vector ${v.base}`);
    const tx = { ...clone(base.tx), signature: "0x" + v.signature };
    const h1 = hex(transactionHash(tx));
    assert.equal(hex(transactionHash(clone(tx))), h1, `${v.label}: deterministic`);
    assert.notEqual(h1, base.hash, `${v.label}: differs from the base`);
    assert.ok(!seen.has(h1), `${v.label}: distinct`);
    seen.add(h1);
  }
  // Structurally valid signatures that verify for nothing.
  const base = parity[0];
  for (const s of ["00".repeat(64), "ff".repeat(64)]) {
    const h = transactionHash({ ...clone(base.tx), signature: "0x" + s });
    assert.equal(h.length, 32);
  }
});

test("the existing typed hashes agree wherever the transaction fields are identical (19 cases)", () => {
  let compute = 0;
  let anchor = 0;
  for (const c of parity) {
    const tx = c.tx;
    const zero = tx.receiver === "0x" + ZERO && tx.amount === 0n;
    if (tx.tx_type === "ComputeTask") {
      const task = wireComputeTaskToComputeTask(tx.payload.ComputeTask);
      // The typed form pins sender = submitter, receiver = 0, amount = 0;
      // compare only when the wire transaction has exactly those fields.
      if (!zero || tx.sender !== "0x" + hex(task.submitter)) continue;
      const typed = computeTaskTransactionHash({
        txType: "ComputeTask", sender: task.submitter, receiver: new Uint8Array(32), amount: 0n,
        nonce: tx.nonce, task, signature: unhex(bare(tx.signature)),
      });
      assert.equal(hex(typed), hex(transactionHash(tx)), `${c.label}: typed ComputeTask hash`);
      compute++;
    } else if (tx.tx_type === "AnchorReceipt") {
      const receipt = wireReceiptToReceipt(tx.payload.AnchorReceipt);
      if (!zero || tx.sender !== "0x" + hex(receipt.executor)) continue;
      const typed = anchorReceiptTransactionHash({
        txType: "AnchorReceipt", sender: receipt.executor, receiver: new Uint8Array(32), amount: 0n,
        nonce: tx.nonce, receipt, signature: unhex(bare(tx.signature)),
      });
      assert.equal(hex(typed), hex(transactionHash(tx)), `${c.label}: typed AnchorReceipt hash`);
      anchor++;
    }
  }
  assert.equal(compute, 8, "ComputeTask comparisons");
  assert.equal(anchor, 11, "AnchorReceipt comparisons");
});

// ── Mutations: every field is in the hash ────────────────────────────────

const flip = (s, at) => {
  const b = unhex(bare(s));
  b[at] ^= 0x01;
  return "0x" + hex(b);
};
const MUTATION_BASES = [
  "nonce-boundary-v2 plain transfer-nonce-zero",
  "nonce-boundary-v2 plain stake-nonce-seven",
  "compute-task-v2 valid canonical",
  "anchor-receipt-v2 valid canonical-diagnostic-nonce",
];
const payloadMutation = (tx) => {
  if (tx.payload === "None") {
    // The only None-payload change is to another variant.
    const r = receiptVector("empty-metadata");
    return { AnchorReceipt: wireReceipt(r.receipt, r.expected.executor_signature) };
  }
  const p = clone(tx.payload);
  if (p.ComputeTask) p.ComputeTask.execution_spec[0] ^= 0x01;
  else p.AnchorReceipt.output_commitment[31] ^= 0x01;
  return p;
};

test("changing any field changes the hash: 4 types × 9 mutations, all distinct", () => {
  let mutations = 0;
  for (const label of MUTATION_BASES) {
    const base = parity.find((c) => c.label === label);
    assert.ok(base, label);
    const variants = {
      "signature, last bit": { signature: flip(base.tx.signature, 63) },
      "signature, first bit": { signature: flip(base.tx.signature, 0) },
      sender: { sender: flip(base.tx.sender, 0) },
      receiver: { receiver: flip(base.tx.receiver, 31) },
      "amount + 1": { amount: base.tx.amount + 1n },
      "nonce + 1": { nonce: base.tx.nonce === U64_MAX ? 0n : base.tx.nonce + 1n },
      payload: { payload: payloadMutation(base.tx) },
      "tx_type": { tx_type: base.tx.tx_type === "Transfer" ? "Stake" : "Transfer" },
      "nonce, high byte": { nonce: base.tx.nonce ^ (1n << 63n) },
    };
    const hashes = new Set([base.hash]);
    for (const [name, change] of Object.entries(variants)) {
      const tx = { ...clone(base.tx), ...change };
      const h = hex(transactionHash(tx));
      assert.equal(hex(transactionHash(clone(tx))), h, `${label} / ${name}: deterministic`);
      assert.ok(!hashes.has(h), `${label} / ${name}: changes the hash`);
      hashes.add(h);
      mutations++;
    }
  }
  assert.equal(mutations, 36);
});

test("never mutates its input, and returns a fresh array", () => {
  for (const c of parity) {
    const before = clone(c.tx);
    const h = transactionHash(c.tx);
    assert.deepEqual(c.tx, before, `${c.label}: input unchanged`);
    h.fill(0);
    assert.equal(hex(transactionHash(c.tx)), c.hash, `${c.label}: result not shared`);
  }
});

// ── Refusals: explicit errors, never a hash ──────────────────────────────

const BASE = () => clone(parity.find((c) => c.label === "nonce-boundary-v2 plain transfer-nonce-zero").tx);
const TASK = () => clone(parity.find((c) => c.label === "compute-task-v2 valid canonical").tx);
const ANCHOR = () => clone(parity.find((c) => c.label === "anchor-receipt-v2 valid canonical-diagnostic-nonce").tx);

/** Asserts a refusal of the given class, naming the given field. */
function refuses(tx, Class, field, label) {
  const snapshot = clone(tx);
  assert.throws(() => transactionHash(tx), (err) => {
    assert.ok(err instanceof Class, `${label}: expected ${Class.name}, got ${err?.constructor?.name}: ${err?.message}`);
    assert.ok(String(err.message).startsWith(field), `${label}: names ${field}, got "${err.message}"`);
    return true;
  }, label);
  assert.deepEqual(tx, snapshot, `${label}: input unchanged`);
}

test("fixture refusals: 6 of 6", () => {
  let refused = 0;
  for (const r of refusals) {
    if (r.kind === "nonce") {
      refuses({ ...BASE(), nonce: r.value }, MbongoNumericRangeError, "transaction.nonce", r.label);
    } else if (r.kind === "payload") {
      assert.throws(() => transactionHash({ ...TASK(), payload: r.value }), (err) =>
        err instanceof TypeError || err instanceof MbongoComputeTaskError, r.label);
    } else {
      refuses({ ...TASK(), payload: { ComputeTask: wireTask(r.value) } }, MbongoComputeTaskError,
        "transaction.payload.ComputeTask.executionSpec", r.label);
    }
    refused++;
  }
  assert.equal(refused, 6);
});

test("malformed transactions are refused with a TypeError naming the field", () => {
  const cases = [
    ["null", null, "transaction"],
    ["a string", "0x00", "transaction"],
    ["an array", [], "transaction"],
    ["unknown type", { ...BASE(), tx_type: "Mint" }, "transaction.tx_type"],
    ["lowercase type", { ...BASE(), tx_type: "transfer" }, "transaction.tx_type"],
    ["numeric type", { ...BASE(), tx_type: 0 }, "transaction.tx_type"],
    ["prototype key as type", { ...BASE(), tx_type: "toString" }, "transaction.tx_type"],
    ["sender without 0x", { ...BASE(), sender: bare(BASE().sender) }, "transaction.sender"],
    ["sender uppercase", { ...BASE(), sender: BASE().sender.toUpperCase().replace("0X", "0x") }, "transaction.sender"],
    ["sender non-hex", { ...BASE(), sender: "0x" + "zz".repeat(32) }, "transaction.sender"],
    ["sender 31 bytes", { ...BASE(), sender: "0x" + "11".repeat(31) }, "transaction.sender"],
    ["sender 33 bytes", { ...BASE(), sender: "0x" + "11".repeat(33) }, "transaction.sender"],
    ["sender odd length", { ...BASE(), sender: "0x" + "1".repeat(63) }, "transaction.sender"],
    ["sender as bytes", { ...BASE(), sender: new Uint8Array(32) }, "transaction.sender"],
    ["receiver 31 bytes", { ...BASE(), receiver: "0x" + "22".repeat(31) }, "transaction.receiver"],
    ["receiver missing", { ...BASE(), receiver: undefined }, "transaction.receiver"],
    ["signature 63 bytes", { ...BASE(), signature: "0x" + "33".repeat(63) }, "transaction.signature"],
    ["signature 65 bytes", { ...BASE(), signature: "0x" + "33".repeat(65) }, "transaction.signature"],
    ["signature empty", { ...BASE(), signature: "0x" }, "transaction.signature"],
    ["signature non-hex", { ...BASE(), signature: "0x" + "g".repeat(128) }, "transaction.signature"],
    ["amount as number", { ...BASE(), amount: 5 }, "transaction.amount"],
    ["amount as string", { ...BASE(), amount: "5" }, "transaction.amount"],
    ["nonce as number", { ...BASE(), nonce: 0 }, "transaction.nonce"],
    ["nonce missing", { ...BASE(), nonce: undefined }, "transaction.nonce"],
    ["payload null", { ...BASE(), payload: null }, "transaction.payload"],
    ["payload lowercase none", { ...BASE(), payload: "none" }, "transaction.payload"],
    ["payload array", { ...BASE(), payload: [] }, "transaction.payload"],
    ["payload no variant", { ...BASE(), payload: {} }, "transaction.payload"],
    ["payload two variants", { ...BASE(), payload: { ComputeTask: TASK().payload.ComputeTask, AnchorReceipt: ANCHOR().payload.AnchorReceipt } }, "transaction.payload"],
    ["payload unknown variant", { ...BASE(), payload: { Stake: {} } }, "transaction.payload"],
  ];
  for (const [label, tx, field] of cases) refuses(tx, TypeError, field, label);
  assert.equal(cases.length, 30);
});

test("out-of-range integers are refused, never truncated", () => {
  const cases = [
    ["amount -1", { ...BASE(), amount: -1n }, "transaction.amount"],
    ["amount u128::MAX + 1", { ...BASE(), amount: U128_MAX + 1n }, "transaction.amount"],
    ["amount 2^256", { ...BASE(), amount: 1n << 256n }, "transaction.amount"],
    ["nonce -1", { ...BASE(), nonce: -1n }, "transaction.nonce"],
    ["nonce u64::MAX + 1", { ...BASE(), nonce: U64_MAX + 1n }, "transaction.nonce"],
  ];
  for (const [label, tx, field] of cases) refuses(tx, MbongoNumericRangeError, field, label);
  // Both bounds themselves are accepted.
  assert.equal(transactionHash({ ...BASE(), amount: U128_MAX, nonce: U64_MAX }).length, 32);
});

test("unsupported payload versions and over-bound payloads are refused", () => {
  const task = (change) => ({ ...TASK(), payload: { ComputeTask: { ...TASK().payload.ComputeTask, ...change } } });
  const receipt = (change) => ({ ...ANCHOR(), payload: { AnchorReceipt: { ...ANCHOR().payload.AnchorReceipt, ...change } } });
  const T = "transaction.payload.ComputeTask";
  const R = "transaction.payload.AnchorReceipt";
  const cases = [
    ["task version 0", task({ version: 0 }), MbongoComputeTaskError, `${T}.version`],
    ["task version 2", task({ version: 2 }), MbongoComputeTaskError, `${T}.version`],
    ["task version 255", task({ version: 255 }), MbongoComputeTaskError, `${T}.version`],
    ["task version 1.5", task({ version: 1.5 }), MbongoComputeTaskError, `${T}.version`],
    ["task spec 1025 bytes", task({ execution_spec: new Array(1025).fill(0) }), MbongoComputeTaskError, `${T}.executionSpec`],
    ["task salt 31 bytes", task({ salt: new Array(31).fill(0) }), MbongoComputeTaskError, `${T}.salt`],
    ["task salt byte 256", task({ salt: [256, ...new Array(31).fill(0)] }), MbongoComputeTaskError, `${T}.salt[0]`],
    ["task executor uppercase", task({ executor: "0x" + "AB".repeat(32) }), MbongoComputeTaskError, `${T}.executor`],
    ["task null", { ...TASK(), payload: { ComputeTask: null } }, MbongoComputeTaskError, `${T}.task`],
    ["receipt version 0", receipt({ version: 0 }), MbongoReceiptError, `${R}.version`],
    ["receipt version 2", receipt({ version: 2 }), MbongoReceiptError, `${R}.version`],
    ["receipt metadata 4097 bytes", receipt({ metadata: new Array(4097).fill(0) }), MbongoReceiptError, `${R}.metadata`],
    ["receipt task_id 33 bytes", receipt({ task_id: new Array(33).fill(0) }), MbongoReceiptError, `${R}.taskId`],
    ["receipt signature 63 bytes", receipt({ signature: "0x" + "44".repeat(63) }), MbongoReceiptError, `${R}.signature`],
    ["receipt null", { ...ANCHOR(), payload: { AnchorReceipt: null } }, MbongoReceiptError, `${R}.receipt`],
  ];
  for (const [label, tx, Class, field] of cases) refuses(tx, Class, field, label);
  assert.equal(cases.length, 15);
});

// ── Public surface ───────────────────────────────────────────────────────

test("only transactionHash is added to the public surface", () => {
  assert.equal(typeof sdk.transactionHash, "function");
  assert.equal("encodeTransaction" in sdk, false, "the encoder stays internal");
});

test("the hash does not apply consensus rules: a type and payload that do not match still hash", () => {
  // Rust's encode is structural; which payload a type requires is a
  // consensus rule the node applies, not part of the hash.
  const tx = { ...BASE(), payload: ANCHOR().payload };
  const bytes = encodeTransaction(tx);
  assert.equal(bytes[0], 0x00, "Transfer");
  assert.equal(bytes[89], 0x01, "AnchorReceipt payload index");
  assert.equal(transactionHash(tx).length, 32);
});
