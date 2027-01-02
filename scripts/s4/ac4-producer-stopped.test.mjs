// Tests of scripts/s4/ac4-producer-stopped.mjs against a false follower and a
// false producer, written here. They show that the script tells the cases apart.
// They show nothing about the node: no node runs in them.
//   (cd sdk/typescript && npm ci && npm run build) && node --test scripts/s4/ac4-producer-stopped.test.mjs
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import { spawn } from "node:child_process";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { after, test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";

import { compare } from "./ac4-compare.mjs";
import { filesHolding, run } from "./ac4-producer-stopped.mjs";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const SDK = path.join(ROOT, "sdk", "typescript");
const load = (p) => import(pathToFileURL(path.join(SDK, p)).href);
const { transactionHash } = await load("dist/transaction.js");
const { parseExact, stringifyExact } = await load("dist/json-exact.js");
const DEV = JSON.parse(fs.readFileSync(path.join(ROOT, "test-vectors", "rpc", "chain-info-rpc-v1.json"), "utf8")).chains.dev.result;
const TMP = fs.mkdtempSync(path.join(os.tmpdir(), "ac4-test-"));
after(() => fs.rmSync(TMP, { recursive: true, force: true }));

const hash = (text) => "0x" + createHash("sha256").update(text).digest("hex");
const txHash = (tx) => "0x" + Buffer.from(transactionHash(tx)).toString("hex");
const port = (server) => server.address().port;
const listen = (server, at = 0) => new Promise((r) => server.listen(at, "127.0.0.1", () => r(server)));
const close = (server) => new Promise((r) => (server.closeAllConnections?.(), server.close(r)));

/** A follower and its producer, in one object. `fault` names the one thing that goes wrong. */
async function network(fault, blockMs = 25) {
  const blocks = [{ hash: hash("0"), parent: "0x" + "00".repeat(32), txs: [] }];
  const state = { up: true, pending: [], forwards: {}, accounts: new Map(), seen: [], requests: [], kept: null };
  const acc = (a) => state.accounts.get(a) ?? state.accounts.set(a, { balance: 1000n, nonce: 0 }).get(a);
  const produce = () => {
    const n = blocks.length;
    const txs = state.pending.splice(0);
    for (const tx of txs) {
      if (Number(tx.nonce) !== acc(tx.sender).nonce) continue; // a second one has no effect
      acc(tx.sender).nonce++;
      acc(tx.sender).balance -= tx.amount;
      acc(tx.receiver).balance += tx.amount;
    }
    blocks.push({ hash: hash(`${n}`), parent: fault === "other chain" && n > 1 && state.restarted ? hash("x") : blocks[n - 1].hash, txs });
  };
  const timer = setInterval(() => state.up && produce(), blockMs);
  const refuse = (kind) => {
    state.forwards[kind] = (state.forwards[kind] ?? 0) + 1;
    return { error: { code: -32603, message: "internal backend error", data: { kind } } };
  };
  const submit = (tx) => {
    state.seen.push(txHash(tx));
    state.last = tx;
    if (!state.up) {
      if (fault === "accepts") return { result: txHash(tx) };
      if (fault === "outcome_unknown" || fault === "bad_response") return refuse(fault);
      if (fault === "no_route") return refuse("no_route");
      if (fault === "retains") state.kept = tx;
      if (fault === "queued for a moment") setTimeout(() => (state.queued = true), 1);
      if (fault === "evicted unseen") setTimeout(() => (state.evictions = { expired: 1 }), 30);
      return refuse("not_delivered");
    }
    if (fault === "resend refused" && state.restarted) return refuse("not_delivered");
    state.forwards.accepted = (state.forwards.accepted ?? 0) + 1;
    state.pending.push(tx);
    if (fault === "twice" && state.restarted) setTimeout(() => state.pending.push(tx), 60);
    return { result: txHash(tx) };
  };
  const find = (h) => {
    for (const [height, b] of blocks.entries()) {
      const position = b.txs.findIndex((t) => txHash(t) === h);
      if (position >= 0) return { status: "INCLUDED", transaction_hash: h, chain_id: DEV.chain_id, block_height: height, block_hash: b.hash, position };
    }
    return { status: "UNKNOWN", transaction_hash: h, chain_id: DEV.chain_id };
  };
  const answers = {
    get_chain_info: () => ({ result: fault === "other network" ? { ...DEV, chain_id: hash("other") } : DEV }),
    submit_transaction: submit,
    get_transaction_location: (p) => ({ result: find(p.hash) }),
    get_block_by_height: (p) => {
      const b = blocks[Number(p.height)];
      const zero = "0x" + "00".repeat(32);
      const header = { parent_hash: b.parent, state_root: zero, transactions_root: zero, timestamp: 0, height: Number(p.height), producer: DEV.authorities[0] };
      return { result: { header, body: { transactions: b.txs }, producer_signature: "0x" + "00".repeat(64) } };
    },
  };
  const rpc = await listen(
    http.createServer(async (request, response) => {
      const chunks = [];
      for await (const c of request) chunks.push(c);
      const raw = Buffer.concat(chunks).toString("utf8");
      const call = parseExact(raw);
      if (call.method === "submit_transaction") state.requests.push(raw);
      const answer = answers[call.method](call.params);
      response.writeHead(answer.error ? 500 : 200, { "Content-Type": "application/json" });
      response.end(stringifyExact({ jsonrpc: "2.0", ...answer, id: call.id }));
    }),
  );
  const rest = await listen(
    http.createServer((request, response) => {
      const [, kind, id, sub] = request.url.split("/");
      let code = 200;
      let body;
      if (kind === "status") {
        const tip = blocks.length - 1;
        body = { role: "follower", accepts_transactions: true, height: tip, head_hash: blocks[tip].hash, peers: state.up ? 1 : 0, unverified_peer_height: tip, mempool: { pending: state.queued ? 1 : 0, max_pending: 1 }, evictions: state.evictions ?? {}, forwards: state.forwards };
      } else if (kind === "accounts") {
        if (state.accounts.has(id) || id !== "0x" + "5e".repeat(32)) body = { balance: acc(id).balance.toString(), nonce: acc(id).nonce };
        else [code, body] = [404, { error: "no account" }];
      } else if (kind === "transactions" && sub === "status") body = state.queued ? { status: "pending" } : { status: "forward_failed", reason: "not_delivered" };
      response.writeHead(code, { "Content-Type": "application/json" });
      response.end(JSON.stringify(body));
    }),
  );
  acc("0x" + "5e".repeat(32)).balance = 0n;
  let doors = [await listen(net.createServer((s) => s.destroy())), await listen(net.createServer((s) => s.destroy()))];
  const [forwardPort, p2pPort] = doors.map(port);
  const operator = async (step) => {
    state.steps = [...(state.steps ?? []), step];
    if (step === "RESEND") {
      state.before = { requests: state.requests.length, files: fs.readdirSync(state.out) };
      if (fault === "late") await new Promise((r) => (state.pending.push(state.last), setTimeout(r, 200)));
      return;
    }
    if (fault === "queued for a moment" && step === "RESTART") setTimeout(() => (state.queued = false), 50);
    state.up = step === "RESTART";
    if (step === "STOP") await Promise.all(doors.map(close));
    else {
      state.restarted = true;
      doors = await Promise.all([forwardPort, p2pPort].map((p) => listen(net.createServer((s) => s.destroy()), p)));
      if (state.kept) setTimeout(() => state.pending.push(state.kept), 60);
    }
  };
  const stop = async () => {
    clearInterval(timer);
    await Promise.all([rpc, rest, ...doors].map((s) => (s.listening ? close(s) : null)));
  };
  return { handlers: [rpc, rest].map((s) => s.listeners("request")[0]), state, blocks, operator, stop, forwardPort, p2pPort, rpc: `http://127.0.0.1:${port(rpc)}/rpc`, rest: `http://127.0.0.1:${port(rest)}` };
}

let runs = 0;
async function attempt(fault, change = {}) {
  const net = await network(fault);
  const binary = path.join(TMP, `node-${++runs}`);
  fs.writeFileSync(binary, `binary ${runs}`);
  const out = path.join(TMP, `out-${runs}`);
  net.state.out = out;
  const config = {
    sdk: SDK, out, rpc: net.rpc, rest: net.rest, producerHost: "127.0.0.1", forwardPort: net.forwardPort, p2pPort: net.p2pPort,
    nodeBinary: binary, nodeSha256: createHash("sha256").update(`binary ${runs}`).digest("hex"), sourceCommit: "0".repeat(40),
    blockTime: 0.02, pollMs: 5, probeMs: 500, idleMs: 100, absenceBlocks: 8, afterBlocks: 6, inclusionMs: 3000, operatorMs: 3000, ...change,
  };
  try {
    return { net, out, report: await run(config, { operator: net.operator, say: () => {} }) };
  } finally {
    await net.stop();
  }
}
const names = (report, ok) => report.checks.filter((k) => k.ok === ok).map((k) => k.name);

test("a node that behaves: PASS, with the same bytes sent twice and every file summed", async () => {
  const { net, out, report } = await attempt(null);
  assert.equal(report.verdict, "PASS", report.reason);
  assert.equal(report.checks.length, 22);
  assert.deepEqual(names(report, false), []);
  const { requests, seen } = net.state;
  assert.equal(requests.length, 3);
  assert.notEqual(requests[0], requests[1]);
  assert.equal(requests[1], requests[2]);
  assert.equal(seen[1], report.refused.hash);
  assert.equal(fs.readFileSync(path.join(out, "refused.request.json"), "utf8"), requests[1]);
  const answer = JSON.parse(fs.readFileSync(path.join(out, "refused.response.json"), "utf8"));
  assert.equal(answer.status, 500);
  assert.equal(JSON.parse(answer.body_utf8).error.data.kind, "not_delivered");
  assert.ok(answer.raw_headers.length > 0);
  assert.ok(report.interval.observed_tips.length >= 8);
  assert.deepEqual(net.state.steps, ["STOP", "RESTART", "RESEND"]);
  assert.equal(net.state.before.requests, 2, "nothing is sent again before the operator's word");
  assert.ok(net.state.before.files.includes("before-resend.json"));
  assert.ok(report.local_queue.readings >= 10);
  assert.equal(report.results.retransmission_before_resend, "none found");
  assert.equal(report.results.inclusions_after_resend, 1);
  assert.match(report.results.local_queue, /never in its mempool/);
  assert.match(report.claims.observed, /^No retransmission was observed: blocks \d+ to \d+/);
  const sums = fs.readFileSync(path.join(out, "SHA256SUMS"), "utf8").trim().split("\n");
  assert.equal(sums.length, fs.readdirSync(out).length - 1);
});

for (const [fault, verdict, reason] of [
  ["outcome_unknown", "INCONCLUSIVE", /answered outcome_unknown/],
  ["bad_response", "INCONCLUSIVE", /answered bad_response/],
  ["accepts", "FAIL", /^refused explicitly, as not_delivered/],
  ["no_route", "FAIL", /^refused explicitly, as not_delivered.*no_route/],
  ["retains", "FAIL", /^the refused transfer is in no block before the resend/],
  ["queued for a moment", "FAIL", /^the follower's queue never held it, at any reading/],
  ["evicted unseen", "FAIL", /^the follower's queue never held it, at any reading/],
  ["late", "FAIL", /^still in no block when the same bytes are sent again/],
  ["twice", "FAIL", /^included exactly once, after the resend/],
  ["resend refused", "FAIL", /^the same bytes are admitted after the restart/],
  ["other chain", "INCONCLUSIVE", /^the producer continued the same chain/],
  ["other network", "INCONCLUSIVE", /^the network is the built-in dev network/],
]) {
  test(`${fault}: ${verdict}`, async () => {
    const { net, report } = await attempt(fault);
    assert.equal(report.verdict, verdict, report.reason);
    assert.match(report.reason, reason);
    const sent = { "other network": 0, twice: 3, "resend refused": 3 }[fault] ?? 2;
    assert.equal(net.state.requests.length, sent, "the script sent something it should not have");
    if (!["twice", "resend refused", "late"].includes(fault)) assert.match(report.claims.observed, /^Nothing/);
  });
}

test("another binary, or an address that is not loopback, stops it before anything is sent", async () => {
  const { net, report } = await attempt(null, { nodeSha256: "0".repeat(64) });
  assert.equal(report.verdict, "INCONCLUSIVE");
  assert.match(report.reason, /^the follower's binary is the expected one/);
  assert.equal(net.state.requests.length, 0);
  await assert.rejects(attempt(null, { rpc: "http://192.0.2.1:9944/rpc" }), /must be http on loopback/);
});

/** Runs the producer's script, and gives its exit status and output. */
const powershell = (...args) => script(path.join(ROOT, "scripts", "s4", "ac4-producer.ps1"), ...args);
const script = (file, ...args) =>
  new Promise((resolve) => {
    const child = spawn("powershell.exe", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", file, ...args], { stdio: ["ignore", "pipe", "pipe"] });
    let text = "";
    for (const stream of [child.stdout, child.stderr]) stream.on("data", (d) => (text += d));
    child.on("close", (code) => resolve({ code, text }));
  });
const windows = { skip: process.platform === "win32" ? false : "Windows PowerShell only" };

test("the producer's snapshot agrees with the run, and a changed one does not", windows, async () => {
  const net = await network(null);
  const dir = fs.mkdtempSync(path.join(TMP, "b-"));
  const binary = path.join(dir, "node");
  fs.writeFileSync(binary, "x");
  const out = path.join(TMP, "out-snapshot");
  net.state.out = out;
  after(() => net.stop());
  const report = await run(
    { sdk: SDK, out, rpc: net.rpc, rest: net.rest, producerHost: "127.0.0.1", forwardPort: net.forwardPort, p2pPort: net.p2pPort, nodeBinary: binary, nodeSha256: createHash("sha256").update("x").digest("hex"), sourceCommit: "0".repeat(40), blockTime: 0.02, pollMs: 5, probeMs: 500, idleMs: 100, absenceBlocks: 8, afterBlocks: 6, inclusionMs: 3000, operatorMs: 3000 },
    { operator: net.operator, say: () => {} },
  );
  assert.equal(report.verdict, "PASS", report.reason);
  net.state.up = false; // the false chain stands still while it is read
  const shot = await powershell("Snapshot", "-Dir", dir, "-Hash", report.refused.hash, "-RpcPort", new URL(net.rpc).port, "-RestPort", new URL(net.rest).port);
  await net.stop();
  assert.equal(shot.code, 0, shot.text);
  const snapshot = path.join(dir, fs.readdirSync(dir).find((n) => n.startsWith("snapshot-")));
  assert.equal(fs.readdirSync(snapshot).length, 5);
  const same = await compare(SDK, out, snapshot);
  assert.equal(same.ok, true, JSON.stringify(same));
  assert.equal(same.compared, same.follower_blocks);
  assert.equal(same.refused_in_producer_blocks.length, 1);

  const file = path.join(snapshot, "blocks.jsonl");
  const lines = fs.readFileSync(file, "utf8").split("\n");
  lines[5] = lines[5].replace(/"parent_hash":"0x../, '"parent_hash":"0x00');
  fs.writeFileSync(file, lines.join("\n"));
  const changed = await compare(SDK, out, snapshot);
  assert.deepEqual([changed.ok, changed.different], [false, [5]]);
});

test("the search of files finds bytes, and names what it could not read", () => {
  const dir = fs.mkdtempSync(path.join(TMP, "files-"));
  fs.mkdirSync(path.join(dir, "sub"));
  fs.writeFileSync(path.join(dir, "sub", "a"), Buffer.from("00112233", "hex"));
  fs.writeFileSync(path.join(dir, "b"), "nothing");
  assert.deepEqual(filesHolding(dir, Buffer.from("1122", "hex")), { read: 2, holding: [path.join(dir, "sub", "a")], unreadable: [] });
  assert.equal(filesHolding(path.join(dir, "absent"), Buffer.from("x")).unreadable.length, 1);
});

/** A kit for B whose firewall and node are false: both only say what was asked of them. No real rule, no real node. */
async function kit(net, fault) {
  const dir = fs.mkdtempSync(path.join(TMP, "kit-"));
  const rulePath = path.join(dir, "false-rule.json");
  const calls = [];
  const inner = net ? net.handlers.map((h) => http.createServer(h)) : [];
  const free = async () => { const s = await listen(net_server()); const p = port(s); await close(s); return p; };
  const [rpcPort, restPort] = [await free(), await free()];
  const control = await listen(
    http.createServer(async (request, response) => {
      const what = request.url.slice(1);
      calls.push(what);
      if (what === "Start") {
        await net.operator("RESTART");
        await Promise.all([listen(inner[0], rpcPort), listen(inner[1], restPort)]);
      } else if (what === "Stop") {
        await net.operator("STOP");
        await Promise.all(inner.map(close));
      }
      response.end("ok");
    }),
  );
  fs.copyFileSync(process.execPath, path.join(dir, "mbongo-node.exe"));
  fs.copyFileSync(path.join(ROOT, "scripts", "s4", "ac4-b.ps1"), path.join(dir, "ac4-b.ps1"));
  const sum = createHash("sha256").update(fs.readFileSync(process.execPath)).digest("hex");
  fs.writeFileSync(path.join(dir, "kit.json"), JSON.stringify({ follower_address: "127.0.0.1", node_sha256: fault === "other binary" ? "0".repeat(64) : sum }));
  fs.writeFileSync(
    path.join(dir, "ac4-firewall.ps1"),
    `param([Parameter(Position=0)]$Action,$Exe,$Address,$PeerAddress,$ForwardPort,$P2pPort)
$f = '${rulePath}'
Add-Content -LiteralPath '${path.join(dir, "false-firewall.log")}' $Action
if ($Action -eq 'Open') { [IO.File]::WriteAllText($f, ([ordered]@{present=$true;enabled='True';direction='Inbound';action='Allow';program=$Exe;protocol='TCP';local_ports=@("$ForwardPort","$P2pPort"|Sort-Object);remote_address=@(${fault === "open to all" ? "'Any'" : "$PeerAddress"});local_address=@($Address);other_rules_for_this_program=@()} | ConvertTo-Json -Compress)) }
elseif ($Action -eq 'Close') { ${fault === "rule stays" ? "" : "Remove-Item -LiteralPath $f"} }
elseif (Test-Path -LiteralPath $f) { Get-Content -LiteralPath $f -Raw } else { '{"present":false,"other_rules_for_this_program":[]}' }
`,
  );
  fs.writeFileSync(
    path.join(dir, "ac4-producer.ps1"),
    `param([Parameter(Position=0)]$Action,$Dir,$Sha256,$Address,$ForwardPort,$P2pPort,$RpcPort,$RestPort,$BlockTime)
$null = Invoke-WebRequest -UseBasicParsing -Uri "http://127.0.0.1:${port(control)}/$Action"
$mark = Join-Path $Dir 'producer.pid.json'
if ($Action -eq 'Start') { Set-Content -LiteralPath $mark 'x' } elseif ($Action -eq 'Stop') { if (-not (Test-Path -LiteralPath $mark)) { throw 'the producer is not running' }; Remove-Item -LiteralPath $mark }
`,
  );
  const ports = ["-RpcPort", rpcPort, "-RestPort", restPort, "-ForwardPort", net?.forwardPort ?? 19955, "-P2pPort", net?.p2pPort ?? 31333].map(String);
  return {
    dir, calls,
    b: (...args) => script(path.join(dir, "ac4-b.ps1"), ...args, ...ports),
    firewall: () => fs.readFileSync(path.join(dir, "false-firewall.log"), "utf8").trim().split(/\r?\n/),
    prepare: (address = "127.0.0.1") => {
      fs.mkdirSync(path.join(dir, "forward"));
      fs.writeFileSync(path.join(dir, "forward", "listener.json"), JSON.stringify({ listen: `${address}:${net.forwardPort}` }));
    },
    stop: () => Promise.all([control, ...inner].map((s) => (s.listening ? close(s) : null))),
  };
}
const net_server = () => net.createServer();

test("the two sides together, on a false network: B stops, restarts and cleans up by itself", windows, async () => {
  const fake = await network(null, 200);
  await fake.operator("STOP");
  const b = await kit(fake, null);
  after(() => Promise.all([fake.stop(), b.stop()]));
  b.prepare();
  const running = b.b("Run", "-PollMs", "100", "-StoppedSeconds", "4", "-BlocksAfter", "25");
  while (!b.calls.includes("Start")) await new Promise((r) => setTimeout(r, 50));
  const binary = path.join(b.dir, "x");
  fs.writeFileSync(binary, "x");
  const out = path.join(TMP, "out-both");
  const report = await run(
    { sdk: SDK, out, rpc: fake.rpc, rest: fake.rest, producerHost: "127.0.0.1", forwardPort: fake.forwardPort, p2pPort: fake.p2pPort, nodeBinary: binary, nodeSha256: createHash("sha256").update("x").digest("hex"), sourceCommit: "0".repeat(40), blockTime: 0.2, pollMs: 20, probeMs: 500, idleMs: 500, absenceBlocks: 10, afterBlocks: 5, inclusionMs: 15000, operatorMs: 30000 },
    { operator: async () => {}, say: () => {} },
  );
  const ended = await running;
  assert.equal(report.verdict, "PASS", report.reason);
  assert.equal(ended.code, 0, ended.text);
  assert.deepEqual(b.calls, ["Start", "Stop", "Start", "Snapshot", "Stop"]);
  assert.deepEqual(b.firewall().filter((a) => a !== "Show"), ["Open", "Close"]);
  assert.match(ended.text, /cleanup complete/);
  assert.equal(fs.existsSync(path.join(b.dir, "false-rule.json")), false);
});

for (const [fault, code, started, says] of [
  ["ended early", 1, ["Start", "Stop"], /ended by the operator[^]*cleanup complete/],
  ["open to all", 1, [], /the firewall rule is not the one meant[^]*cleanup complete/],
  ["rule stays", 1, ["Start", "Stop"], /CLEANUP INCOMPLETE/],
  ["other binary", 1, [], /STOP: mbongo-node.exe is[^]*cleanup complete/],
  ["other address", 1, [], /the address changed[^]*cleanup complete/],
]) {
  test(`B, ${fault}: nothing is left, or it says what is`, windows, async () => {
    const fake = await network(null, 200);
    await fake.operator("STOP");
    const b = await kit(fake, fault);
    after(() => Promise.all([fake.stop(), b.stop()]));
    b.prepare(fault === "other address" ? "127.0.0.2" : undefined);
    const running = b.b("Run", "-PollMs", "100");
    if (started.length) {
      while (!b.calls.includes("Start")) await new Promise((r) => setTimeout(r, 50));
      fs.writeFileSync(path.join(b.dir, "END"), "");
    }
    const ended = await running;
    assert.equal(ended.code, code, ended.text);
    assert.match(ended.text, says);
    assert.deepEqual(b.calls, started);
    assert.equal(fs.existsSync(path.join(b.dir, "false-rule.json")), fault === "rule stays");
    if (fault === "other binary" || fault === "other address") assert.deepEqual([...new Set(b.firewall())], ["Show"], "the rule was opened");
  });
}
