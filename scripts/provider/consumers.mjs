// The accounts that a provider, or a verifier, accepts: list, allow <account> <name> [limit=value ...], revoke <account>.
// usage: node consumers.mjs <file> <action> …     Changed in one step: the service reads the file for every request.
import fs from "node:fs";

const [file, action, account, name, ...limits] = process.argv.slice(2);
const stop = (message) => { console.error("error: " + message); process.exit(1); };
const list = JSON.parse(fs.readFileSync(file, "utf8")).consumers;
if (action === "list") {
  for (const c of list) console.log([c.account, c.name, ...Object.entries(c).slice(2).map(([k, v]) => k + "=" + v)].join("  "));
  process.exit(list.length ? 0 : (console.log("nobody"), 0));
}
if (!/^0x[0-9a-f]{64}$/.test(account)) stop("the account must be 0x and 64 lowercase hex characters");
const rest = list.filter((c) => c.account !== account);
if (action === "revoke" && rest.length === list.length) stop("this account is not accepted");
if (action === "allow") {
  if (!/^[A-Za-z0-9._ -]{1,64}$/.test(name ?? "")) stop("give the account a name: letters, digits, dots, dashes, spaces");
  const entry = { account, name };
  for (const limit of limits) {
    const [, key, value] = /^(max_open_tasks|max_wall_ms|max_memory_mib|max_input_bytes|max_output_bytes)=([1-9][0-9]{0,14})$/.exec(limit) ?? stop("not a limit: " + limit);
    entry[key] = Number(value);
  }
  rest.push(entry);
}
const { gid } = fs.statSync(file);
fs.writeFileSync(file + ".next", JSON.stringify({ consumers: rest }, null, 2) + "\n", { mode: 0o640 });
fs.chownSync(file + ".next", 0, gid);
fs.renameSync(file + ".next", file);
console.log(action === "allow" ? "accepted: " + name : "no longer accepted");
