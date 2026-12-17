// What this computer has, and how busy it is: read from the system, on Linux or Windows, with no dependency.
// Run by hand, it prints the claims a provider declares. console.mjs uses it for its live figures.
//
// usage: node host.mjs <a directory on the disk that holds the models> [file to write]
//
// It describes a GPU without using one. These figures are the operator's word: `CLAIM` in provider-policy-v1.
import { execFile } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import { pathToFileURL } from "node:url";
import { promisify } from "node:util";

const run = promisify(execFile);
const read = (file) => { try { return fs.readFileSync(file, "utf8").trim(); } catch { return null; } };
const MIB = 1024 * 1024;

/** Free memory. Linux's own estimate counts what it can take back from its caches. */
export function availableMemory() {
  const kib = /^MemAvailable:\s+(\d+)/m.exec(read("/proc/meminfo") ?? "")?.[1];
  return kib ? Number(kib) * 1024 : os.freemem();
}

/** Graphics processors with memory of their own, as their driver describes them. */
export async function gpus() {
  for (const tool of ["nvidia-smi", "/usr/lib/wsl/lib/nvidia-smi"]) {
    try {
      const { stdout } = await run(tool, ["--query-gpu=name,memory.total,memory.free,utilization.gpu", "--format=csv,noheader,nounits"], { timeout: 10_000, windowsHide: true });
      const found = stdout.trim().split(/\r?\n/).filter(Boolean).slice(0, 8).map((line) => {
        const [name, total, free, busy] = line.split(",").map((part) => part.trim());
        return { name, memory_bytes: Number(total) * MIB || 0, available_memory_bytes: Number(free) * MIB || 0, busy_percent: Number.isNaN(Number(busy)) ? null : Number(busy) };
      });
      if (found.length) return found;
    } catch { /* not there, or no GPU */ }
  }
  // The amdgpu driver says the same in files.
  let cards = [];
  try { cards = fs.readdirSync("/sys/class/drm").filter((name) => /^card\d+$/.test(name)); } catch { /* not Linux */ }
  return cards.flatMap((card) => {
    const at = (name) => read(`/sys/class/drm/${card}/device/${name}`);
    const total = Number(at("mem_info_vram_total"));
    if (!total) return [];
    return [{ name: at("product_name") || `AMD ${at("device") ?? ""}`.trim(), memory_bytes: total, available_memory_bytes: total - Number(at("mem_info_vram_used") ?? 0), busy_percent: Number(at("gpu_busy_percent") ?? 0) }];
  });
}

function physicalCores() {
  const text = read("/proc/cpuinfo");
  if (!text) return null;
  const field = (cpu, name) => new RegExp(`^${name}\\s*:\\s*(\\d+)`, "m").exec(cpu)?.[1];
  const cores = new Set(text.split("\n\n").map((cpu) => `${field(cpu, "physical id")}:${field(cpu, "core id")}`));
  cores.delete("undefined:undefined");
  return cores.size || null;
}

/** The disk under a directory. WSL's is a file that grows on a Windows disk: what is free there is what counts. */
function disk(directory) {
  const of = (path) => { const d = fs.statfsSync(path); return { size: d.blocks * d.bsize, free: d.bavail * d.bsize }; };
  const here = of(directory);
  if (!/microsoft/i.test(os.release())) return here;
  try { const windows = of("/mnt/c"); return windows.free < here.free ? windows : here; } catch { return here; }
}

/** Everything about this computer, as numbers. `directory` is on the disk that counts. */
export async function measure(directory) {
  const storage = disk(directory);
  return {
    measured_at: Math.floor(Date.now() / 1000),
    system: `${os.type()} ${os.release()} ${os.arch()}`,
    cpu: os.cpus()[0]?.model.trim() ?? "unknown",
    physical_cores: physicalCores(),
    logical_cores: os.cpus().length,
    memory_bytes: os.totalmem(),
    available_memory_bytes: availableMemory(),
    storage_bytes: storage.size,
    storage_available_bytes: storage.free,
    gpus: await gpus(),
  };
}

/** The same, under the keys of provider-policy-v1, and x.mbongo.* where it has none. */
export function claims(m) {
  const sum = (key) => m.gpus.reduce((total, gpu) => total + gpu[key], 0);
  return {
    "hardware.memory_bytes": m.memory_bytes,
    "hardware.available_memory_bytes": m.available_memory_bytes,
    "x.mbongo.cpu": m.cpu,
    ...(m.physical_cores && { "x.mbongo.physical_cores": m.physical_cores }),
    "x.mbongo.logical_cores": m.logical_cores,
    "x.mbongo.system": m.system,
    "x.mbongo.storage_available_bytes": m.storage_available_bytes,
    "x.mbongo.gpu": m.gpus.length ? m.gpus.map((gpu) => gpu.name).join(", ") : "none",
    "x.mbongo.gpu_memory_bytes": sum("memory_bytes"),
    "x.mbongo.gpu_available_memory_bytes": sum("available_memory_bytes"),
    "x.mbongo.gpu_used": "NO", // this version runs models on the processor
    "x.mbongo.hardware_measured_at": m.measured_at,
  };
}

/** Writes a claims file. The provider never reads half of one. */
export function writeClaims(file, values) {
  fs.writeFileSync(`${file}.next`, JSON.stringify({ claims: values }, null, 2) + "\n", { mode: 0o640 });
  fs.renameSync(`${file}.next`, file);
}

if (process.argv[1] && import.meta.url === pathToFileURL(fs.realpathSync(process.argv[1])).href) {
  const [directory, file] = process.argv.slice(2);
  const values = claims(await measure(directory));
  if (file) writeClaims(file, values);
  console.log(JSON.stringify({ evidence: "CLAIM", claims: values }, null, 2));
}
