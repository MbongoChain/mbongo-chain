// EXP-0 security boundary: the read-only RPC allow-list, timeouts, safe
// errors, exact integers and strict height input.
//
// Runs against lib/ compiled to .test-build/ (`npm test` compiles first), with
// a stub fetch or a local HTTP server. No real node is contacted.

import { test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const rpc = require("../.test-build/lib/rpc.js");
const { parseHeight, U64_MAX } = require("../.test-build/lib/height.js");
const { parseExact, stringifyExact } = require("../.test-build/lib/exact-json.js");
const { formatTimestamp } = require("../.test-build/lib/format.js");

const URL = "http://127.0.0.1:1"; // never reached: every network test injects fetch or a local server
const H = (b) => "0x" + b.repeat(32);

const block = (height, timestamp = 1_700_000_000n) =>
  `{"header":{"parent_hash":"${H("00")}","state_root":"${H("11")}","transactions_root":"${H("22")}","timestamp":${timestamp},"height":${height},"producer":"${H("33")}"},"body":{"transactions":[]},"producer_signature":"0x${"44".repeat(64)}"}`;

/** A fetch that answers `result` (raw JSON text) for each call, echoing the id, and records the requests. */
function stubFetch(results) {
  const calls = [];
  const fetch = async (url, init) => {
    calls.push({ url, init, body: init.body });
    const sent = parseExact(init.body);
    const result = typeof results === "function" ? results(sent) : results[sent.method];
    if (result === undefined) throw new Error(`stub has no answer for ${sent.method}`);
    return { status: 200, text: async () => `{"jsonrpc":"2.0","id":${sent.id},${result}}` };
  };
  return { fetch, calls };
}

test("the allow-list is exactly the five read methods", () => {
  assert.deepEqual([...rpc.READ_METHODS], [
    "ping",
    "get_block_height",
    "get_latest_block_hash",
    "get_block_by_height",
    "get_chain_info",
  ]);
  assert.ok(Object.isFrozen(rpc.READ_METHODS));
});

test("every allowed method succeeds through its wrapper", async () => {
  const { fetch, calls } = stubFetch({
    ping: `"result":"pong"`,
    get_block_height: `"result":7`,
    get_latest_block_hash: `"result":"${H("ab")}"`,
    get_block_by_height: `"result":${block(7n)}`,
    get_chain_info: `"result":{"chain_id":"${H("2f")}","genesis_hash":"${H("7e")}","authorities":["${H("b1")}"]}`,
  });
  const o = { url: URL, fetch };
  assert.equal(await rpc.ping(o), "pong");
  assert.equal(await rpc.getBlockHeight(o), 7n);
  assert.equal(await rpc.getLatestBlockHash(o), H("ab"));
  assert.equal((await rpc.getBlockByHeight(7n, o)).header.height, 7n);
  assert.equal((await rpc.getChainInfo(o)).authorities.length, 1);
  assert.deepEqual(
    calls.map((c) => parseExact(c.body).method),
    ["ping", "get_block_height", "get_latest_block_hash", "get_block_by_height", "get_chain_info"],
  );
  for (const c of calls) {
    assert.equal(c.url, `${URL}/rpc`);
    assert.equal(c.init.method, "POST");
    assert.equal(c.init.redirect, "error");
    assert.equal(c.init.cache, "no-store");
    assert.ok(c.init.signal instanceof AbortSignal);
  }
});

test("write methods and every unknown method are refused before any request", async () => {
  const refusedMethods = [
    "submit_transaction",
    "produce_block",
    "get_compute_task",
    "get_block",
    "Ping",
    "ping ",
    "",
    "__proto__",
    "constructor",
    "toString",
  ];
  let fetched = 0;
  const fetch = async () => {
    fetched++;
    throw new Error("must not be called");
  };
  for (const m of refusedMethods) {
    await assert.rejects(rpc.rpcCall(m, undefined, { url: URL, fetch }), (e) => {
      assert.ok(e instanceof rpc.RpcError, m);
      assert.equal(e.kind, "refused", m);
      return true;
    });
  }
  for (const bad of [undefined, null, 1, {}, ["ping"]]) {
    await assert.rejects(rpc.rpcCall(bad, undefined, { url: URL, fetch }), { kind: "refused" });
  }
  assert.equal(fetched, 0, "nothing reached the network");
});

test("no export passes an arbitrary method through", () => {
  const exported = Object.keys(rpc).sort();
  assert.deepEqual(exported, [
    "DEFAULT_RPC_URL",
    "DEFAULT_TIMEOUT_MS",
    "READ_METHODS",
    "RpcError",
    "getBlockByHeight",
    "getBlockHeight",
    "getChainInfo",
    "getLatestBlockHash",
    "ping",
    "rpcCall",
  ]);
  // rpcCall is the only one that takes a method name, and it checks the allow-list.
  assert.equal(rpc.rpcCall.length, 2);
});

test("a request that gets no answer times out", async () => {
  const server = createServer(() => {
    /* never answers */
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  const { port } = server.address();
  const started = Date.now();
  try {
    await assert.rejects(
      rpc.getBlockHeight({ url: `http://127.0.0.1:${port}`, timeoutMs: 200 }),
      (e) => e instanceof rpc.RpcError && e.kind === "timeout",
    );
    const elapsed = Date.now() - started;
    assert.ok(elapsed >= 150 && elapsed < 3000, `took ${elapsed} ms`);
  } finally {
    server.closeAllConnections?.();
    await new Promise((r) => server.close(r));
  }
  assert.equal(rpc.DEFAULT_TIMEOUT_MS, 5000);
});

test("an unreachable node is unavailable", async () => {
  const server = createServer();
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  const { port } = server.address();
  await new Promise((r) => server.close(r)); // nothing listens on it now
  await assert.rejects(rpc.ping({ url: `http://127.0.0.1:${port}`, timeoutMs: 2000 }), { kind: "unavailable" });
});

test("block heights accept decimal digits only", () => {
  const refused = ["", "12abc", "1e3", "-1", "+1", " 1", "1 ", "0x10", "1.0", "1_000", "１２", "١٢", "NaN", "Infinity"];
  assert.equal(refused.length, 14);
  for (const s of refused) assert.deepEqual(parseHeight(s), { ok: false, reason: "invalid" }, JSON.stringify(s));
  assert.deepEqual(parseHeight("0"), { ok: true, height: 0n });
  assert.deepEqual(parseHeight("12"), { ok: true, height: 12n });
  assert.deepEqual(parseHeight("007"), { ok: true, height: 7n });
});

test("heights keep every u64 digit and nothing above u64::MAX", () => {
  assert.equal(U64_MAX, 2n ** 64n - 1n);
  for (const s of ["9007199254740993", "18446744073709551614", "18446744073709551615", "0018446744073709551615"]) {
    const r = parseHeight(s);
    assert.ok(r.ok, s);
    assert.equal(r.height.toString(), s.replace(/^0+(?=\d)/, ""), s);
  }
  for (const s of ["18446744073709551616", "99999999999999999999", "1".repeat(100)]) {
    assert.deepEqual(parseHeight(s), { ok: false, reason: "out-of-range" }, s);
  }
});

test("u64 values cross the RPC boundary exactly, both ways", async () => {
  const max = U64_MAX;
  const { fetch, calls } = stubFetch({
    get_block_height: `"result":${max}`,
    get_block_by_height: `"result":${block(max, max)}`,
  });
  const o = { url: URL, fetch };
  assert.equal(await rpc.getBlockHeight(o), max);
  const b = await rpc.getBlockByHeight(max, o);
  assert.equal(b.header.height, max);
  assert.equal(b.header.timestamp, max);
  // Sent as the exact digits, not a rounded number.
  assert.match(calls[1].body, /"params":\{"height":18446744073709551615\}/);
  // And shown exactly.
  assert.match(stringifyExact(b, 2), /"height": 18446744073709551615/);
  assert.equal(formatTimestamp(max), "18446744073709551615 s (beyond the displayable range)");
  assert.equal(formatTimestamp(0n), "genesis");
  assert.equal(formatTimestamp(1_700_000_000n), "2023-11-14 22:13:20 UTC");
});

test("out-of-range heights and malformed values are refused, not sent or accepted", async () => {
  let fetched = 0;
  const fetch = async () => {
    fetched++;
    throw new Error("must not be called");
  };
  for (const h of [-1n, U64_MAX + 1n, 1, "1"]) {
    await assert.rejects(rpc.getBlockByHeight(h, { url: URL, fetch }), { kind: "refused" });
  }
  assert.equal(fetched, 0);
  const answers = [
    `"result":-1`,
    `"result":18446744073709551616`,
    `"result":1.5`,
    `"result":"7"`,
    `"result":null`,
  ];
  for (const a of answers) {
    const { fetch: f } = stubFetch({ get_block_height: a });
    await assert.rejects(rpc.getBlockHeight({ url: URL, fetch: f }), { kind: "malformed" }, a);
  }
});

test("RPC errors are safe: a kind and a code, never the node's text", async () => {
  const secret = "storage error: C:\\\\secret\\\\path at 10.0.0.5";
  const { fetch } = stubFetch({ get_block_by_height: `"error":{"code":-32603,"message":"${secret}"}` });
  await assert.rejects(rpc.getBlockByHeight(3n, { url: URL, fetch }), (e) => {
    assert.equal(e.kind, "rpc-error");
    assert.equal(e.code, -32603);
    assert.ok(!e.message.includes("secret") && !e.message.includes("10.0.0.5"), e.message);
    return true;
  });

  // A non-JSON 500 with a body: unavailable, and the body is not carried.
  const html = async () => ({ status: 502, text: async () => "<html>upstream 10.0.0.5 failed</html>" });
  await assert.rejects(rpc.ping({ url: URL, fetch: html }), (e) => {
    assert.equal(e.kind, "unavailable");
    assert.ok(!e.message.includes("10.0.0.5"));
    return true;
  });

  // Not the answer to this request: malformed.
  const cases = [
    `{"jsonrpc":"2.0","id":999999,"result":1}`,
    `{"jsonrpc":"1.0","id":1,"result":1}`,
    `{"jsonrpc":"2.0","id":1}`,
    `[1]`,
    `{"jsonrpc":"2.0","id":1,"result":1} trailing`,
  ];
  for (const text of cases) {
    const f = async () => ({ status: 200, text: async () => text });
    await assert.rejects(rpc.getBlockHeight({ url: URL, fetch: f }), { kind: "malformed" }, text);
  }
});

test("the endpoint comes from MBONGO_RPC_URL, and must be http or https", async () => {
  const { fetch, calls } = stubFetch({ ping: `"result":"pong"` });
  const saved = process.env.MBONGO_RPC_URL;
  try {
    process.env.MBONGO_RPC_URL = "http://10.9.8.7:1234/";
    await rpc.ping({ fetch });
    assert.equal(calls[0].url, "http://10.9.8.7:1234/rpc");
    for (const bad of ["file:///etc/passwd", "javascript:alert(1)", "not a url", "ftp://host"]) {
      await assert.rejects(rpc.ping({ url: bad, fetch }), { kind: "refused" }, bad);
    }
  } finally {
    if (saved === undefined) delete process.env.MBONGO_RPC_URL;
    else process.env.MBONGO_RPC_URL = saved;
  }
  assert.equal(rpc.DEFAULT_RPC_URL, "http://127.0.0.1:9944");
});

test("the exact parser keeps integers exact and object keys ordinary", () => {
  const v = parseExact(`{"a":18446744073709551615,"b":-3,"c":1.5,"d":"x\\"y","__proto__":{"polluted":true}}`);
  assert.equal(v.a, 18446744073709551615n);
  assert.equal(v.b, -3n);
  assert.equal(v.c, 1.5);
  assert.equal(v.d, 'x"y');
  assert.equal(Object.getPrototypeOf(v), Object.prototype);
  assert.deepEqual(Object.keys(v), ["a", "b", "c", "d", "__proto__"]);
  assert.equal({}.polluted, undefined);
  assert.equal(stringifyExact({ n: 18446744073709551615n, s: "z", l: [1n, null] }), '{"n":18446744073709551615,"s":"z","l":[1,null]}');
  assert.equal(stringifyExact({ a: { b: [] } }, 2), JSON.stringify({ a: { b: [] } }, null, 2));
  for (const bad of ["", "{", "[1,]", "01", "1.", "tru", '"unterminated', "{} {}"]) {
    assert.throws(() => parseExact(bad), /invalid JSON/, bad);
  }
});
