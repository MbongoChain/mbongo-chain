// get_chain_info and verifyChain (RFC 0006 section 7, plan S1-11).
//
// The shared vector test-vectors/rpc/chain-info-rpc-v1.json pins the exact
// result a node serves; Rust reads the same file. What these tests hold the
// client to:
// - it decodes exactly that result, and refuses anything else;
// - verifyChain compares all 32 bytes of the caller's own chain_id, and the
//   genesis hash when the caller gives one, and throws on a mismatch;
// - the caller's expected values are checked before any request;
// - a node that does not serve the method is an error, never a fallback;
// - nothing it reads becomes the chain_id a transaction is signed for.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { blake3 } from "@noble/hashes/blake3.js";

import {
  MbongoChainMismatchError,
  MbongoClient,
  MbongoRpcError,
  MbongoTransportError,
  RPC_METHODS,
  transactionSigningPayload,
} from "../dist/index.js";

const read = (path) => JSON.parse(readFileSync(new URL(path, import.meta.url), "utf8"));
const V = read("../../../test-vectors/rpc/chain-info-rpc-v1.json");
const BLOCKS = read("../../../test-vectors/block/block-signature-v1.json");
assert.equal(V.fixture_version, 1, "unsupported fixture version");

const unhex = (s) =>
  Uint8Array.from((s.startsWith("0x") ? s.slice(2) : s).match(/../g) ?? [], (b) => parseInt(b, 16));

const DEV = V.chains.dev.result;
const OTHER = V.chains.other.result;
const DEV_ID = unhex(DEV.chain_id);
const OTHER_ID = unhex(OTHER.chain_id);

/** A client whose node answers every request with `body`; records requests. */
function nodeAnswering(body) {
  const sent = [];
  const fetchImpl = async (_url, init) => {
    sent.push(JSON.parse(init.body));
    return { status: 200, text: async () => JSON.stringify(body) };
  };
  return { client: new MbongoClient("http://localhost:8545/rpc", { fetch: fetchImpl }), sent };
}

const serving = (result) => nodeAnswering({ jsonrpc: "2.0", id: 1, result });

test("the client decodes the result of each genesis exactly, from a request with no params", async () => {
  const names = Object.keys(V.chains);
  assert.deepEqual(names, ["dev", "other"], "expected the dev and other chains");
  for (const name of names) {
    const { client, sent } = serving(V.chains[name].result);
    const info = await client.getChainInfo();
    assert.deepEqual(info, V.chains[name].result, name);
    assert.equal(sent.length, 1);
    assert.deepEqual(sent[0], { jsonrpc: "2.0", id: 1, method: "get_chain_info" }, name);
    assert.equal(RPC_METHODS.getChainInfo, "get_chain_info");
  }
});

test("verifyChain accepts the network the caller configured, with or without its genesis hash", async () => {
  for (const result of [DEV, OTHER]) {
    const chainId = unhex(result.chain_id);
    const { client } = serving(result);
    assert.deepEqual(await client.verifyChain(chainId), result);
    assert.deepEqual(
      await client.verifyChain(chainId, { genesisHash: unhex(result.genesis_hash) }),
      result,
    );
  }
});

test("verifyChain refuses a node that runs another network", async () => {
  const { client } = serving(DEV);
  await assert.rejects(client.verifyChain(OTHER_ID), (e) => {
    assert.ok(e instanceof MbongoChainMismatchError);
    assert.equal(e.field, "chain_id");
    assert.equal(e.expected, OTHER.chain_id);
    assert.equal(e.reported, DEV.chain_id);
    return true;
  });
});

test("verifyChain compares all 32 bytes, not the 8-byte P2P prefix", async () => {
  const twin = unhex(V.prefix_twin.chain_id);
  assert.equal(V.prefix_twin.of, "dev");
  assert.deepEqual(twin.slice(0, 8), DEV_ID.slice(0, 8), "the twin shares the prefix");
  assert.notDeepEqual(twin, DEV_ID);
  const lastByte = DEV_ID.slice();
  lastByte[31] ^= 1;
  const firstByte = DEV_ID.slice();
  firstByte[0] ^= 0x80;
  const cases = [twin, lastByte, firstByte];
  assert.equal(cases.length, 3);
  for (const expected of cases) {
    // The caller expects the twin and the node serves dev, and the other way
    // round: both are refused.
    await assert.rejects(serving(DEV).client.verifyChain(expected), MbongoChainMismatchError);
  }
  const twinResult = { ...DEV, chain_id: V.prefix_twin.chain_id };
  await assert.rejects(serving(twinResult).client.verifyChain(DEV_ID), MbongoChainMismatchError);
});

test("every malformed result is refused, by getChainInfo and by verifyChain", async () => {
  assert.equal(V.invalid_results.length, 23, "expected 23 invalid results");
  const names = V.invalid_results.map((c) => c.name);
  for (const needed of [
    "chain_id missing",
    "genesis_hash missing",
    "authorities missing",
    "an extra key",
    "chain_id uppercase hex",
    "chain_id without 0x",
    "chain_id the P2P prefix only",
    "chain_id a byte array",
    "authorities empty",
    "authorities of two",
    "authorities a string",
    "authority not a string",
  ]) {
    assert.ok(names.includes(needed), needed);
  }
  for (const { name, result } of V.invalid_results) {
    await assert.rejects(serving(result).client.getChainInfo(), MbongoTransportError, name);
    await assert.rejects(serving(result).client.verifyChain(DEV_ID), MbongoTransportError, name);
  }
});

