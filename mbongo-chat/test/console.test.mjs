// The operator's page: who can read it, and what it shows when there is nothing to show.
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { createConsole } from "../../scripts/provider/console/console.mjs";

test("the console is read-only, needs its key, and shows measured figures", async (t) => {
  const dir = mkdtempSync(path.join(os.tmpdir(), "mbongo-console-test-"));
  const at = (name) => path.join(dir, name);
  writeFileSync(at("key"), "secret\n");
  const port = await new Promise((r) => { const s = http.createServer().listen(0, "127.0.0.1", () => { const p = s.address().port; s.close(() => r(p)); }); });
  const server = createConsole({ port, key_file: at("key"), status_file: at("status.json"), host_file: at("host.json"), cgroups: { model: at("none") } }, { sampleMs: 100 });
  await new Promise((r) => server.listen(port, "127.0.0.1", r));
  t.after(() => { server.close(); server.closeAllConnections(); });
  const get = (route, { method = "GET", headers = {}, key = "secret" } = {}) => new Promise((resolve, reject) => {
    http.request({ host: "127.0.0.1", port, path: route, method, agent: false, headers: { ...(key && { authorization: `Bearer ${key}` }), ...headers } }, (res) => {
      let text = "";
      res.on("data", (d) => (text += d));
      res.on("end", () => resolve({ status: res.statusCode, text }));
    }).on("error", reject).end();
  });
  assert.equal((await get("/", { key: null })).status, 200);
  for (const key of [null, "wrong"]) assert.equal((await get("/state", { key })).status, 401);
  assert.equal((await get("/state", { method: "POST" })).status, 405);
  assert.equal((await get("/state", { headers: { host: "evil.example" } })).status, 403);
  assert.equal((await get("/state", { headers: { origin: "https://evil.example" } })).status, 403);

  const state = async () => JSON.parse((await get("/state")).text);
  let s = await state();
  assert.deepEqual([s.running, s.provider, s.calibration, s.parts.model], [false, null, null, null], "nothing is made up");
  assert.equal(s.computer.memory_bytes, os.totalmem());
  while ((s = await state()).samples.length < 3) await new Promise((r) => setTimeout(r, 50));
  assert.ok(s.samples.at(-1).cpu_percent >= 0 && s.samples.at(-1).cpu_percent <= 100);

  // What it writes for the declaration is what it measured.
  assert.equal(JSON.parse(readFileSync(at("host.json"), "utf8")).claims["hardware.memory_bytes"], os.totalmem());

  const report = (written_at) => writeFileSync(at("status.json"), JSON.stringify({ schema: "provider-status-v1", written_at, state: "READY" }));
  const now = Math.floor(Date.now() / 1000);
  report(now);
  assert.equal((await state()).running, true);
  report(now - 60);
  assert.equal((await state()).running, false, "an old report is not a running provider");
});
