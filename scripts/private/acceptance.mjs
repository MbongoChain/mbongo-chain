// Private requests through the real gateway, with the real engine: the last part of scripts/verification/acceptance.sh. The
// consumer is mbongo-chat/private.mjs, with a key, an account and a directory of its own. Between it and the gateway stands a
// recorder, which sees all that the gateway is sent, and can change it.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { closeSync, mkdirSync, openSync, readFileSync, readSync, readdirSync, writeFileSync } from "node:fs";
import net from "node:net";
import tls from "node:tls";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { serverName } from "../../mbongo-chat/relay.mjs";
import { conforming } from "../../mbongo-chat/test/schema.mjs";
import { NOWHERE, search } from "../provider/traces.mjs";

const here = path.dirname(fileURLToPath(import.meta.url)), chat = path.join(here, "..", "..", "mbongo-chat");
const CLIENT = "0xe734ea6c2b6257de72355e472aa05a4c487e6b463c029ed306df2f01b5636b58";
const PORT = 8750, RECORDER = 8751;

/** How a mark may be written: as it is, in hex, in base64 at each of its three positions, and in the UTF-16 of a JavaScript string. */
function forms(mark) {
  const text = Buffer.from(mark), middle = (pad) => Buffer.concat([Buffer.alloc(pad), text]).toString("base64").slice(pad ? 4 : 0, -4);
  return [text, Buffer.from(text.toString("hex")), ...[0, 1, 2].map((pad) => Buffer.from(middle(pad))), Buffer.from(mark, "utf16le")];
}
const holds = (bytes, marks) => marks.filter((m) => forms(m).some((f) => bytes.includes(f)));

/** Which marks are in the memory of a process now. */
function inMemory(pid, marks) {
  const memory = openSync(`/proc/${pid}/mem`, "r"), found = new Set(), STEP = 16 * 1024 * 1024, OVERLAP = 4096;
  let read = 0;
  for (const line of readFileSync(`/proc/${pid}/maps`, "utf8").split("\n")) {
    const region = /^([0-9a-f]+)-([0-9a-f]+) rw/.exec(line);
    if (!region) continue;
    const [from, to] = region.slice(1).map((x) => parseInt(x, 16));
    for (let at = from; at < to; at += STEP - OVERLAP) {
      const buffer = Buffer.allocUnsafe(Math.min(STEP, to - at));
      let n = 0;
      try { n = readSync(memory, buffer, 0, buffer.length, at); } catch { continue; }
      read += n;
      for (const m of holds(buffer.subarray(0, n), marks)) found.add(m);
    }
  }
  closeSync(memory);
  return { found: [...found], read };
}

