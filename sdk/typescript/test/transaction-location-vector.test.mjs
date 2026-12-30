// The TypeScript side of the shared `get_transaction_location` vector
// (test-vectors/rpc/transaction-location-v1.json, RFC 0007 section 5, T-R9).
//
// transaction-location.test.mjs holds the client to this vector. This file
// checks the vector itself: every hash, height and position in it is derived again here, from the block of
// compute-task-rpc-v3.json, without the node. The block is encoded by hand
// around the SDK's transaction encoding, and hashed with @noble/hashes. The
// Rust tests read the same file, so the two implementations must agree.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { blake3 } from "@noble/hashes/blake3.js";

// Internal: the package exports only the hash.
import { encodeTransaction } from "../dist/transaction.js";

const load = (rel) => JSON.parse(readFileSync(new URL(rel, import.meta.url), "utf8"));
const LOC = load("../../../test-vectors/rpc/transaction-location-v1.json");
const RPC = load("../../../test-vectors/rpc/compute-task-rpc-v3.json");
assert.equal(LOC.fixture_version, 1, "transaction-location fixture: unsupported schema version");
assert.equal(RPC.fixture_version, 3, "rpc fixture: unsupported schema version");

const HASH = /^0x[0-9a-f]{64}$/;
const unhex = (s) => {
  assert.ok(/^0x([0-9a-f]{2})*$/.test(s), `0x and lowercase hex: ${s}`);
  return Uint8Array.from(s.slice(2).match(/../g) ?? [], (b) => parseInt(b, 16));
};
const hex = (u8) => "0x" + Array.from(u8, (b) => b.toString(16).padStart(2, "0")).join("");
const u64le = (n) => {
  assert.ok(Number.isSafeInteger(n) && n >= 0);
  const out = new Uint8Array(8);
  new DataView(out.buffer).setBigUint64(0, BigInt(n), true);
  return out;
};
const cat = (...parts) => Uint8Array.from(parts.flatMap((p) => [...p]));

const block = RPC.block.object;
const transactions = block.body.transactions.map((t) =>
  encodeTransaction({ ...t, amount: BigInt(t.amount), nonce: BigInt(t.nonce) }),
);

test("the block hash is BLAKE3 of the whole block encoding, derived here", () => {
  const h = block.header;
  const header = cat(
    unhex(h.parent_hash),
    unhex(h.state_root),
    unhex(h.transactions_root),
    u64le(h.timestamp),
    u64le(h.height),
    unhex(h.producer),
  );
  assert.equal(header.length, 144);
  assert.ok(transactions.length < 64, "one compact byte");
  const encoded = cat(
    header,
    [transactions.length << 2],
    ...transactions,
    unhex(block.producer_signature),
  );
  assert.equal(encoded.length, LOC.block.encoded_length);
  assert.equal(hex(blake3(encoded)), LOC.block.block_hash);
  assert.equal(LOC.block.height, h.height);
});

test("each included answer is the place of its transaction in that block", () => {
  assert.equal(transactions.length, 3);
  assert.equal(LOC.included.length, 3);
  LOC.included.forEach((c, i) => {
    const hash = hex(blake3(transactions[i]));
    assert.equal(hash, "0x" + RPC.block.expected.transaction_hashes[i], c.name);
    assert.deepEqual(
      c.request,
      { jsonrpc: "2.0", id: c.request.id, method: "get_transaction_location", params: { hash } },
      c.name,
    );
    assert.deepEqual(
      c.response,
      {
        jsonrpc: "2.0",
        id: c.request.id,
        result: {
          status: "INCLUDED",
          transaction_hash: hash,
          chain_id: "0x" + RPC.chain.chain_id,
          block_height: block.header.height,
          block_hash: LOC.block.block_hash,
          position: i,
        },
      },
      c.name,
    );
  });
});

test("the unknown hash is well formed and names no transaction of the block", () => {
  const { request, response } = LOC.unknown;
  assert.match(request.params.hash, HASH);
  assert.ok(!transactions.some((t) => hex(blake3(t)) === request.params.hash));
  assert.deepEqual(response, {
    jsonrpc: "2.0",
    id: request.id,
    result: {
      status: "UNKNOWN",
      transaction_hash: request.params.hash,
      chain_id: "0x" + RPC.chain.chain_id,
    },
  });
});

test("every malformed request breaks the request rule", () => {
  assert.equal(LOC.malformed_params.length, 22);
  const valid = (p) =>
    p !== null &&
    typeof p === "object" &&
    !Array.isArray(p) &&
    Object.keys(p).length === 1 &&
    typeof p.hash === "string" &&
    HASH.test(p.hash);
  assert.ok(valid(LOC.included[0].request.params), "the rule accepts a valid request");
  for (const c of LOC.malformed_params) {
    assert.ok(!valid(c.params ?? null), c.name);
  }
  assert.equal(new Set(LOC.malformed_params.map((c) => c.name)).size, 22);
});

test("the error reasons are the closed set of RFC 0007 section 5.4", () => {
  assert.deepEqual(
    LOC.errors.map((e) => [e.code, e.reason]),
    [
      [-32603, "NOT_READY"],
      [-32603, "STORAGE_UNAVAILABLE"],
      [-32603, "INDEX_CORRUPT"],
      [-32603, "INDEX_INCONSISTENT"],
    ],
  );
});
