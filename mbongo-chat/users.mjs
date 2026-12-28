// The people who may use this gateway: a name, the hash of a key, limits, and the providers they may use. The gateway's
// operator decides, with admin.mjs. A change to the file takes effect at the next request. No conversation is kept here.
import { createHash, randomBytes, timingSafeEqual } from "node:crypto";
import { existsSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import path from "node:path";

export const DEFAULTS = { requests_per_day: 100, max_waiting: 2 };
const digest = (text) => createHash("sha256").update(text).digest();
const today = () => new Date().toISOString().slice(0, 10);

/** Replaces a file in one step: a reader never sees half of it. */
export function replace(file, value) {
  writeFileSync(`${file}.next`, JSON.stringify(value, null, 2) + "\n", { mode: 0o600 });
  renameSync(`${file}.next`, file);
}

export function createUsers(dir) {
  const file = path.join(dir, "users.json"), usageFile = path.join(dir, "usage.json");
  const list = () => (existsSync(file) ? JSON.parse(readFileSync(file, "utf8")).users : []);
  let usage = { day: today(), requests: {} };
  try { usage = JSON.parse(readFileSync(usageFile, "utf8")); } catch { /* a first day, or a damaged count */ }
  const count = () => {
    if (usage.day !== today()) usage = { day: today(), requests: {} };
    return usage.requests;
  };
  const save = (users) => replace(file, { users });

  return {
    list,
    /** The user this key belongs to, or null. Every key is compared, whichever matches. */
    find(key) {
      const given = digest(key);
      let found = null;
      for (const user of list()) {
        const known = Buffer.from(String(user.key_sha256), "hex");
        if (known.length === 32 && timingSafeEqual(known, given)) found = { ...DEFAULTS, ...user };
      }
      return found;
    },
    used: (user) => count()[user.name] ?? 0,
    /** Counts one request, or gives one back that never reached a provider. False: today's are used up. */
    take(user, n = 1) {
      const used = count()[user.name] ?? 0;
      if (n > 0 && used >= user.requests_per_day) return false;
      count()[user.name] = Math.max(0, used + n);
      replace(usageFile, usage);
      return true;
    },
    /** Adds a user, and gives the key. It is shown once: only its hash is kept. */
    add(name, limits = {}, key = randomBytes(32).toString("hex")) {
      if (!/^[\p{L}\p{N}._ -]{1,40}$/u.test(name ?? "")) throw new Error("the name may hold letters, digits, dots, dashes and spaces");
      if (list().some((u) => u.name === name)) throw new Error(`${name} exists already: remove it first`);
      save([...list(), { name, key_sha256: digest(key).toString("hex"), ...limits }]);
      return key;
    },
    remove(name) {
      const rest = list().filter((u) => u.name !== name);
      if (rest.length === list().length) throw new Error(`no user is named ${name}`);
      save(rest);
    },
  };
}
