// The operator's page: what this provider is doing, and what this computer has. Loopback only, and read-only: it can
// change nothing. The provider writes its state to a file, so this process holds no key and has no way in.
//
// usage: node console.mjs <configuration file>
// { "port", "key_file", "status_file", "host_file", "calibration_file"?, "explorer_url"?, "cgroups"?: {"model": dir, "provider": dir} }
import { createHash, timingSafeEqual } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { claims, measure, writeClaims } from "../host.mjs";

const SAMPLE_MS = 5000;
const SAMPLES = 120; // ten minutes
const STALE_SECONDS = 15; // the provider writes every two seconds, whatever it does
const SECURITY = {
  "cache-control": "no-store",
  "content-security-policy": "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
  "cross-origin-opener-policy": "same-origin",
  "cross-origin-resource-policy": "same-origin",
  "referrer-policy": "no-referrer",
  "x-content-type-options": "nosniff",
};
const digest = (text) => createHash("sha256").update(text).digest();
const json = (file) => { try { return JSON.parse(fs.readFileSync(file, "utf8")); } catch { return null; } };

/** Processor time of everything since the last call, as a percentage of this computer. */
function processorMeter() {
  const total = () => os.cpus().reduce((t, { times }) => {
    const all = times.user + times.nice + times.sys + times.idle + times.irq;
    return { all: t.all + all, idle: t.idle + times.idle };
  }, { all: 0, idle: 0 });
  let last = total();
  return () => {
    const now = total();
    const all = now.all - last.all, idle = now.idle - last.idle;
    last = now;
    return all > 0 ? Math.round((1 - idle / all) * 1000) / 10 : null;
  };
}

/** What the system counted for one service: processor use since the last call, in cores, and memory now. */
function groupMeter(dir) {
  let last = null;
  return () => {
    try {
      const read = (name) => fs.readFileSync(path.join(dir, name), "utf8");
      const usec = Number(/^usage_usec (\d+)/m.exec(read("cpu.stat"))[1]), at = performance.now();
      const cores = last && usec >= last.usec ? Math.round((usec - last.usec) / (at - last.at) / 10) / 100 : null;
      last = { usec, at };
      const most = read("memory.max").trim();
      return { cores, memory_bytes: Number(read("memory.current")), memory_limit_bytes: most === "max" ? null : Number(most) };
    } catch {
      last = null;
      return null; // the service is stopped, or this system does not count
    }
  };
}

export function createConsole(config, { sampleMs = SAMPLE_MS } = {}) {
  const key = digest(fs.readFileSync(config.key_file, "utf8").trim());
  const hosts = [`127.0.0.1:${config.port}`, `localhost:${config.port}`];
  const page = Object.fromEntries([["/", "index.html", "text/html"], ["/app.js", "app.js", "text/javascript"], ["/style.css", "style.css", "text/css"]]
    .map(([route, name, type]) => [route, { type: `${type}; charset=utf-8`, body: fs.readFileSync(new URL(name, import.meta.url)) }]));

  const processor = processorMeter();
  const groups = Object.entries(config.cgroups ?? {}).map(([name, dir]) => [name, groupMeter(dir)]);
  const samples = [];
  let computer = null, parts = {}, written = 0, measuring = false;
  async function sample() {
    if (measuring) return;
    measuring = true;
    try {
      computer = await measure(path.dirname(config.host_file));
      parts = Object.fromEntries(groups.map(([name, meter]) => [name, meter()]));
      samples.push({ at: Date.now(), cpu_percent: processor(), memory_used_bytes: computer.memory_bytes - computer.available_memory_bytes });
      if (samples.length > SAMPLES) samples.shift();
      if (Date.now() - written > 60_000) {
        writeClaims(config.host_file, claims(computer)); // what the provider's declaration says of this computer
        written = Date.now();
      }
    } catch (error) {
      console.error(`console: ${error.code ?? error.name}`);
    } finally { measuring = false; }
  }
  const first = sample();
  const timer = setInterval(sample, sampleMs);

  function state() {
    const report = json(config.status_file);
    const provider = report?.schema === "provider-status-v1" ? report : null;
    const now = Math.floor(Date.now() / 1000);
    return {
      now,
      running: provider !== null && now - provider.written_at <= STALE_SECONDS,
      provider,
      computer,
      parts,
      samples,
      calibration: (config.calibration_file && json(config.calibration_file)?.claims) ?? null,
      explorer_url: config.explorer_url ?? null,
    };
  }

  const server = http.createServer(async (req, res) => {
    const answer = (status, type, body) => { res.writeHead(status, { ...SECURITY, "content-type": type }); res.end(body); };
    const refuse = (status, error) => answer(status, "application/json", JSON.stringify({ error }));
    const { host, origin, authorization } = req.headers;
    if (!hosts.includes(host) || (origin !== undefined && !hosts.some((h) => origin === `http://${h}`))) return refuse(403, "forbidden");
    if (req.method !== "GET") return refuse(405, "read_only");
    if (page[req.url]) return answer(200, page[req.url].type, page[req.url].body);
    const given = /^Bearer (\S+)$/.exec(authorization ?? "")?.[1] ?? "";
    if (!timingSafeEqual(digest(given), key)) return refuse(401, "unauthorized");
    if (req.url !== "/state") return refuse(404, "not_found");
    await first;
    answer(200, "application/json", JSON.stringify(state()));
  });
  server.maxConnections = 16;
  server.on("close", () => clearInterval(timer));
  return server;
}

if (process.argv[1]?.endsWith("console.mjs")) {
  const config = json(process.argv[2]);
  if (!config) { console.error("usage: node console.mjs <configuration file>"); process.exit(2); }
  const server = createConsole(config);
  server.on("error", (error) => { console.error(`console: ${error.code}`); process.exit(1); });
  server.listen(config.port, "127.0.0.1", () => console.log(`Mbongo provider console: http://127.0.0.1:${config.port}`));
}
