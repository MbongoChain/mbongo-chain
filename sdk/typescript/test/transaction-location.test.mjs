// getTransactionLocation (RFC 0007 section 5, EXP-4B3).
//
// The shared vector test-vectors/rpc/transaction-location-v1.json pins the
// exact requests and answers; the node's tests read the same file. What these
// tests hold the client to:
// - it sends exactly the vector's request, and decodes exactly its answer;
// - a malformed hash is refused before any request;
// - an answer about another hash, or of another shape, is never a location;
// - a failure keeps its reason, and never becomes UNKNOWN.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

import {
  MbongoClient,
  MbongoRpcError,
  MbongoTransportError,
  RPC_METHODS,
  transactionLocationFailure,
} from "../dist/index.js";

const V = JSON.parse(
  readFileSync(
    new URL("../../../test-vectors/rpc/transaction-location-v1.json", import.meta.url),
    "utf8",
  ),
);
assert.equal(V.fixture_version, 1, "unsupported fixture version");
assert.equal(V.included.length, 3);

const INCLUDED = V.included[2].response.result;
const HASH = INCLUDED.transaction_hash;

/** A client whose node answers every request with this body text; records requests. */
function nodeAnswering(text, status = 200) {
  const sent = [];
  const fetchImpl = async (_url, init) => {
    sent.push(JSON.parse(init.body));
    return { status, text: async () => text };
  };
  return { client: new MbongoClient("http://localhost:8545/rpc", { fetch: fetchImpl }), sent };
}
const serving = (result) => nodeAnswering(JSON.stringify({ jsonrpc: "2.0", id: 1, result }));
const failing = (error) => nodeAnswering(JSON.stringify({ jsonrpc: "2.0", id: 1, error }), 500);

test("each vector answer is decoded exactly, from exactly the vector's request", async () => {
  assert.equal(RPC_METHODS.getTransactionLocation, "get_transaction_location");
  for (const [i, c] of V.included.entries()) {
    const { client, sent } = serving(c.response.result);
    const got = await client.getTransactionLocation(c.request.params.hash);
    assert.deepEqual(
      got,
      { ...c.response.result, block_height: BigInt(c.response.result.block_height) },
      c.name,
    );
    assert.equal(got.position, i, c.name);
    assert.deepEqual(sent, [{ ...c.request, id: 1 }], c.name);
  }
  const { request, response } = V.unknown;
  const { client, sent } = serving(response.result);
  assert.deepEqual(await client.getTransactionLocation(request.params.hash), response.result);
  assert.deepEqual(sent, [{ ...request, id: 1 }]);
});

test("the hash may be the 32 bytes transactionHash returns", async () => {
  const { client, sent } = serving(INCLUDED);
  const bytes = Uint8Array.from(HASH.slice(2).match(/../g), (b) => parseInt(b, 16));
  assert.equal((await client.getTransactionLocation(bytes)).status, "INCLUDED");
  assert.deepEqual(sent[0].params, { hash: HASH });
});

test("the largest height and position are exact", async () => {
  const text = JSON.stringify({ jsonrpc: "2.0", id: 1, result: INCLUDED })
    .replace('"block_height":1', '"block_height":18446744073709551615')
    .replace('"position":2', '"position":4294967295');
  const got = await nodeAnswering(text).client.getTransactionLocation(HASH);
  assert.equal(got.block_height, 18446744073709551615n);
  assert.equal(got.position, 4294967295);
});

test("a malformed hash is refused before any request", async () => {
  const { client, sent } = serving(INCLUDED);
  const bad = [
    undefined,
    null,
    7,
    "",
    HASH.slice(2),
    HASH.slice(0, -1),
    HASH + "0",
    HASH.toUpperCase().replace("0X", "0x"),
    ` ${HASH}`,
    `${HASH}\n`,
    "0x" + "zz".repeat(32),
    { hash: HASH },
    new Uint8Array(31),
    new Uint8Array(33),
    Array.from({ length: 32 }, () => 0),
  ];
  assert.equal(bad.length, 15);
  for (const h of bad) await assert.rejects(client.getTransactionLocation(h), RangeError, String(h));
  assert.equal(sent.length, 0, "nothing was sent");
});

