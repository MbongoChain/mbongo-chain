// The relay of private requests: where it leads, for whom, and that it keeps nothing. The channel itself, and a gateway that
// attacks it, are in crates/mbongo-compute/tests/private_transport.rs.
import assert from "node:assert/strict";
import http from "node:http";
import net from "node:net";
import { mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { after, before, beforeEach, test } from "node:test";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { createGateway } from "../gateway.mjs";
import { chatJob } from "../job.mjs";
import { createPool } from "../providers.mjs";
import { createRelay, serverName } from "../relay.mjs";
import { createUsers } from "../users.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const model = { id: "m", name: "M", sha256: "ab".repeat(32) };
const [A, B, OPEN, V] = ["0x" + "a1".repeat(32), "0x" + "b2".repeat(32), "0x" + "c3".repeat(32), "0x" + "d4".repeat(32)];
const MARK = "a-secret-question-4711";
let gateway, port, users, dir, entries, services, verifier, received, listening, decoy, lure, decoyReceived = [];

/** A service: says who it is on one port, and echoes on the other. It names a decoy as its port: the relay must not listen. */
async function service() {
  const echo = net.createServer((s) => { s.on("error", () => {}); s.on("data", (d) => { received.push(d); s.write(d); }); });
  const privatePort = await new Promise((r) => echo.listen(0, "127.0.0.1", () => r(echo.address().port)));
  const plain = http.createServer((req, res) => {
    if (req.url !== "/v1/encryption-identity") return res.writeHead(404).end();
    res.end(JSON.stringify({ identity: "signed text", signature: "ab", port: decoy, extra: "internal" }));
  });
  const p = await new Promise((r) => plain.listen(0, "127.0.0.1", () => r(plain.address().port)));
  return { url: `http://127.0.0.1:${p}`, private_url: `http://127.0.0.1:${privatePort}`, privatePort, close: () => { echo.close(); plain.close(); plain.closeAllConnections(); } };
}
const keys = {};
before(async () => {
  dir = mkdtempSync(path.join(os.tmpdir(), "mbongo-private-test-"));
  users = createUsers(dir);
  keys.Ada = users.add("Ada", { requests_per_day: 6 });
  keys.Bob = users.add("Bob", { providers: ["B"] });
  lure = net.createServer((s) => { s.on("error", () => {}); s.on("data", (d) => decoyReceived.push(d)); });
  decoy = await new Promise((r) => lure.listen(0, "127.0.0.1", () => r(lure.address().port)));
  services = await Promise.all([service(), service(), service(), service()]);
  const claims = (isolation) => ({ eligible: true, declaration: { claims: { "x.mbongo.isolation": isolation, "x.mbongo.models": [] } } });
  entries = [
    { name: "A", executor: A, url: services[0].url, private_url: services[0].private_url, client_key_file: "k" }, { name: "B", executor: B, url: services[1].url, private_url: services[1].private_url, client_key_file: "k" },
    { name: "Open", executor: OPEN, url: services[2].url, private_url: services[2].private_url, client_key_file: "k" },
  ];
  const pool = createPool({ entries: () => entries, compute: (e) => ({ declaration: async () => claims(e.name === "Open" ? "NONE" : "ENFORCED") }), models: [model] });
  verifier = { name: "V", address: V, url: services[3].url, private_url: services[3].private_url };
  const relay = createRelay({ pool, verifier: () => verifier, users });
  port = await new Promise((r) => { const s = http.createServer().listen(0, "127.0.0.1", () => { const p = s.address().port; s.close(() => r(p)); }); });
  const verification = { describe: () => null, verify: async () => { throw new Error("not here"); } };
  gateway = createGateway({ verification, relay, pool, node: { status: async () => ({ ready: true, height: 1 }) }, users, models: [model], port });
  await new Promise((r) => gateway.listen(port, "127.0.0.1", r));
});
after(() => { gateway.close(); gateway.closeAllConnections(); for (const s of services) s.close(); lure.close(); });
beforeEach(() => { received = []; listening = []; });

/** Opens a tunnel. Resolves with the status, and the socket if there is one. */
function tunnel(target, key = keys.Ada) {
  return new Promise((resolve, reject) => {
    const s = net.connect(port, "127.0.0.1", () => s.write(`CONNECT ${target} HTTP/1.1\r\nHost: ${target}\r\n${key ? `Proxy-Authorization: Bearer ${key}\r\n` : ""}\r\n`));
    s.once("error", reject);
    s.once("data", (d) => { s.on("error", () => {}); listening.push(s); resolve({ status: Number(d.toString().split(" ")[1]), socket: s }); });
  });
}
const closed = () => Promise.all(listening.splice(0).map((s) => new Promise((r) => { if (s.destroyed) return r(); s.once("close", r); s.destroy(); }))).then(() => new Promise((r) => setTimeout(r, 50)));
const to = (role, address) => `${serverName(role, address)}:443`;
const identity = async (name, key = keys.Ada) => { const r = await fetch(`http://127.0.0.1:${port}/v1/mbongo/private/${name}`, { headers: { authorization: `Bearer ${key}` } }); return { status: r.status, json: await r.json() }; };

test("the name is the one that the programs use", () => {
  assert.equal(serverName("verifier", "0x" + "ab".repeat(32)), `${"ab".repeat(16)}.verifier.mbongo.internal`);
});
test("bytes pass both ways, unread and unkept", async () => {
  const said = [];
  const real = { log: console.log, error: console.error };
  console.log = console.error = (...a) => said.push(a.join(" "));
  try {
    const { status, socket } = await tunnel(to("provider", A));
    assert.equal(status, 200);
    const back = new Promise((r) => socket.once("data", r));
    socket.write(MARK);
    assert.equal((await back).toString(), MARK);
    assert.equal(Buffer.concat(received).toString(), MARK);
    await closed();
  } finally { Object.assign(console, real); }
  assert.deepEqual(said, []);
  const files = readdirSync(dir, { recursive: true });
  assert.ok(files.includes("users.json"));
  for (const f of files) assert.ok(!readFileSync(path.join(dir, f), "utf8").includes(MARK), f);
});
test("a tunnel leads to a registered service, or nowhere", async () => {
  const other = "0x" + "ee".repeat(32);
  const targets = [
    "127.0.0.1:22", `127.0.0.1:${services[0].privatePort}`, "localhost:443", "example.com:443", `${serverName("provider", A)}:22`, to("provider", other), to("provider", V), to("verifier", A),
    `${serverName("provider", A)}.example.com:443`, to("other", A),
  ];
  for (const target of targets) assert.equal((await tunnel(target)).status, 404, target);
  assert.equal(received.length, 0);
  await closed();
});
test("the tunnel goes where the operator registered, whatever the service says", async () => {
  const { status, socket } = await tunnel(to("provider", A));
  assert.equal(status, 200);
  const back = new Promise((r) => socket.once("data", r));
  socket.write(MARK);
  await back;
  assert.equal(Buffer.concat(received).toString(), MARK);
  assert.equal(decoyReceived.length, 0, "the port that the service named was used");
  await closed();
  // Not registered for private requests: no tunnel, and no statement.
  const { private_url, ...unregistered } = entries[1];
  entries[1] = unregistered;
  assert.equal((await tunnel(to("provider", B), keys.Bob)).status, 404);
  assert.equal((await identity(serverName("provider", B), keys.Bob)).status, 404);
  entries[1] = { ...unregistered, private_url };
  const v = verifier;
  verifier = { ...v, private_url: undefined };
  assert.equal((await tunnel(to("verifier", V))).status, 404);
  verifier = v;
  await closed();
});
test("a tunnel needs a key, and follows the rules of a request", async () => {
  for (const key of [null, "wrong"]) assert.equal((await tunnel(to("provider", A), key)).status, 407);
  assert.equal((await identity(serverName("provider", A), "wrong")).status, 401);
  // Bob may use B only, nobody but its operator uses one without isolation, and a suspended one gets nothing.
  assert.equal((await tunnel(to("provider", A), keys.Bob)).status, 404);
  assert.equal((await tunnel(to("provider", B), keys.Bob)).status, 200);
  assert.equal((await tunnel(to("provider", OPEN))).status, 404);
  entries[0].suspended = { reason: "VERIFICATION_MISMATCH" };
  assert.equal((await tunnel(to("provider", A))).status, 404);
  assert.equal((await identity(serverName("provider", A))).status, 404);
  delete entries[0].suspended;
  await closed();
});
test("the identity is passed on as it was signed, and nothing else of the service", async () => {
  const { status, json } = await identity(serverName("provider", A));
  assert.equal(status, 200);
  assert.deepEqual(json, { identity: "signed text", signature: "ab" });
  assert.equal((await identity(serverName("verifier", V))).status, 200);
  assert.equal((await identity("..%2Fstatus")).status, 404);
  // Through a tunnel whose port is another. Other routes keep their check, and a page of another site is refused.
  const through = (route, headers) => new Promise((done) => http.get({ host: "127.0.0.1", port, path: route, headers: { host: "127.0.0.1:1", authorization: `Bearer ${keys.Ada}`, ...headers } }, (r) => { r.resume(); done(r.statusCode); }));
  assert.equal(await through(`/v1/mbongo/private/${serverName("provider", A)}`), 200);
  assert.equal(await through("/v1/mbongo/status"), 403);
  assert.equal(await through(`/v1/mbongo/private/${serverName("provider", A)}`, { origin: "https://evil.example" }), 403);
});
test("connections to a provider are counted, those to the verifier are not, and four are open at most", async () => {
  const ada = users.list().find((u) => u.name === "Ada"), before = users.used(ada);
  for (let i = 0; i < 4; i++) assert.equal((await tunnel(to("verifier", V))).status, 200);
  assert.equal((await tunnel(to("verifier", V))).status, 429);
  assert.equal(users.used(ada), before);
  await closed();
  let opened = 0;
  while ((await tunnel(to("provider", A))).status === 200) { opened++; await closed(); assert.ok(opened < 10); }
  // Counted once the connection to the service is made, not before.
  assert.equal(before + opened, 6);
  assert.equal((await tunnel(to("verifier", V))).status, 200, "the day's limit is for providers");
  await closed();
});
test("a private job is blinded, and an ordinary one is as before", () => {
  const p = { maxTokens: 5, seed: 1, temperatureMilli: 0, topPMilli: 1000 };
  const plain = JSON.parse(chatJob(model, p)), blind = JSON.parse(chatJob(model, p, null, "cd".repeat(32)));
  assert.equal("blind" in plain.params, false);
  assert.equal(blind.params.blind, "cd".repeat(32));
  delete blind.params.blind;
  assert.deepEqual(blind, plain);
});
test("the consumer's program refuses to guess whom to trust", () => {
  const mine = mkdtempSync(path.join(os.tmpdir(), "mbongo-consumer-"));
  const good = { chain_id: A, executor: A, verifier: V, gateway_url: "http://127.0.0.1:1", gateway_key_file: "g", genesis: null, programs: ".", rest_url: "x", rpc_url: "x" };
  const run = (settings, input = "hi") => { if (settings) writeFileSync(path.join(mine, "private.json"), JSON.stringify(settings)); return spawnSync(process.execPath, [path.join(here, "..", "private.mjs"), mine, "ask"], { input, encoding: "utf8" }); };
  const { verifier: _, ...without } = good;
  for (const [settings, expected] of [[null, /private\.json is missing/], [without, /verifier/], [{ ...good, verifier: A }, /cannot verify itself/], [{ ...good, executor: "0x01" }, /executor must be/], [{ ...good, url: "x" }, /unknown: url/], [good, /no key yet/]]) {
    const r = run(settings);
    assert.equal(r.status, 1);
    assert.match(r.stderr, expected);
    assert.equal(r.stdout, "");
  }
});

test("an address that is not one this relay may use is refused, and leaves no place taken", async () => {
  const good = entries[0].private_url;
  const key = users.add("Cy", { requests_per_day: 100 });
  for (const bad of ["not a url", "http://localhost:1", "http://127.0.0.1", "http://127.0.0.1:0", "http://10.0.0.1:443", "http://[::ffff:127.0.0.1]:1"]) {
    entries[0].private_url = bad;
    for (let i = 0; i < 5; i++) assert.equal((await tunnel(to("provider", A), key)).status, 502, bad);
  }
  entries[0].private_url = good;
  assert.equal((await tunnel(to("provider", A), key)).status, 200, "places were left taken");
  await closed();
});

test("verifications cannot take every place", async () => {
  for (let i = 0; i < 4; i++) assert.equal((await tunnel(to("verifier", V))).status, 200);
  assert.equal((await tunnel(to("verifier", V), keys.Bob)).status, 429, "a fifth verification tunnel");
  assert.equal((await tunnel(to("provider", B), keys.Bob)).status, 200, "a provider tunnel was refused");
  await closed();
});

test("a change of the registry while a provider is asked wins over the check made before", async () => {
  let release;
  const slow = new Promise((r) => { release = r; });
  const list = [{ name: "S", executor: "0x" + "5a".repeat(32), url: "http://127.0.0.1:1", private_url: "http://127.0.0.1:2", client_key_file: "k" }];
  const pool = createPool({ entries: () => list, compute: () => ({ declaration: async () => { await slow; return { eligible: true, declaration: { claims: { "x.mbongo.isolation": "ENFORCED" } } }; } }), models: [model] });
  const user = { name: "U" }, name = serverName("provider", list[0].executor);
  const asked = pool.permitted(user, name);
  list[0] = { ...list[0], suspended: { reason: "VERIFICATION_MISMATCH" } };
  release();
  assert.equal(await asked, null, "a provider suspended during the check got a tunnel");
  const again = { ...list[0] };
  delete again.suspended;
  list[0] = again;
  assert.deepEqual(await pool.permitted(user, name), { url: "http://127.0.0.1:1", private_url: "http://127.0.0.1:2" });
});

test("a count that cannot be written ends the tunnel, not the gateway", async () => {
  const failing = { find: () => ({ name: "Z", requests_per_day: 10 }), used: () => 0, take: () => { throw new Error("disk full"); } };
  const pool = { permitted: async () => ({ url: services[0].url, private_url: services[0].private_url }) };
  const relay = createRelay({ pool, verifier: () => null, users: failing });
  const server = http.createServer();
  server.on("connect", relay.tunnel);
  const p = await new Promise((r) => server.listen(0, "127.0.0.1", () => r(server.address().port)));
  const outcome = await new Promise((resolve) => {
    const s = net.connect(p, "127.0.0.1", () => s.write(`CONNECT ${to("provider", A)} HTTP/1.1\r\nProxy-Authorization: Bearer x\r\n\r\n`));
    let got = ""; s.on("data", (d) => { got += d; }); s.on("close", () => resolve(got)); s.on("error", () => resolve(got));
  });
  assert.equal(outcome, "", "the tunnel was opened without being counted");
  server.close();
});
