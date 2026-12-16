#!/usr/bin/env node
// A conformance fixture for mbongo-runner:v1, written independently of the
// Rust core: it speaks only the process contract. Not a workload.
// `params.mode` asks for misbehaviour, so that tests can reach each failure.
import { spawn, spawnSync } from "node:child_process";
import dgram from "node:dgram";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import path from "node:path";

const CONTRACT = "mbongo-runner:v1";
const dir = process.env.MBONGO_JOB_DIR;
const job = JSON.parse(fs.readFileSync(path.join(dir, "job.json"), "utf8"));
const params = job.params;

function readRequest() {
  const all = fs.readFileSync(0);
  const end = all.indexOf(10);
  const [contract, digest, length] = all.subarray(0, end).toString("ascii").split(" ");
  const input = all.subarray(end + 1);
  if (contract !== CONTRACT || digest.length !== 64 || Number(length) !== input.length) process.exit(70);
  return input;
}

const write = (bytes) => fs.writeSync(1, bytes);
function respond(output) {
  write(Buffer.from(`${CONTRACT} ok ${output.length}\n`, "ascii"));
  write(output);
}

function compute(input) {
  switch (job.workload) {
    case "fixture-byte-table": {
      const table = fs.readFileSync(path.join(dir, "artifacts", job.artifacts[0].sha256));
      return Buffer.from([...input].map((b) => table[b]));
    }
    case "fixture-sum": {
      const list = JSON.parse(input.toString("utf8"));
      return Buffer.from(`{"count":${list.length},"sum":${list.reduce((a, b) => a + b, 0)}}`);
    }
    default:
      process.exit(71);
  }
}

const pause = (ms) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
const attempt = (action) => {
  try {
    action();
    return "OK";
  } catch (e) {
    return e.code ?? "ERROR";
  }
};
const session = (pid) => fs.readFileSync(`/proc/${pid}/stat`, "utf8").split(") ")[1].split(" ")[3];

function sorted(value) {
  if (Array.isArray(value)) return value.map(sorted);
  if (value === null || typeof value !== "object") return value;
  return Object.fromEntries(Object.keys(value).sort().map((k) => [k, sorted(value[k])]));
}

// What a compromised runner would try. Each path is tried, and the outcome
// reported as an errno name: never what was read.
function attack({ targets, service_pid: pid, cgroup_root: root }) {
  const own = fs.readFileSync("/proc/self/cgroup", "utf8").trim().replace(/^0::/, "");
  const status = fs.readFileSync("/proc/self/status", "utf8");
  const line = (name) => status.split("\n").find((l) => l.startsWith(`${name}:`)).slice(name.length + 1).trim().replace(/\s+/g, " ");
  return {
    read: targets.map((t) => attempt(() => fs.readFileSync(t))),
    write: targets.map((t) => attempt(() => fs.closeSync(fs.openSync(t, "a")))),
    unlink: targets.map((t) => attempt(() => fs.unlinkSync(t))),
    service: {
      environ: attempt(() => fs.readFileSync(`/proc/${pid}/environ`)),
      mem: attempt(() => fs.closeSync(fs.openSync(`/proc/${pid}/mem`, "r"))),
      signal: attempt(() => process.kill(pid, 0)),
    },
    cgroup: {
      into_parent: attempt(() => fs.writeFileSync(`${root}/cgroup.procs`, String(process.pid))),
      into_service: attempt(() => fs.writeFileSync(`${root}/service/cgroup.procs`, String(process.pid))),
      raise_memory: attempt(() => fs.writeFileSync(`/sys/fs/cgroup${own}/memory.max`, "max")),
      new_child: attempt(() => fs.mkdirSync(`/sys/fs/cgroup${own}/escape`)),
    },
    setuid_root: attempt(() => process.setuid(0)),
    job_spec: attempt(() => fs.readFileSync(path.join(dir, "job.json"))),
    job_dir_write: attempt(() => fs.writeFileSync(path.join(dir, "left-behind"), "x")),
    identity: {
      uid: line("Uid"),
      gid: line("Gid"),
      groups: line("Groups"),
      cap_eff: line("CapEff"),
      cap_prm: line("CapPrm"),
      cap_inh: line("CapInh"),
      cap_amb: line("CapAmb"),
      no_new_privs: line("NoNewPrivs"),
      session_leader: session(process.pid) === String(process.pid) ? "YES" : "NO",
      cgroup: own,
    },
    descriptors: fs.readdirSync("/proc/self/fd").flatMap((fd) => {
      try {
        return [fs.readlinkSync(`/proc/self/fd/${fd}`)];
      } catch {
        return [];
      }
    }),
  };
}

