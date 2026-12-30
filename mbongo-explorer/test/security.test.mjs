// EXP-0 security boundary: the read-only RPC allow-list, timeouts, safe
// errors, exact integers and strict height input.
//
// Runs against lib/ compiled to .test-build/ as ESM (`npm test` compiles first), with
// a stub fetch or a local HTTP server. No real node is contacted.

import { test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { createServer as createTcpServer } from "node:net";
import { gzipSync } from "node:zlib";

import * as rpc from "../.test-build/lib/rpc.js";
import { parseHeight, U64_MAX } from "../.test-build/lib/height.js";
import { parseExact, stringifyExact } from "../.test-build/lib/exact-json.js";
import { formatTimestamp } from "../.test-build/lib/format.js";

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
    return new Response(`{"jsonrpc":"2.0","id":${sent.id},${result}}`, { status: 200 });
  };
  return { fetch, calls };
}

test("the allow-list is exactly the six read methods", () => {
  assert.deepEqual([...rpc.READ_METHODS], [
    "ping",
    "get_block_height",
    "get_latest_block_hash",
    "get_block_by_height",
    "get_chain_info",
    "get_transaction_location",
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
    get_transaction_location: `"result":{"status":"UNKNOWN","transaction_hash":"${H("5e")}","chain_id":"${H("2f")}"}`,
  });
  const o = { url: URL, fetch };
  assert.equal(await rpc.ping(o), "pong");
  assert.equal(await rpc.getBlockHeight(o), 7n);
  assert.equal(await rpc.getLatestBlockHash(o), H("ab"));
  assert.equal((await rpc.getBlockByHeight(7n, o)).header.height, 7n);
  assert.equal((await rpc.getChainInfo(o)).authorities.length, 1);
  assert.equal((await rpc.getTransactionLocation(H("5e"), o)).status, "UNKNOWN");
  assert.deepEqual(
    calls.map((c) => parseExact(c.body).method),
    ["ping", "get_block_height", "get_latest_block_hash", "get_block_by_height", "get_chain_info", "get_transaction_location"],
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
    "MAX_RPC_RESPONSE_BYTES",
    "READ_METHODS",
    "RPC_LIMITER",
    "RpcError",
    "getBlockByHeight",
    "getBlockHeight",
    "getChainInfo",
    "getLatestBlockHash",
    "getTransactionLocation",
    "ping",
    "rpcCall",
    "rpcEndpoint",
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
  const html = async () => new Response("<html>upstream 10.0.0.5 failed</html>", { status: 502 });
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
    const f = async () => new Response(text, { status: 200 });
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

// ── Bounded answers (MAX_RPC_RESPONSE_BYTES) ──────────────────────────
//
// A small limit is injected through `maxResponseBytes`, so no test allocates
// anything near the real 64 MiB.

const LIMIT = 1024;
const reply = (id, result) => `{"jsonrpc":"2.0","id":${id},"result":${result}}`;
/** A JSON-RPC answer padded with trailing spaces (valid JSON) to exactly `size` bytes. */
const padded = (text, size) => text + " ".repeat(size - Buffer.byteLength(text));
const idIn = (body) => /"id":(\d+)/.exec(body)?.[1] ?? "0";

/** A local HTTP server. `handler(req, res, id, state)`; `state.closes` counts closed responses. */
async function localServer(handler) {
  const state = { closes: 0, chunks: 0 };
  const s = createServer((req, res) => {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", () => handler(req, res, idIn(body), state));
    res.on("close", () => state.closes++);
  });
  await new Promise((r) => s.listen(0, "127.0.0.1", r));
  return {
    url: `http://127.0.0.1:${s.address().port}`,
    state,
    close: async () => {
      s.closeAllConnections?.();
      await new Promise((r) => s.close(r));
    },
  };
}

/** A raw TCP server that answers the first request with `reply(id)` bytes, then closes. */
async function rawServer(replyFor) {
  const s = createTcpServer((sock) => {
    let got = "";
    sock.on("data", (d) => {
      got += d;
      if (got.includes("\r\n\r\n") && /"id":\d+/.test(got)) sock.end(replyFor(idIn(got)));
    });
    sock.on("error", () => {});
  });
  await new Promise((r) => s.listen(0, "127.0.0.1", r));
  return { url: `http://127.0.0.1:${s.address().port}`, close: () => new Promise((r) => s.close(r)) };
}

const settle = () => new Promise((r) => setTimeout(r, 150));

test("the response limit is 64 MiB", () => {
  assert.equal(rpc.MAX_RPC_RESPONSE_BYTES, 64 * 1024 * 1024);
});

test("an answer below or exactly at the limit is read; one byte over is refused", async () => {
  for (const [size, ok] of [[100, true], [LIMIT, true], [LIMIT + 1, false]]) {
    const fetch = async (_url, init) => new Response(padded(reply(idIn(init.body), 7), size));
    const call = rpc.getBlockHeight({ url: URL, fetch, maxResponseBytes: LIMIT });
    if (ok) assert.equal(await call, 7n, `size ${size}`);
    else await assert.rejects(call, { kind: "malformed" }, `size ${size}`);
  }
});

test("an oversized Content-Length is refused before the body is read", async () => {
  const srv = await localServer((req, res) => {
    res.writeHead(200, { "content-type": "application/json", "content-length": String(1_000_000) });
    res.write("{"); // and then nothing: only the header could decide
  });
  const started = Date.now();
  try {
    await assert.rejects(rpc.getBlockHeight({ url: srv.url, maxResponseBytes: LIMIT, timeoutMs: 5000 }), { kind: "malformed" });
    assert.ok(Date.now() - started < 2000, "refused at once, not at the timeout");
    await settle();
    assert.ok(srv.state.closes >= 1, "the request was aborted");
  } finally {
    await srv.close();
  }
});

test("a chunked answer with no Content-Length is refused once it passes the limit, and the connection closed", async () => {
  const srv = await localServer((req, res, id, state) => {
    res.writeHead(200, { "content-type": "application/json" }); // chunked
    res.write(`{"jsonrpc":"2.0","id":${id},"result":`);
    const timer = setInterval(() => {
      if (state.chunks >= 10_000) return clearInterval(timer); // ~2.5 MB if never cancelled
      state.chunks++;
      res.write(" ".repeat(256));
    }, 1);
    res.on("close", () => clearInterval(timer));
  });
  const started = Date.now();
  try {
    await assert.rejects(rpc.getBlockHeight({ url: srv.url, maxResponseBytes: LIMIT, timeoutMs: 5000 }), { kind: "malformed" });
    assert.ok(Date.now() - started < 2000, "refused at the limit, not at the timeout");
    await settle();
    assert.ok(srv.state.closes >= 1, "the connection was closed");
    assert.ok(srv.state.chunks < 200, `the server stopped early (${srv.state.chunks} chunks sent)`);
  } finally {
    await srv.close();
  }
});

test("a misleading Content-Length never lets more than the limit through", async () => {
  // Smaller than the body: fetch reads the declared bytes only, a broken answer.
  const smaller = await rawServer(
    (id) => `HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 10\r\nconnection: close\r\n\r\n${padded(reply(id, 7), 5000)}`,
  );
  try {
    await assert.rejects(rpc.getBlockHeight({ url: smaller.url, maxResponseBytes: LIMIT }), { kind: "malformed" });
  } finally {
    await smaller.close();
  }
  // Larger than the body, then the connection closes: an interrupted answer.
  const larger = await rawServer(
    (id) => `HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 900\r\nconnection: close\r\n\r\n${reply(id, 7)}`,
  );
  try {
    await assert.rejects(rpc.getBlockHeight({ url: larger.url, maxResponseBytes: LIMIT }), { kind: "unavailable" });
  } finally {
    await larger.close();
  }
});

test("a compressed answer is counted after decoding", async () => {
  // 64 KiB of answer gzips to about a hundred bytes: the header is far below
  // the limit, the decoded body far above it.
  for (const [decoded, ok] of [[200, true], [64 * 1024, false]]) {
    const srv = await localServer((req, res, id) => {
      const gz = gzipSync(Buffer.from(padded(reply(id, 7), decoded)));
      res.writeHead(200, { "content-type": "application/json", "content-encoding": "gzip", "content-length": String(gz.length) });
      res.end(gz);
    });
    try {
      const call = rpc.getBlockHeight({ url: srv.url, maxResponseBytes: LIMIT });
      if (ok) assert.equal(await call, 7n);
      else await assert.rejects(call, { kind: "malformed" });
    } finally {
      await srv.close();
    }
  }
});

test("invalid UTF-8 is refused; valid UTF-8 split across chunks is not", async () => {
  const bytes = (id, middle) =>
    Buffer.concat([Buffer.from(`{"jsonrpc":"2.0","id":${id},"result":"`), Buffer.from(middle), Buffer.from(`"}`)]);
  for (const middle of [[0xff], [0xc3, 0x28], [0xed, 0xa0, 0x80]]) {
    const fetch = async (_url, init) => new Response(bytes(idIn(init.body), middle));
    await assert.rejects(rpc.ping({ url: URL, fetch, maxResponseBytes: LIMIT }), { kind: "malformed" }, JSON.stringify(middle));
  }
  // A body that ends inside a multi-byte sequence.
  const cut = async (_url, init) =>
    new Response(Buffer.concat([Buffer.from(`{"jsonrpc":"2.0","id":${idIn(init.body)},"result":"x"}`), Buffer.from([0xe2, 0x82])]));
  await assert.rejects(rpc.ping({ url: URL, fetch: cut, maxResponseBytes: LIMIT }), { kind: "malformed" });
  // "€" (e2 82 ac) split between two chunks decodes as one character.
  const split = async (_url, init) => {
    const all = bytes(idIn(init.body), [0xe2, 0x82, 0xac]);
    const at = all.indexOf(0x82);
    return new Response(
      new ReadableStream({
        start(c) {
          c.enqueue(all.subarray(0, at));
          c.enqueue(all.subarray(at));
          c.close();
        },
      }),
    );
  };
  assert.equal(await rpc.ping({ url: URL, fetch: split, maxResponseBytes: LIMIT }), "€");
});

test("an answer interrupted mid-body is unavailable", async () => {
  const srv = await localServer((req, res, id) => {
    res.writeHead(200, { "content-type": "application/json" });
    res.write(`{"jsonrpc":"2.0","id":${id},"res`);
    setTimeout(() => res.socket.destroy(), 20);
  });
  try {
    await assert.rejects(rpc.getBlockHeight({ url: srv.url, maxResponseBytes: LIMIT, timeoutMs: 5000 }), { kind: "unavailable" });
  } finally {
    await srv.close();
  }
});

test("a body that stalls after its headers times out, within the limit", async () => {
  const srv = await localServer((req, res, id) => {
    res.writeHead(200, { "content-type": "application/json" });
    res.write(`{"jsonrpc":"2.0","id":${id},`); // then nothing
  });
  const started = Date.now();
  try {
    await assert.rejects(rpc.getBlockHeight({ url: srv.url, maxResponseBytes: LIMIT, timeoutMs: 300 }), { kind: "timeout" });
    const elapsed = Date.now() - started;
    assert.ok(elapsed >= 250 && elapsed < 3000, `took ${elapsed} ms`);
    await settle();
    assert.ok(srv.state.closes >= 1, "the request was aborted");
  } finally {
    await srv.close();
  }
});
