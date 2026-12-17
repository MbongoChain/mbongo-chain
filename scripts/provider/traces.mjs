// Looks for a question on a whole Linux computer: files, arguments, environments and logs. Root only, for the acceptances.
import { spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";

/** Returns a search for `mark`, as text, hex and base64, in the usual temporary places and in `more`. */
export function search(mark, more) {
  const patterns = path.join(mkdtempSync(path.join(os.tmpdir(), "mark-")), "patterns"); // grep takes it from a file only: an argument would be found
  writeFileSync(patterns, [mark, Buffer.from(mark).toString("hex"), Buffer.from(mark).toString("base64").slice(0, 28)].join("\n") + "\n");
  const places = [os.tmpdir(), "/var/tmp", "/dev/shm", "/var/log", ...more];
  const run = (command, ...args) => spawnSync(command, args, { encoding: "utf8" }).stdout.trim();
  return () => ({
    files: [...new Set(run("grep", "-rlaF", "--exclude=patterns", "-f", patterns, ...places).split("\n").filter(Boolean))],
    processes: run("bash", "-c", 'cat /proc/[0-9]*/cmdline /proc/[0-9]*/environ 2>/dev/null | tr "\\0" "\\n" | grep -caF -f "$0"', patterns),
    log: run("bash", "-c", 'journalctl --no-pager -o cat --since -15min | grep -caF -f "$0"', patterns),
  });
}
export const NOWHERE = { files: [], processes: "0", log: "0" };