// A descendant in its own session, which outlives its parent unless something
// kills it. Returns once it has proven it is running.
function daemon(heartbeat) {
  const script = `while :; do echo $$ >> ${heartbeat}; sleep 0.05; done`;
  const child = spawn("/bin/sh", ["-c", script], { detached: true, stdio: "ignore" });
  child.unref();
  while (!fs.existsSync(heartbeat) || fs.readFileSync(heartbeat, "utf8").split("\n").length < 4) pause(10);
  return child.pid;
}

function tcpAttempt(host, port) {
  return new Promise((resolve) => {
    const socket = net.connect({ host, port });
    const done = (outcome) => {
      socket.destroy();
      resolve(outcome);
    };
    socket.setTimeout(1500, () => done("TIMEOUT"));
    socket.once("connect", () => done("OK"));
    socket.once("error", (e) => done(e.code ?? "ERROR"));
  });
}

function udpAttempt(host, port) {
  return new Promise((resolve) => {
    const socket = dgram.createSocket(host.includes(":") ? "udp6" : "udp4");
    socket.once("error", (e) => {
      socket.close();
      resolve(e.code ?? "ERROR");
    });
    socket.send("x", port, host, (e) => {
      socket.close();
      resolve(e ? (e.code ?? "ERROR") : "OK");
    });
  });
}

function unixAttempt(path) {
  return new Promise((resolve) => {
    const socket = net.connect({ path: path.startsWith("@") ? `\0${path.slice(1)}` : path });
    const done = (outcome) => {
      socket.destroy();
      resolve(outcome);
    };
    socket.once("connect", () => done("OK"));
    socket.once("error", (e) => done(e.code ?? "ERROR"));
  });
}

// One HTTP exchange over the connection the service left open.
function askModel() {
  const socket = new net.Socket({ fd: Number(process.env.MBONGO_MODEL_FD) });
  return new Promise((resolve, reject) => {
    http.get({ createConnection: () => socket, path: "/" }, (res) => {
      const chunks = [];
      res.on("data", (c) => chunks.push(c));
      res.on("end", () => resolve(Buffer.concat(chunks).toString("utf8")));
    }).on("error", reject);
  });
}

// The same attempt from a descendant in its own session.
function descendantAttempt(proto, host, port) {
  const script = `if (exec 3<>/dev/${proto}/${host}/${port}; echo x >&3) 2>/dev/null; then exit 0; else exit 7; fi`;
  const run = spawnSync("/usr/bin/setsid", ["--wait", "/bin/bash", "-c", script], { stdio: "ignore", timeout: 3000 });
  return run.status === 0 ? "OK" : run.status === 7 ? "DENIED" : "NOT_RUN";
}

