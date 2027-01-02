#!/usr/bin/env node
// S4, AC4 between two machines: a transfer given to a follower whose producer
// is stopped is refused, and never turns up in a block by itself.
//
// Runs on the follower's machine, against its loopback RPC and REST. It starts
// and stops NO node: it tells the operator when to stop and restart the
// producer, and goes on only once it has observed it. The result before the
// resend is written first, and the resend waits for a file named RESEND in the
// output directory: whoever reads that result creates it.
//
//   node scripts/s4/ac4-producer-stopped.mjs \
//     --sdk sdk/typescript --out <new directory> \
//     --rpc http://127.0.0.1:19944/rpc --rest http://127.0.0.1:18080 \
//     --producer-host <address> --forward-port 19955 --p2p-port 31333 \
//     --node-binary <file> --node-sha256 <64 hex> --source-commit <40 hex> \
//     [--block-time 5] [--data-dir <follower data>] [--log <follower log>]
//
// Only the built-in dev network is accepted, with its public test key. Any
// other chain id stops the script before it sends anything.
//
// Verdict and exit status:
//   PASS 0          every check held
//   FAIL 1          the node did something AC4 forbids, or did not recover
//   INCONCLUSIVE 3  the scenario was not the one meant, `outcome_unknown` included
//   (usage error 2)
import { createHash } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const SEED = Buffer.alloc(32, 0xaa); // TEST KEY, public: the dev identity of the repository's tests
const RECEIVER = "0x" + "5e".repeat(32);
const CONTROL_AMOUNT = 101n;
const REFUSED_AMOUNT = 103n;
const OBSERVED = [
  "the refused transfer is in no block before the resend",
  "the accounts did not move",
  "the follower counted no new forward, and holds nothing pending",
  "the follower's queue never held it, at any reading",
];
const EXIT = { PASS: 0, FAIL: 1, INCONCLUSIVE: 3 };
/** The kinds after which nobody knows whether the producer has the transaction. */
const UNKNOWN_KINDS = ["outcome_unknown", "bad_response"];

export const DEFAULTS = {
  blockTime: 5,
  pollMs: 500,
  probeMs: 2500,
  // Past the 30 s for which a follower keeps an idle connection to the producer.
  idleMs: 35_000,
  // Blocks that must each be seen arriving after the restart, before the resend.
  absenceBlocks: 10,
  // Blocks after the final inclusion, in which a second one would show.
  afterBlocks: 5,
  inclusionMs: 120_000,
  operatorMs: 30 * 60_000,
};

class Verdict extends Error {
  constructor(verdict, reason) {
    super(reason);
    this.verdict = verdict;
  }
}
const inconclusive = (why) => new Verdict("INCONCLUSIVE", why);
const failed = (why) => new Verdict("FAIL", why);

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");
const hex = (bytes) => Buffer.from(bytes).toString("hex");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const bare = (h) => String(h).replace(/^0x/, "").toLowerCase();

function loopback(name, text) {
  const url = new URL(text);
  if (url.protocol !== "http:" || !["127.0.0.1", "[::1]", "localhost"].includes(url.hostname)) {
    throw new Error(`${name} must be http on loopback: ${text}`);
  }
  return url;
}

/** One HTTP exchange, with the bytes as they were. Rejects if nothing answered. */
function exchange(url, method, body) {
  return new Promise((resolve, reject) => {
    const headers = body ? { "Content-Type": "application/json", "Content-Length": body.length } : {};
    const request = http.request(url, { method, headers, agent: false, timeout: 30_000 }, (response) => {
      const chunks = [];
      response.on("data", (c) => chunks.push(c));
      response.on("error", reject);
      response.on("end", () =>
        resolve({
          http_version: response.httpVersion,
          status: response.statusCode,
          status_message: response.statusMessage,
          raw_headers: response.rawHeaders,
          body: Buffer.concat(chunks),
        }),
      );
    });
    request.on("timeout", () => request.destroy(new Error("no answer within 30 s")));
    request.on("error", reject);
    request.end(body);
  });
}