test("a node that does not serve get_chain_info is an error, with no fallback", async () => {
  assert.equal(V.unsupported.response.error.code, -32601);
  const { client, sent } = nodeAnswering(V.unsupported.response);
  await assert.rejects(client.getChainInfo(), (e) => {
    assert.ok(e instanceof MbongoRpcError);
    assert.equal(e.code, -32601);
    assert.ok(e.isMethodUnavailable);
    return true;
  });
  await assert.rejects(client.verifyChain(DEV_ID), MbongoRpcError);
  // One request each: nothing else was asked, and no other method stood in.
  assert.equal(sent.length, 2);
  assert.ok(sent.every((r) => r.method === "get_chain_info"));
});

test("verifyChain refuses a missing or malformed expected value before any request", async () => {
  const badValues = [
    undefined,
    null,
    DEV.chain_id,
    DEV.chain_id.slice(2),
    Array.from(DEV_ID),
    DEV_ID.slice(0, 8),
    DEV_ID.slice(0, 31),
    new Uint8Array(33),
    new Uint8Array(0),
    DEV_ID.buffer,
  ];
  assert.equal(badValues.length, 10);
  for (const bad of badValues) {
    const { client, sent } = serving(DEV);
    await assert.rejects(client.verifyChain(bad), RangeError, String(bad));
    await assert.rejects(client.verifyChain(DEV_ID, { genesisHash: bad ?? 0 }), RangeError);
    assert.equal(sent.length, 0, "nothing is sent for a bad expectation");
  }
  const { client, sent } = serving(DEV);
  await assert.rejects(client.verifyChain(), RangeError);
  assert.equal(sent.length, 0);
});

test("the genesis hash is checked when the caller gives one", async () => {
  // The right chain_id with another genesis hash: refused only when the
  // caller asked for the hash to be checked.
  const mixed = { ...DEV, genesis_hash: OTHER.genesis_hash };
  assert.deepEqual(await serving(mixed).client.verifyChain(DEV_ID), mixed);
  await assert.rejects(
    serving(mixed).client.verifyChain(DEV_ID, { genesisHash: unhex(DEV.genesis_hash) }),
    (e) => {
      assert.ok(e instanceof MbongoChainMismatchError);
      assert.equal(e.field, "genesis_hash");
      assert.equal(e.expected, DEV.genesis_hash);
      assert.equal(e.reported, OTHER.genesis_hash);
      return true;
    },
  );
  const oneBit = unhex(DEV.genesis_hash);
  oneBit[31] ^= 1;
  await assert.rejects(
    serving(DEV).client.verifyChain(DEV_ID, { genesisHash: oneBit }),
    MbongoChainMismatchError,
  );
});

test("signing uses the caller's chain_id, never the one a node reports", async () => {
  // A node on dev, a caller that verified against it, then signs for the
  // network it configured: the signed bytes carry the caller's chain_id.
  const { client } = serving(DEV);
  const info = await client.verifyChain(DEV_ID);
  const fields = new Uint8Array([1, 2, 3]);
  for (const configured of [DEV_ID, OTHER_ID]) {
    const payload = transactionSigningPayload(fields, configured);
    assert.deepEqual(payload.slice(12, 44), configured);
  }
  // What the node reported cannot be passed where a chain_id is signed for:
  // it is a string, and signing takes the caller's 32 bytes.
  assert.throws(() => transactionSigningPayload(fields, info.chain_id), RangeError);
  // Each verification asks the node again; nothing is kept from an answer.
  const counted = serving(DEV);
  await counted.client.verifyChain(DEV_ID);
  await counted.client.verifyChain(DEV_ID);
  assert.equal(counted.sent.length, 2);
});

test("the vector agrees with the block vector and with the dev genesis file", () => {
  const domain = new TextEncoder().encode("mbongo:chain-id:v1");
  for (const name of ["dev", "other"]) {
    const chain = V.chains[name];
    const source = BLOCKS.chains[name];
    assert.equal(chain.genesis_file, source.genesis_file, name);
    assert.equal(chain.result.chain_id, `0x${source.chain_id}`, name);
    assert.equal(chain.result.genesis_hash, `0x${source.genesis_block_hash}`, name);
    assert.deepEqual(chain.result.authorities, [`0x${source.authority}`], name);
    // The chain_id of the exact file bytes, derived here.
    const file = new TextEncoder().encode(chain.genesis_file);
    assert.deepEqual(blake3(new Uint8Array([...domain, ...file])), unhex(chain.result.chain_id), name);
  }
  const committed = readFileSync(
    new URL("../../../crates/mbongo-core/genesis/dev.json", import.meta.url),
    "utf8",
  );
  assert.equal(committed, V.chains.dev.genesis_file);
});