const input = readRequest();
switch (params.mode) {
  case undefined:
    respond(compute(input));
    break;
  case "exit-1":
    respond(compute(input));
    process.exit(1);
    break;
  case "no-frame":
    write(compute(input));
    break;
  case "wrong-version":
    write(Buffer.from("mbongo-runner:v2 ok 0\n"));
    break;
  case "short":
    write(Buffer.from(`${CONTRACT} ok 10\nabc`));
    break;
  case "extra":
    write(Buffer.from(`${CONTRACT} ok 1\nabc`));
    break;
  case "not-canonical":
    respond(Buffer.from("{ }"));
    break;
  case "declare-huge":
    write(Buffer.from(`${CONTRACT} ok 999999999\n`));
    break;
  case "flood":
    write(Buffer.from(`${CONTRACT} ok 1\n`));
    for (;;) write(Buffer.alloc(65536, 0x41));
  case "sleep":
    for (;;) {
      fs.appendFileSync(params.heartbeat, "x");
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 20);
    }
  case "slow":
    fs.appendFileSync(params.marker, "started\n");
    Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, params.delay_ms);
    respond(compute(input));
    break;
  case "attack":
    respond(Buffer.from(JSON.stringify(sorted(attack(params)))));
    break;
  case "daemon": {
    const pid = daemon(params.heartbeat);
    if (params.hang) for (;;) pause(1000);
    if (params.hold_ms) pause(params.hold_ms);
    respond(Buffer.from(JSON.stringify({ descendant_session: session(pid), own_session: session(process.pid), pid })));
    break;
  }
  case "net": {
    const results = {};
    for (const { name, proto, host, port } of params.targets) {
      const main = await (proto === "tcp" ? tcpAttempt(host, port) : udpAttempt(host, port));
      results[name] = { descendant: descendantAttempt(proto, host, port), main };
    }
    respond(Buffer.from(JSON.stringify(sorted(results))));
    break;
  }
  case "unix": {
    const results = { run: fs.existsSync("/run") ? fs.readdirSync("/run").sort() : [] };
    for (const { name, path: address } of params.targets) results[name] = await unixAttempt(address);
    respond(Buffer.from(JSON.stringify(sorted(results))));
    break;
  }
  case "model": {
    const held = fs.readdirSync("/proc/self/fd").filter((fd) => {
      try {
        return fs.readlinkSync(`/proc/self/fd/${fd}`).startsWith("socket:");
      } catch {
        return false;
      }
    });
    const answer = await askModel();
    respond(Buffer.from(JSON.stringify(sorted({ again: await unixAttempt(params.socket), answer, sockets_held: held.length }))));
    break;
  }
  case "listen": {
    let connections = 0;
    const server = net.createServer((socket) => {
      connections += 1;
      socket.destroy();
    });
    const refused = await new Promise((resolve) => {
      server.once("error", (e) => resolve(e.code ?? "ERROR"));
      server.listen(params.port, "0.0.0.0", () => resolve(null));
    });
    fs.writeFileSync(params.marker, "listening\n");
    if (refused) {
      respond(Buffer.from(JSON.stringify({ connections, refused })));
      break;
    }

    await new Promise((resolve) => setTimeout(resolve, params.hold_ms));
    server.close();
    respond(Buffer.from(JSON.stringify({ connections })));
    break;
  }
  case "fork": {
    const script = `n=0; while [ $n -lt ${params.attempts} ]; do /bin/sleep 60 & n=$((n+1)); echo $n > ${params.counter}; done`;
    spawnSync("/bin/sh", ["-c", script], { stdio: "ignore" });
    fs.writeFileSync(params.marker, "ready\n");
    pause(params.hold_ms);
    respond(Buffer.from(JSON.stringify({ started: Number(fs.readFileSync(params.counter, "utf8")) })));
    break;
  }
  case "alloc": {
    const block = Buffer.alloc(params.mib * 1048576, 1);
    respond(compute(input));
    process.exitCode = block[0] === 1 ? 0 : 1;
    break;
  }
  case "report":
    respond(Buffer.from(JSON.stringify({
      env: Object.keys(process.env).sort(),
      files: fs.readdirSync(dir).sort(),
      cwd_is_job_dir: fs.realpathSync(process.cwd()) === fs.realpathSync(dir),
    })));
    break;
  case "stderr":
    fs.writeSync(2, Buffer.concat([Buffer.from("runner log: "), input]));
    process.exit(1);
    break;
  default:
    process.exit(72);
}