export async function privateRequests({ programs, work, executor, identity, liar, step, until }) {
  const PROVIDER = path.join(here, "..", "provider", "mbongo-provider.sh"), VERIFIER = path.join(here, "..", "verification", "mbongo-verifier.sh");
  const at = (...names) => path.join(work, ...names), json = (file, value) => writeFileSync(file, JSON.stringify(value));

  step("private requests: a gateway, a recorder before it, and a consumer with a key of its own");
  const gatewayDir = at("private-gateway"), mine = at("consumer"), exe = (name) => path.join(programs, name);
  mkdirSync(gatewayDir); mkdirSync(mine);
  const chain = { chain_id: "0x2fd700acc09b3d1752ca6fe21e7d6f4844917c5a9fcd41a34fe1d13d7deed1a4", genesis: null, rpc_url: "http://127.0.0.1:9944/rpc", rest_url: "http://127.0.0.1:8080" };
  json(path.join(gatewayDir, "chat.json"), { ...chain, explorer_url: null, port: PORT, programs, local_provider: false, client_key_file: at("client.key") });
  // Where private requests go is the operator's to say, for each service, and not the service's.
  json(path.join(gatewayDir, "providers.json"), { providers: [{ name: "Isolated", executor, url: "http://127.0.0.1:8760", private_url: "http://127.0.0.1:8762", client_key_file: at("client.key") }, { name: "Liar", executor: liar.address, url: liar.url, private_url: liar.private_url, client_key_file: at("client.key") }] });
  json(path.join(gatewayDir, "verifier.json"), { name: "Verifier", address: identity, url: "http://127.0.0.1:8780", private_url: "http://127.0.0.1:8782", client_key_file: at("client.key"), operator: null, automatic: false });
  const admin = (...args) => execFileSync(process.execPath, [path.join(chat, "admin.mjs"), gatewayDir, ...args], { encoding: "utf8" });
  const access = admin("user", "add", "Ada", "--providers", "Isolated,Liar").trim().split("\n").pop();
  const log = openSync(at("private-gateway.log"), "a");
  const gateway = spawn(process.execPath, [path.join(chat, "start.mjs"), gatewayDir], { stdio: ["ignore", log, log] });
  process.on("exit", () => gateway.kill());
  await until("the gateway", async () => (await fetch(`http://127.0.0.1:${PORT}/`)).ok);

  let seen = [], change = null;
  const recorder = net.createServer((consumer) => {
    const up = net.connect(PORT, "127.0.0.1");
    const connection = { tunnel: false }; // after a CONNECT, the bytes are TLS
    for (const [from, to, way] of [[consumer, up, "up"], [up, consumer, "down"]]) {
      from.on("error", () => to.destroy()).on("close", () => to.destroy());
      from.on("data", (d) => {
        if (way === "up" && d.subarray(0, 8).toString() === "CONNECT ") connection.tunnel = true;
        const sent = change?.(d, way, connection) ?? d;
        seen.push(sent);
        to.write(sent);
      });
    }
  });
  await new Promise((r) => recorder.listen(RECORDER, "127.0.0.1", r));

  writeFileSync(path.join(mine, "gateway.key"), access, { mode: 0o600 });
  const trust = { ...chain, programs, gateway_url: `http://127.0.0.1:${RECORDER}`, gateway_key_file: "gateway.key", executor, verifier: identity };
  json(path.join(mine, "private.json"), trust);
  const run = (args, input) => new Promise((resolve) => {
    const child = spawn(process.execPath, [path.join(chat, "private.mjs"), mine, ...args], { stdio: ["pipe", "pipe", "pipe"] });
    let out = "", err = "";
    child.stdout.on("data", (d) => { out += d; }); child.stderr.on("data", (d) => { err += d; });
    child.on("close", (status) => resolve({ status, out, err }));
    child.stdin.end(input);
  });
  const account = (await run(["account"])).out.trim();
  assert.match(account, /^0x[0-9a-f]{64}$/);
  assert.notEqual(account, CLIENT, "the consumer has the gateway's account");
  // An account must exist before it can sign a task: one unit of the dev network.
  execFileSync(exe("mvp_service"), ["--dev", "fund-executor", "--funder-key-file", at("client.key")], { env: { ...process.env, MBONGO_MVP_EXECUTOR_KEY_FILE: path.join(mine, "consumer.key") } });

  const question = (mark, words = 12) => `Repeat this, then count from one to ${words} in words: ${mark}`, newMark = () => `canary-${randomBytes(12).toString("hex")}`;
  const status = () => JSON.parse(readFileSync("/srv/mbongo/status/status.json", "utf8"));

  step("a consumer that the provider's operator did not accept gets nothing, whatever the gateway says");
  {
    const r = await run(["ask"], "hello");
    assert.equal(r.status, 1);
    assert.match(r.err, /does not accept/);
    for (const script of [PROVIDER, VERIFIER]) execFileSync("bash", [script, "allow", account, "consumer"]);
    console.log("  refused, then accepted by the two operators");
  }

  step("a private question: answered, verified, computed again, and nowhere at the gateway");
  const mark = newMark();
  seen = [];
  const watched = ["bin", "host", "keys", "state", "status", "work", "artifacts"].map((d) => `/srv/mbongo/${d}`), verifierDirs = ["bin", "keys", "work", "consumers.json"].map((d) => `/srv/mbongo-verifier/${d}`);
  const traces = search(mark, [gatewayDir, mine, "/run/mbongo-model", ...watched, ...verifierDirs]);
  let ended = false, searches = 0;
  const running = run(["ask", "--temperature", "0", "--json"], question(mark)).finally(() => { ended = true; });
  while (!ended) { assert.deepEqual(traces(), NOWHERE); searches += 1; await new Promise((r) => setTimeout(r, 200)); }
  const asked = await running;
  assert.equal(asked.status, 0, asked.err);
  const answer = JSON.parse(asked.out);
  assert.ok(answer.content.includes(mark), answer.content);
  assert.equal(answer.verification.outcome, "REPRODUCED");
  assert.equal(JSON.parse(answer.verification.signed.report).semantics.original_execution, "NOT_ESTABLISHED");
  assert.equal(answer.checks.length, 5);
  const bytes = Buffer.concat(seen), task = answer.task_id.slice(2);
  const secrets = [mark, "count from one to", task, account.slice(2), "max_tokens", "/v1/tasks/"];
  assert.ok(bytes.length > 20_000, `${bytes.length} bytes`);
  assert.deepEqual(holds(bytes, secrets), [], "the gateway was sent something it can read");
  const after = inMemory(gateway.pid, secrets.slice(0, 4));
  assert.deepEqual(after.found, [], "the gateway's memory holds something of a private request");
  assert.deepEqual(traces(), NOWHERE);
  // The provider knows the consumer itself, and not the gateway in its place. It writes its state every two seconds.
  await until("the provider's state", async () => status().tasks.some((t) => t.task_id === task && t.submitter === account.slice(2)), 10);
  console.log(`  ${bytes.length} bytes passed, ${Math.round(after.read / 2 ** 20)} MiB of the gateway's memory and ${searches} looks at files, arguments and logs: nothing`);

  step("the control: the same searches find an ordinary request");
  {
    const open = newMark();
    seen = [];
    const body = JSON.stringify({ model: "qwen3-4b-instruct-2507-q4_k_m", provider: "Isolated", temperature: 0, max_tokens: 60, messages: [{ role: "user", content: question(open, 5) }] });
    const socket = net.connect(RECORDER, "127.0.0.1"); // not `fetch`: the gateway wants its own name in Host
    socket.write(`POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:${PORT}\r\nAuthorization: Bearer ${access}\r\nContent-Type: application/json\r\nContent-Length: ${Buffer.byteLength(body)}\r\nConnection: close\r\n\r\n${body}`);
    let text = "";
    socket.on("data", (d) => { text += d; });
    await new Promise((done) => socket.on("close", done));
    assert.match(text, /^HTTP\/1\.1 200/);
    assert.deepEqual(holds(Buffer.concat(seen), [open]), [open]);
    assert.deepEqual(inMemory(gateway.pid, [open]).found, [open], "the search of the memory finds nothing at all");
    console.log("  found in what the gateway received, and in its memory");
  }

  step("a private answer with a schema, and one that is false");
  {
    const schema = { type: "object", properties: { city: { type: "string" }, people: { type: "integer" } }, required: ["city", "people"], additionalProperties: false };
    json(path.join(mine, "schema.json"), schema);
    const r = await run(["ask", "--temperature", "0", "--schema", path.join(mine, "schema.json"), "--json"], "Invent a city and how many people live in it.");
    assert.equal(r.status, 0, r.err);
    conforming(schema, JSON.parse(r.out).content); // or it throws
    json(path.join(mine, "private.json"), { ...trust, executor: liar.address });
    liar.accept(account);
    const lie = await run(["ask"], "What is the capital of Canada? One word.");
    assert.equal(lie.status, 4, lie.err);
    assert.match(lie.err, /MISMATCH/);
    json(path.join(mine, "private.json"), trust);
    console.log("  conforming, then MISMATCH: the consumer is told, and the gateway is not");
  }

  step("the key exchange: hybrid only, through the real gateway, with another TLS implementation (Node.js, OpenSSL)");
  {
    // A tunnel through the gateway, then TLS with one group offered. The certificate is not checked here: the question is the group.
    const handshake = (group) => new Promise((resolve) => {
      const s = net.connect(PORT, "127.0.0.1", () => s.write(`CONNECT ${serverName("provider", executor)}:443 HTTP/1.1\r\nProxy-Authorization: Bearer ${access}\r\n\r\n`));
      s.once("data", (d) => {
        if (!/^HTTP\/1\.1 200/.test(d.toString())) return resolve({ ok: false, why: d.toString().split("\r\n")[0] });
        const t = tls.connect({ socket: s, servername: serverName("provider", executor), rejectUnauthorized: false, minVersion: "TLSv1.3", ecdhCurve: group }, () => { resolve({ ok: true }); t.destroy(); });
        t.on("error", (e) => resolve({ ok: false, why: e.code ?? e.message }));
      });
      s.on("error", (e) => resolve({ ok: false, why: e.code }));
    });
    const hybrid = await handshake("X25519MLKEM768");
    assert.equal(hybrid.ok, true, `a hybrid client was refused: ${hybrid.why}`);
    for (const group of ["X25519", "P-256", "X25519:P-256:P-384"]) {
      const classical = await handshake(group);
      assert.equal(classical.ok, false, `a classical client got through with ${group}`);
      console.log(`  ${group}: refused (${classical.why})`);
    }
    // The service checks the group of every connection before it reads a byte, and says so only when it is not the hybrid one.
    const said = execFileSync("journalctl", ["--no-pager", "-o", "cat", "-t", "mbongo-provider", "--since", "-30min"], { encoding: "utf8" });
    assert.doesNotMatch(said, /without the hybrid group/);
    console.log("  X25519MLKEM768: accepted");
  }

  step("a gateway that lies: the consumer sends nothing");
  {
    const tasks = async () => { await new Promise((r) => setTimeout(r, 3000)); return status().tasks.length; }, before = await tasks();
    const swap = (from, to) => (d, way) => (way === "down" && d.includes("encryption-identity-v1") ? Buffer.from(d.toString("latin1").replace(from, to), "latin1") : null);
    const cases = {
      "the certificate is changed": [swap(/(trust_anchor\\":\\"[0-9a-f]{80})(.)/, (_, a, b) => a + (b === "0" ? "1" : "0")), /PRIVATE_IDENTITY_BAD_SIGNATURE/],
      "the signature is changed": [swap(/("signature":")(.)/, (_, a, b) => a + (b === "0" ? "1" : "0")), /PRIVATE_IDENTITY_BAD_SIGNATURE/],
      "the tunnel carries other bytes": [(d, way, c) => { if (way !== "down" || !c.tunnel || c.changed || d.length < 600) return null; c.changed = true; const x = Buffer.from(d); x[300] ^= 1; return x; }, /cannot be reached/],
    };
    for (const [name, [how, expected]] of Object.entries(cases)) {
      change = how;
      const r = await run(["ask"], question(newMark()));
      change = null;
      assert.deepEqual([r.status, r.out], [1, ""], `${name}: ${r.err}`);
      assert.match(r.err, expected, name);
      assert.doesNotMatch(r.err, /answer|receipt/i, name);
      console.log(`  ${name}: ${r.err.trim().split("\n").pop()}`);
    }
    // The gateway offers another provider than the one that the consumer pinned, or another verifier.
    json(path.join(mine, "private.json"), { ...trust, executor: "0x" + "ee".repeat(32) });
    const other = await run(["ask"], "hello");
    assert.equal(other.status, 1);
    assert.match(other.err, /PRIVATE_GATEWAY_REFUSED/);
    json(path.join(mine, "private.json"), { ...trust, verifier: "0x" + "ee".repeat(32) });
    const unverified = await run(["ask", "--max-tokens", "5"], "What is the capital of Canada? One word.");
    assert.equal(unverified.status, 5, unverified.err);
    assert.match(unverified.err, /UNAVAILABLE \(PRIVATE_GATEWAY_REFUSED\)/);
    json(path.join(mine, "private.json"), trust);
    assert.equal(await tasks(), before + 1, "a refused request left a task");
    console.log("  another provider: refused. Another verifier: the answer stays unverified");
  }

  step("a recorded private question, sent again: the TLS of the connection that carried the job");
  {
    seen = [];
    const tunnels = [];
    change = (d, way, c) => { if (way === "up" && c.tunnel) { if (!c.recorded) { c.recorded = []; tunnels.push(c.recorded); } c.recorded.push(d); } return null; };
    assert.equal((await run(["ask", "--max-tokens", "5"], "What is the capital of Canada? One word.")).status, 0);
    change = null;
    // The job's connection is the one that carried the most: the job, its input, its tracking and its result.
    const recorded = tunnels.map((t) => Buffer.concat(t)).sort((a, b) => b.length - a.length)[0];
    await new Promise((r) => setTimeout(r, 3000));
    const before = status().tasks.length;
    assert.ok(recorded.length > 8000, `${recorded.length} bytes`);
    const again = net.connect(8762, "127.0.0.1");
    again.on("error", () => {});
    again.write(recorded.subarray(recorded.indexOf("\r\n\r\n") + 4));
    await new Promise((done) => { again.on("close", done).resume(); setTimeout(() => again.destroy(), 15_000); });
    await new Promise((r) => setTimeout(r, 3000));
    assert.equal(status().tasks.length, before);
    console.log(`  ${recorded.length} bytes replayed to the provider: no task, no answer`);
  }
  for (const f of readdirSync(gatewayDir, { recursive: true })) if (/json$|key$/.test(f)) assert.deepEqual(holds(readFileSync(path.join(gatewayDir, f)), [mark, task]), [], f);
  assert.deepEqual(holds(readFileSync(at("private-gateway.log")), [mark, task, account.slice(2)]), []);
  recorder.close(); gateway.kill();
  console.log("\nPRIVATE REQUESTS ACCEPTANCE: PASS");
}