test("an answer that is not exactly a location for the hash asked is refused", async () => {
  const without = (o, k) => Object.fromEntries(Object.entries(o).filter(([n]) => n !== k));
  const unknown = { status: "UNKNOWN", transaction_hash: HASH, chain_id: INCLUDED.chain_id };
  const bad = [
    ["null", null],
    ["a string", "UNKNOWN"],
    ["an array", [INCLUDED]],
    ["no status", without(INCLUDED, "status")],
    ["another status", { ...INCLUDED, status: "PENDING" }],
    ["status in another case", { ...INCLUDED, status: "included" }],
    ["INCLUDED without a position", without(INCLUDED, "position")],
    ["INCLUDED without a block hash", without(INCLUDED, "block_hash")],
    ["INCLUDED with an extra key", { ...INCLUDED, finalized: true }],
    ["UNKNOWN with a height", { ...unknown, block_height: 1 }],
    ["UNKNOWN without a chain id", without(unknown, "chain_id")],
    ["another transaction", { ...INCLUDED, transaction_hash: V.included[0].request.params.hash }],
    ["UNKNOWN for another transaction", { ...unknown, transaction_hash: V.unknown.request.params.hash }],
    ["a truncated chain id", { ...INCLUDED, chain_id: INCLUDED.chain_id.slice(0, 18) }],
    ["an uppercase block hash", { ...INCLUDED, block_hash: "0x" + INCLUDED.block_hash.slice(2).toUpperCase() }],
    ["a height as a string", { ...INCLUDED, block_height: "1" }],
    ["a negative height", { ...INCLUDED, block_height: -1 }],
    ["a fractional height", { ...INCLUDED, block_height: 1.5 }],
    ["a negative position", { ...INCLUDED, position: -1 }],
    ["a position above u32", { ...INCLUDED, position: 4294967296 }],
  ];
  assert.equal(bad.length, 20);
  for (const [name, result] of bad) {
    const { client, sent } = serving(result);
    await assert.rejects(client.getTransactionLocation(HASH), MbongoTransportError, name);
    assert.equal(sent.length, 1, name);
  }
  const over = JSON.stringify({ jsonrpc: "2.0", id: 1, result: INCLUDED }).replace(
    '"block_height":1',
    '"block_height":18446744073709551616',
  );
  await assert.rejects(
    nodeAnswering(over).client.getTransactionLocation(HASH),
    (e) => e instanceof MbongoTransportError && /block_height is outside/.test(e.message),
  );
});

test("each reason of the closed set is kept, and never becomes UNKNOWN", async () => {
  assert.equal(V.errors.length, 4);
  for (const { code, reason } of V.errors) {
    const { client } = failing({ code, message: "x", data: { reason } });
    await assert.rejects(client.getTransactionLocation(HASH), (e) => {
      assert.ok(e instanceof MbongoRpcError);
      assert.equal(e.code, -32603);
      assert.equal(transactionLocationFailure(e), reason);
      return true;
    });
  }
});

test("a node without the method, and any other error, have no reason", async () => {
  const cases = [
    { code: -32601, message: "Method not found" },
    { code: -32602, message: "x" },
    { code: -32603, message: "INDEX_INCONSISTENT" },
    { code: -32603, message: "x", data: null },
    { code: -32603, message: "x", data: "INDEX_CORRUPT" },
    { code: -32603, message: "x", data: { reason: "SOMETHING_NEW" } },
    { code: -32000, message: "x", data: { reason: "INDEX_CORRUPT" } },
  ];
  assert.equal(cases.length, 7);
  for (const error of cases) {
    const { client, sent } = failing(error);
    await assert.rejects(client.getTransactionLocation(HASH), (e) => {
      assert.ok(e instanceof MbongoRpcError);
      assert.equal(e.isMethodUnavailable, error.code === -32601);
      assert.equal(transactionLocationFailure(e), undefined);
      return true;
    });
    assert.equal(sent.length, 1, "no fallback");
  }
  assert.equal(transactionLocationFailure(new Error("x")), undefined);
  assert.equal(transactionLocationFailure({ code: -32603, data: { reason: "NOT_READY" } }), undefined);
});
