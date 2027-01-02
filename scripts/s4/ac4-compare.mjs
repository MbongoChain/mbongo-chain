#!/usr/bin/env node
// Compares the producer's own blocks (ac4-producer.ps1 Snapshot) with those the
// follower gave during the run (ac4-producer-stopped.mjs).
//   node scripts/s4/ac4-compare.mjs <sdk-dir> <run directory> <snapshot directory>
// Exit 0 only if every height that both hold has the same parent and the same
// transactions, and the refused transfer is in the producer's blocks exactly
// where, and as often as, the follower's run says.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

export async function compare(sdk, runDir, snapshot) {
  const load = (p) => import(pathToFileURL(path.resolve(sdk, p)).href);
  const { MbongoClient } = await load("dist/client.js");
  const { transactionHash } = await load("dist/transaction.js");
  const report = JSON.parse(fs.readFileSync(path.join(runDir, "report.json"), "utf8"));
  const name = ["final.blocks.json", "before-resend.blocks.json"].find((n) => fs.existsSync(path.join(runDir, n)));
  if (!name) throw new Error("the run kept no blocks");
  const follower = JSON.parse(fs.readFileSync(path.join(runDir, name), "utf8"));
  const lines = fs.readFileSync(path.join(snapshot, "blocks.jsonl"), "utf8").trim().split("\n");
  const producer = [];
  for (const [height, line] of lines.entries()) {
    const client = new MbongoClient("http://kept.invalid/rpc", { fetch: async () => ({ ok: true, status: 200, text: async () => line }) });
    const block = await client.getBlockByHeight(height);
    if (Number(block.header.height) !== height) throw new Error(`line ${height} holds block ${block.header.height}`);
    producer.push({ parent: block.header.parent_hash, transactions: block.body.transactions.map((t) => "0x" + Buffer.from(transactionHash(t)).toString("hex")) });
  }
  const shared = Math.min(producer.length, follower.length);
  const different = [];
  for (let h = 0; h < shared; h++) {
    if (producer[h].parent !== follower[h].parent_hash || producer[h].transactions.join() !== follower[h].transactions.join()) different.push(h);
  }
  const places = producer.flatMap((b, height) => b.transactions.flatMap((t, position) => (t === report.refused?.hash ? [{ height, position }] : [])));
  const at = report.resend?.included;
  const expected = at && at.height < producer.length ? [{ height: at.height, position: at.position }] : [];
  const ok = shared > 1 && different.length === 0 && Boolean(report.refused) && JSON.stringify(places) === JSON.stringify(expected);
  return { ok, follower_blocks: follower.length, producer_blocks: producer.length, compared: shared, different, refused_in_producer_blocks: places, expected };
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.argv.length !== 5) {
    console.error("usage: node ac4-compare.mjs <sdk-dir> <run directory> <snapshot directory>");
    process.exit(2);
  }
  const result = await compare(...process.argv.slice(2));
  console.log(JSON.stringify(result, null, 2));
  process.exitCode = result.ok ? 0 : 1;
}