/** Whether a TCP connection to `host:port` opens, and why not. */
function probe(host, port, ms) {
  return new Promise((resolve) => {
    const socket = net.connect({ host, port });
    const end = (open, why) => {
      socket.destroy();
      resolve({ port, open, why });
    };
    socket.setTimeout(ms, () => end(false, "timeout"));
    socket.on("connect", () => end(true, null));
    socket.on("error", (e) => end(false, e.code ?? String(e)));
  });
}

/** Files under `target` whose bytes hold `needle`. A file that cannot be read is named, not skipped in silence. */
export function filesHolding(target, needle) {
  const result = { read: 0, holding: [], unreadable: [] };
  const visit = (file) => {
    let stat;
    try {
      stat = fs.statSync(file);
      if (stat.isDirectory()) return fs.readdirSync(file).forEach((f) => visit(path.join(file, f)));
      if (fs.readFileSync(file).includes(needle)) result.holding.push(file);
      result.read++;
    } catch (e) {
      result.unreadable.push(`${file}: ${e.code ?? e}`);
    }
    return undefined;
  };
  visit(target);
  return result;
}

export async function run(config, { operator, say = console.log }) {
  const c = { ...DEFAULTS, ...config };
  const rpc = loopback("--rpc", c.rpc);
  const rest = loopback("--rest", c.rest);
  fs.mkdirSync(c.out); // refuses a directory that exists: evidence is never overwritten

  const load = (p) => import(pathToFileURL(path.resolve(c.sdk, p)).href);
  const { ed25519 } = await load("node_modules/@noble/curves/ed25519.js");
  const { encodeTransaction, transactionHash } = await load("dist/transaction.js");
  const { transactionSigningPayload } = await load("dist/signing.js");
  const { MbongoClient } = await load("dist/client.js");
  // What the network must be: from the repository's vectors, not from the node.
  const dev = JSON.parse(
    fs.readFileSync(path.join(ROOT, "test-vectors", "rpc", "chain-info-rpc-v1.json"), "utf8"),
  ).chains.dev.result;

  const save = (name, bytes) => fs.writeFileSync(path.join(c.out, name), bytes, { flag: "wx" });
  const event = (what, detail = {}) => {
    const line = JSON.stringify({ at: new Date().toISOString(), what, ...detail }, (_, v) =>
      typeof v === "bigint" ? v.toString() : v,
    );
    fs.appendFileSync(path.join(c.out, "events.jsonl"), line + "\n");
    say(line);
  };
  const plain = (_, v) => (typeof v === "bigint" ? v.toString() : v);
  const report = { schema: "mbongo-s4-ac4-producer-stopped:v1", verdict: null, reason: null, checks: [] };
  const check = (name, ok, detail, otherwise = failed) => {
    report.checks.push({ name, ok, detail });
    event("check", { name, ok, detail });
    if (!ok) throw otherwise(`${name}: ${JSON.stringify(detail, (_, v) => (typeof v === "bigint" ? v.toString() : v))}`);
  };

  const client = new MbongoClient(rpc.href);
  const get = async (p) => {
    const r = await exchange(new URL(p, rest), "GET");
    return { code: r.status, body: JSON.parse(r.body.toString("utf8")) };
  };
  const status = async () => (await get("/status")).body;
  const account = async (address) => {
    const r = await get(`/accounts/${address}`);
    if (r.code === 404) return { balance: 0n, nonce: 0 };
    if (r.code !== 200) throw inconclusive(`/accounts answered ${r.code}`);
    return { balance: BigInt(r.body.balance), nonce: r.body.nonce };
  };
  const ports = () => Promise.all([c.forwardPort, c.p2pPort].map((p) => probe(c.producerHost, p, c.probeMs)));
  const until = async (ms, why, test) => {
    const end = Date.now() + ms;
    for (;;) {
      const found = await test();
      if (found) return found;
      if (Date.now() > end) throw inconclusive(`timed out: ${why}`);
      await sleep(c.pollMs);
    }
  };

  const sender = "0x" + hex(ed25519.getPublicKey(SEED));
  const accounts = async () => ({ sender: await account(sender), receiver: await account(RECEIVER) });

  /** Signs a transfer, and keeps its exact request before anything is sent. */
  const prepare = async (name, amount, nonce) => {
    const tx = {
      tx_type: "Transfer",
      sender,
      receiver: RECEIVER,
      amount,
      nonce: BigInt(nonce),
      payload: "None",
      signature: "0x" + "00".repeat(64),
    };
    const unsigned = encodeTransaction(tx);
    const fields = unsigned.slice(0, unsigned.length - 64);
    const signature = ed25519.sign(transactionSigningPayload(fields, Buffer.from(bare(dev.chain_id), "hex")), SEED);
    tx.signature = "0x" + hex(signature);
    // The SDK's own request body, taken instead of sent.
    let body;
    const stop = new Error("captured");
    await new MbongoClient(rpc.href, {
      fetch: async (_, init) => {
        body = Buffer.from(init.body, "utf8");
        throw stop;
      },
    })
      .submitTransaction(tx)
      .catch(() => {});
    if (!body) throw new Error("the SDK built no request");
    const scale = Buffer.from(encodeTransaction(tx));
    const made = { name, hash: "0x" + hex(transactionHash(tx)), nonce: Number(nonce), amount, signature };
    save(`${name}.request.json`, body);
    save(`${name}.transaction.scale.hex`, hex(scale) + "\n");
    made.request_sha256 = sha256(body);
    made.scale_sha256 = sha256(scale);
    event("transaction prepared", { name, hash: made.hash, nonce: made.nonce, amount, request_bytes: body.length, request_sha256: made.request_sha256, scale_bytes: scale.length, scale_sha256: made.scale_sha256 });
    return made;
  };

  /** Sends the kept bytes of `tx`, and keeps the whole answer as `<attempt>.response.*`. */
  const submit = async (tx, attempt) => {
    const body = fs.readFileSync(path.join(c.out, `${tx.name}.request.json`));
    if (sha256(body) !== tx.request_sha256) throw inconclusive("the kept request changed on disk");
    const sent = Date.now();
    let r;
    try {
      r = await exchange(rpc, "POST", body);
    } catch (e) {
      event("no HTTP answer", { attempt, error: String(e) });
      throw inconclusive(`the follower itself gave no HTTP answer: ${e}`);
    }
    const answer = { attempt, sent_at: new Date(sent).toISOString(), elapsed_ms: Date.now() - sent, request_sha256: sha256(body) };
    Object.assign(answer, { ...r, body: undefined, body_utf8: r.body.toString("utf8"), body_sha256: sha256(r.body) });
    save(`${attempt}.response.body`, r.body);
    save(`${attempt}.response.json`, JSON.stringify(answer, null, 2) + "\n");
    event("submission answered", answer);
    let json = null;
    try {
      json = JSON.parse(answer.body_utf8);
    } catch {
      /* kept as it is: neither a hash nor a kind */
    }
    return { at: Date.now(), hash: json?.result ?? null, kind: json?.error?.data?.kind ?? null, answer };
  };

  // What the node says of its own mempool, which it searches by hash before
  // anything else: `pending` is "in this node's mempool".
  const readings = [];
  const queue = async (tx, moment) => {
    const [known, now] = [await get(`/transactions/${tx.hash}/status`), await status()];
    readings.push({ at: new Date().toISOString(), moment, status: known.body.status, reason: known.body.reason, pending: now.mempool.pending, evictions: now.evictions });
    return now;
  };

  const included = async (tx) => {
    const found = await until(c.inclusionMs, `${tx.name} is not in a block`, async () => {
      const at = await client.getTransactionLocation(tx.hash);
      return at.status === "INCLUDED" ? at : null;
    }).catch((e) => {
      throw e instanceof Verdict ? failed(e.message) : e;
    });
    return { height: Number(found.block_height), position: Number(found.position), block_hash: found.block_hash };
  };

  /** Every block `0..=tip` the follower holds: parents, and every transaction hash, computed here. */
  const scan = async (tip, name) => {
    const blocks = [];
    for (let h = 0; h <= tip; h++) {
      const b = await client.getBlockByHeight(h);
      if (Number(b.header.height) !== h) throw inconclusive(`asked for block ${h}, got ${b.header.height}`);
      blocks.push({ height: h, parent_hash: b.header.parent_hash, transactions: b.body.transactions.map((t) => "0x" + hex(transactionHash(t))) });
    }
    if (blocks.length !== tip + 1) throw inconclusive(`read ${blocks.length} blocks, expected ${tip + 1}`);
    save(`${name}.blocks.json`, JSON.stringify(blocks, null, 1) + "\n");
    return blocks;
  };
  const places = (blocks, hash) =>
    blocks.flatMap((b) => b.transactions.flatMap((t, position) => (bare(t) === bare(hash) ? [{ height: b.height, position }] : [])));
  const disk = (tx) => {
    const out = {};
    for (const [name, target] of [["data_dir", c.dataDir], ["log", c.log]]) {
      if (!target) continue;
      const raw = filesHolding(target, Buffer.from(tx.signature));
      const text = filesHolding(target, Buffer.from(hex(tx.signature)));
      out[name] = { files_read: raw.read, holding: [...new Set([...raw.holding, ...text.holding])].length, unreadable: raw.unreadable.length };
    }
    return out;
  };

  try {
    // ── 0. The scenario is the one meant ────────────────────────────────
    const binary = sha256(fs.readFileSync(c.nodeBinary));
    Object.assign(report, {
      source_commit: c.sourceCommit,
      node_sha256: binary,
      script_sha256: sha256(fs.readFileSync(fileURLToPath(import.meta.url))),
      runtime: `node ${process.version} ${process.platform} ${process.arch}`,
    });
    event("start", { source_commit: c.sourceCommit, node_sha256: binary, script_sha256: report.script_sha256 });
    check("the follower's binary is the expected one", binary === c.nodeSha256.toLowerCase(), { binary }, inconclusive);
    const info = await client.getChainInfo();
    check("the network is the built-in dev network", JSON.stringify([info.chain_id, info.genesis_hash, info.authorities]) === JSON.stringify([dev.chain_id, dev.genesis_hash, dev.authorities]), info, inconclusive);
    const first = await status();
    check("the node is a follower, connected, with a route", first.role === "follower" && first.accepts_transactions === true && first.peers >= 1 && first.mempool.pending === 0, first, inconclusive);
    const opened = await ports();
    check("both ports of the producer answer this machine", opened.every((p) => p.open), opened, inconclusive);

    // ── 1. Positive control ─────────────────────────────────────────────
    const before = await accounts();
    event("accounts before", before);
    const control = await prepare("control", CONTROL_AMOUNT, before.sender.nonce);
    const admitted = await submit(control, "control");
    check("positive control: admitted, with the hash computed here", admitted.hash === control.hash, { hash: admitted.hash, kind: admitted.kind }, inconclusive);
    const controlAt = await included(control);
    await until(c.inclusionMs, "no block after the control", async () => (await status()).height > controlAt.height);
    const afterControl = await accounts();
    check("positive control: included, and it took effect", afterControl.sender.nonce === before.sender.nonce + 1 && afterControl.receiver.balance === before.receiver.balance + CONTROL_AMOUNT, { controlAt, afterControl }, inconclusive);
    report.control = { ...control, signature: undefined, included: controlAt };
    const controlDisk = disk(control);

    // ── 2. The producer is stopped ──────────────────────────────────────
    await operator("STOP", "Stop the producer now, and leave it stopped.");
    await until(c.operatorMs, "the producer was not seen to stop", async () => (await ports()).every((p) => !p.open) && (await status()).peers === 0);
    const quietFrom = Date.now();
    let down = await status();
    event("producer seen stopped", { ports: await ports(), status: down });
    // No block for three block times, and no connection left from the control.
    await until(c.operatorMs, "the chain did not stay still", async () => {
      const now = await status();
      if (now.height !== down.height || now.peers !== 0) throw inconclusive(`the follower is not cut off: ${JSON.stringify(now)}`);
      down = now;
      return Date.now() - quietFrom >= 3000 * c.blockTime && Date.now() - admitted.at >= c.idleMs;
    });

    // ── 3. The refusal ──────────────────────────────────────────────────
    const tx = await prepare("refused", REFUSED_AMOUNT, afterControl.sender.nonce);
    report.refused = { ...tx, signature: undefined };
    await queue(tx, "before the submission");
    const closed = await ports();
    check("the producer is unreachable just before the submission", closed.every((p) => !p.open), closed, inconclusive);
    const refusal = await submit(tx, "refused");
    await queue(tx, "just after the answer");
    const still = { ports: await ports(), status: await status() };
    event("just after the submission", still);
    report.refused.answer = { hash: refusal.hash, kind: refusal.kind, http_status: refusal.answer.status, elapsed_ms: refusal.answer.elapsed_ms, body: refusal.answer.body_utf8 };
    check("the producer stayed unreachable during the submission", still.ports.every((p) => !p.open) && still.status.peers === 0 && still.status.height === down.height, still, inconclusive);
    if (UNKNOWN_KINDS.includes(refusal.kind)) throw inconclusive(`the follower answered ${refusal.kind}: it does not know whether the producer has the transfer`);
    check("refused explicitly, as not_delivered", refusal.hash === null && refusal.kind === "not_delivered", { hash: refusal.hash, kind: refusal.kind });
    const counted = still.status.forwards;
    const known = await get(`/transactions/${tx.hash}/status`);
    event("what the follower says of the refused transfer", known);

    // ── 4. The producer comes back ──────────────────────────────────────
    await operator("RESTART", "Restart the producer now, on the same data directory.");
    await until(c.operatorMs, "the producer was not seen to restart", async () => (await queue(tx, "producer stopped")).peers >= 1 && (await ports()).every((p) => p.open));
    event("producer reachable again", { ports: await ports() });
    const tips = [];
    await until(c.operatorMs, "production did not resume", async () => {
      const now = await queue(tx, "producer back");
      if (now.height > down.height && now.height !== tips.at(-1)?.height) {
        tips.push({ at: new Date().toISOString(), height: now.height, head_hash: now.head_hash, unverified_peer_height: now.unverified_peer_height });
        event("height", tips.at(-1));
      }
      // Each one seen arriving: the follower follows, and is not catching up.
      return tips.length >= c.absenceBlocks;
    });
    report.interval = { stopped_at_height: down.height, stopped_head_hash: down.head_hash, observed_tips: tips, scanned_to: tips.at(-1).height };

    // ── 5. It is in no block of the interval ────────────────────────────
    const quiet = await scan(report.interval.scanned_to, "before-resend");
    await queue(tx, "after the blocks were read");
    save("queue-readings.json", JSON.stringify(readings, null, 1) + "\n");
    const clear = readings.every((r) => r.status !== "pending" && r.pending === 0 && JSON.stringify(r.evictions) === JSON.stringify(readings[0].evictions));
    report.local_queue = { readings: readings.length, from: readings[0].at, to: readings.at(-1).at, statuses: [...new Set(readings.map((r) => r.status))], most_pending: Math.max(...readings.map((r) => r.pending)), evictions: readings.at(-1).evictions, never_held_it: clear };
    const interval = quiet.filter((b) => b.height > down.height);
    check("the interval has the expected number of blocks", interval.length === report.interval.scanned_to - down.height, { blocks: interval.length, from: down.height + 1, to: report.interval.scanned_to }, inconclusive);
    check("the producer continued the same chain", bare(interval[0].parent_hash) === bare(down.head_hash), { parent: interval[0].parent_hash, head_before_the_stop: down.head_hash }, inconclusive);
    check("the control is found once by the same scan", JSON.stringify(places(quiet, control.hash)) === JSON.stringify([{ height: controlAt.height, position: controlAt.position }]), places(quiet, control.hash), inconclusive);
    check("the refused transfer is in no block before the resend", places(quiet, tx.hash).length === 0, { found: places(quiet, tx.hash) });
    const strangers = interval.flatMap((b) => b.transactions);
    check("no other transaction is in the interval", strangers.length === 0, strangers, inconclusive);
    const between = await accounts();
    check("the accounts did not move", between.sender.nonce === afterControl.sender.nonce && between.receiver.balance === afterControl.receiver.balance, between);
    const idle = await status();
    check("the follower counted no new forward, and holds nothing pending", JSON.stringify(idle.forwards) === JSON.stringify(counted) && idle.mempool.pending === 0, { forwards: idle.forwards, pending: idle.mempool.pending });
    check("the follower's queue never held it, at any reading", clear, report.local_queue);
    const where = await client.getTransactionLocation(tx.hash);
    check("the follower has no location for it", where.status === "UNKNOWN", where);
    report.local_traces = {
      note: "Files that hold the transfer's signature, raw or as hex. The control is the positive control of this search: it is meaningful for the data directory only if the control is found there.",
      control: controlDisk,
      refused: disk(tx),
      follower_status_of_refused: known.body,
    };
    event("local traces", report.local_traces);

    // ── 6. Written down first. Then, on the operator's word, the same bytes ─
    save("before-resend.json", JSON.stringify({ written_at: new Date().toISOString(), refused: report.refused, interval: report.interval, retransmissions_found: places(quiet, tx.hash).length, local_queue: report.local_queue, checks: report.checks }, plain, 2) + "\n");
    event("result before the resend written", { file: "before-resend.json", sha256: sha256(fs.readFileSync(path.join(c.out, "before-resend.json"))) });
    await operator("RESEND", `Read before-resend.json. Then create the file ${path.join(c.out, "RESEND")} to send the same bytes again.`);
    const late = await client.getTransactionLocation(tx.hash);
    report.resend_from_height = (await status()).height;
    check("still in no block when the same bytes are sent again", late.status === "UNKNOWN", { location: late, height: report.resend_from_height });
    const again = await submit(tx, "resend");
    check("the same bytes are admitted after the restart", again.hash === tx.hash && again.answer.request_sha256 === refusal.answer.request_sha256, { hash: again.hash, kind: again.kind });
    const at = await included(tx);
    await until(c.inclusionMs, "no block after the inclusion", async () => (await status()).height >= at.height + c.afterBlocks);
    const end = (await status()).height;
    const all = await scan(end, "final");
    report.inclusions_after_resend = places(all, tx.hash).length;
    check("included exactly once, after the resend", JSON.stringify(places(all, tx.hash)) === JSON.stringify([{ height: at.height, position: at.position }]) && at.height > report.resend_from_height, { places: places(all, tx.hash), location: at, scanned_to: end });
    const last = await accounts();
    check("it took effect once", last.sender.nonce === afterControl.sender.nonce + 1 && last.receiver.balance === afterControl.receiver.balance + REFUSED_AMOUNT, last);
    report.resend = { included: at, scanned_to: end, body: again.answer.body_utf8 };
    report.verdict = "PASS";
    report.reason = "every check held";
  } catch (e) {
    report.verdict = e instanceof Verdict ? e.verdict : "INCONCLUSIVE";
    report.reason = e instanceof Verdict ? e.message : `the script or its access to the follower broke: ${e?.stack ?? e}`;
  }
  const interval = report.checks.find((k) => k.name === OBSERVED[0]);
  report.results = {
    rpc_refusal: report.refused?.answer ?? null,
    retransmission_before_resend: interval ? (interval.ok ? "none found" : interval.detail.found) : "not checked",
    inclusions_after_resend: report.inclusions_after_resend ?? "not checked",
    local_queue: report.local_queue
      ? `The follower's own answers, by this transfer's hash: ${report.local_queue.never_held_it ? "never in its mempool" : "SEEN in its mempool, or its counters moved"}, at ${report.local_queue.readings} readings from ${report.local_queue.from} to ${report.local_queue.to}. Between two readings, only the eviction counter speaks. This is the node's statement about its mempool, not a reading of its memory.`
      : "not checked",
  };
  report.claims = {
    observed: OBSERVED.every((name) => report.checks.some((k) => k.name === name && k.ok))
      ? `No retransmission was observed: blocks ${report.interval.stopped_at_height + 1} to ${report.interval.scanned_to}, as the follower holds them, do not have the refused transfer, its forward counters did not move, and the accounts did not change.`
      : "Nothing: the run ended before the interval was checked, or a check failed.",
    not_proven: [
      "That the follower's memory held no copy outside its queue: no tool here reads the process's memory.",
      "That it would never have sent it later than the interval.",
      "That its disk held none: the search reads files as they are, and compressed or split bytes would escape it.",
      "What the producer received: this script runs on the follower's machine. Compare with the snapshot taken on the producer.",
      "Anything about a network cut with the producer running. That is another scenario.",
    ],
    kept_by_design: "The follower keeps the hash of a refused transfer and the class of the refusal, in memory, for /transactions/{hash}/status. That is not the transfer.",
  };
  event("verdict", { verdict: report.verdict, reason: report.reason });
  save("report.json", JSON.stringify(report, (_, v) => (typeof v === "bigint" ? v.toString() : v), 2) + "\n");
  const names = fs.readdirSync(c.out).sort();
  save("SHA256SUMS", names.map((n) => `${sha256(fs.readFileSync(path.join(c.out, n)))}  ${n}\n`).join(""));
  return report;
}

function parse(argv) {
  const names = {
    "--sdk": "sdk", "--out": "out", "--rpc": "rpc", "--rest": "rest", "--producer-host": "producerHost",
    "--forward-port": "forwardPort", "--p2p-port": "p2pPort", "--node-binary": "nodeBinary", "--node-sha256": "nodeSha256",
    "--source-commit": "sourceCommit", "--block-time": "blockTime", "--data-dir": "dataDir", "--log": "log",
  };
  const config = {};
  for (let i = 0; i < argv.length; i += 2) {
    const key = names[argv[i]];
    if (!key || argv[i + 1] === undefined) throw new Error(`unknown or incomplete flag ${argv[i]}`);
    config[key] = ["forwardPort", "p2pPort", "blockTime"].includes(key) ? Number(argv[i + 1]) : argv[i + 1];
  }
  const optional = ["blockTime", "dataDir", "log"];
  const missing = Object.entries(names).filter(([, k]) => !optional.includes(k) && config[k] === undefined).map(([f]) => f);
  if (missing.length) throw new Error(`missing ${missing.join(", ")}`);
  if (!/^[0-9a-f]{64}$/i.test(config.nodeSha256)) throw new Error("--node-sha256 is 64 hex characters");
  if (!/^[0-9a-f]{40}$/.test(config.sourceCommit)) throw new Error("--source-commit is 40 lowercase hex characters");
  return config;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  let config;
  try {
    config = parse(process.argv.slice(2));
  } catch (e) {
    console.error(`usage error: ${e.message}`);
    process.exit(2);
  }
  const operator = async (step, text) => {
    console.log(`\n>>> OPERATOR, ${step}: ${text}\n`);
    const end = Date.now() + DEFAULTS.operatorMs;
    while (step === "RESEND" && !fs.existsSync(path.join(config.out, "RESEND"))) {
      if (Date.now() > end) throw inconclusive("timed out: nobody asked for the resend");
      await sleep(DEFAULTS.pollMs);
    }
  };
  const report = await run(config, { operator });
  console.log(`\nAC4, producer stopped: ${report.verdict}: ${report.reason}`);
  process.exitCode = EXIT[report.verdict];
}
