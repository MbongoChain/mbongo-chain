// Derives the expected values of the shared protocol v0.5 vectors from the
// rules in rules.mjs, and compares them with the committed files. It writes
// nothing. README.md says what each family covers, and what it does not.
//
//   node derive.mjs              derive and compare every family
//   node derive.mjs --self-test  also alter every field of every file, in
//                                memory, and check that the alteration is
//                                caught or the field is listed as not compared
//
// Exit code: 0, or 1 when a value differs or a control fails.

import crypto from "node:crypto";
import { readFileSync } from "node:fs";
import { DERIVED, NOT_COMPARED } from "./families.mjs";
import { Refused, ascii, blake3, publicKey, sign, strictRule, unhex } from "./rules.mjs";

const ROOT = new URL("../../", import.meta.url);
const read = (path) => readFileSync(new URL(path, ROOT));
const vectorPath = (name) => `test-vectors/${name}.json`;
const blobId = (bytes) =>
  crypto.createHash("sha1").update(`blob ${bytes.length}\0`).update(bytes).digest("hex");
const show = (v) => (v.length > 140 ? `${v.slice(0, 140)}… (${v.length} characters)` : v);

class Mismatch extends Error {}

/** Plain JSON values: bytes become lowercase hex, and big integers decimals. */
const plain = (v) => (Buffer.isBuffer(v) ? v.toString("hex") : typeof v === "bigint" ? v.toString() : v);

/**
 * Compares a derived value with a stored one, leaf by leaf. A stored member
 * that was not derived is a mismatch: nothing is passed over in silence.
 */
function comparer(onMismatch) {
  const check = (where, derived, stored) => {
    const d = plain(derived);
    if (stored !== null && typeof stored === "object" && d !== null && typeof d === "object") {
      if (Array.isArray(stored) !== Array.isArray(d)) return leaf(where, typeof d, "another shape");
      if (Array.isArray(stored)) leaf(`${where} length`, d.length, stored.length);
      for (const k of Object.keys(stored)) check(`${where}.${k}`, k in d ? d[k] : "<not derived>", stored[k]);
      return undefined;
    }
    return leaf(where, d, stored);
  };
  const leaf = (where, derived, stored) => {
    check.count += 1;
    if (derived !== stored) onMismatch(where, derived, stored);
  };
  check.count = 0;
  return check;
}

/** The primitives, against values published by their authors. */
function checkPrimitives(check) {
  const counting = (n) => Buffer.from(Array.from({ length: n }, (_, i) => i % 251));
  // github.com/BLAKE3-team/BLAKE3, test_vectors.json: input lengths 0, 1025 and 2048.
  check("BLAKE3, 0 bytes", blake3(counting(0)), "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262");
  check("BLAKE3, 1025 bytes", blake3(counting(1025)), "d00278ae47eb27b34faecf67b4fe263f82d5412916c1ffd97c8cb7fb814b8444");
  check("BLAKE3, 2048 bytes", blake3(counting(2048)), "e776b6028c7cd22a4d0ba182a8bf62205d2ef576467e838ed6f2529b85fba24a");
  // RFC 8032 section 7.1, test 1.
  const seed = unhex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60");
  const signature = sign(seed, ascii(""));
  check("Ed25519 public key", publicKey(seed), "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
  check(
    "Ed25519 signature",
    signature,
    "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
  );
  check("Ed25519 strict verdict", strictRule(publicKey(seed), ascii(""), signature), "valid");
}

const files = new Map(DERIVED.map(({ name }) => [name, read(vectorPath(name))]));
const documents = new Map([...files].map(([name, bytes]) => [name, JSON.parse(bytes.toString("utf8"))]));
const context = {
  /** Another vector file, for the inputs a family takes from it. */
  vectors: (name) => {
    if (!documents.has(name)) throw new Error(`${name} is not a derived file`);
    return documents.get(name);
  },
  devGenesisFile: read("crates/mbongo-core/genesis/dev.json"),
};

function derive() {
  let failed = 0;
  let total = 0;
  const run = (label, expected, body) => {
    const report = (what) => {
      failed += 1;
      console.log(`${failed === 1 ? "FIRST MISMATCH" : "MISMATCH"} ${label} ${what}`);
    };
    const before = failed;
    const check = comparer((where, derived, stored) =>
      report(`${where}\n  derived  ${show(String(derived))}\n  expected ${show(String(stored))}`),
    );
    try {
      body(check);
    } catch (e) {
      if (!(e instanceof Refused)) throw e;
      report(`refused: ${e.message}`);
    }
    // A comparison that silently covers less is not a passing one.
    if (failed === before && check.count !== expected) report(`${check.count} comparisons, expected ${expected}`);
    total += check.count;
    console.log(`${failed === before ? "ok      " : "FAILED  "} ${label}: ${check.count} comparisons`);
  };
  run("primitives, against published values", 6, checkPrimitives);
  for (const { name, comparisons, family } of DERIVED) {
    run(`${vectorPath(name)} ${blobId(files.get(name))}`, comparisons, (check) => family(check, documents.get(name), context));
  }
  console.log(`${DERIVED.length} files, ${total} comparisons, ${failed} mismatches`);
  return failed === 0;
}

/** A different value of the same kind: one digit, one unit, or one letter. */
function altered(v) {
  if (typeof v === "number") return v + 1;
  if (typeof v === "boolean") return !v;
  if (v === null) return 0;
  if (v === "") return "00";
  if (/^(0x)?[0-9a-f]*[0-9][0-9a-f]*$/.test(v)) return v.slice(0, -1) + (parseInt(v.at(-1), 16) ^ 1).toString(16);
  return `${v}x`;
}

function selfTest() {
  let failed = 0;
  const complain = (text) => {
    failed += 1;
    console.log(`SELF-TEST FAILURE ${text}`);
  };
  const stop = comparer((where) => {
    throw new Mismatch(where);
  });
  for (const { name, family } of DERIVED) {
    const document = documents.get(name);
    const listed = NOT_COMPARED[name].patterns.map(([pattern]) => ({ pattern, used: 0 }));
    const counts = { mismatch: 0, refused: 0, listed: 0 };
    const visit = (parent, key, path) => {
      const value = parent[key];
      if (value !== null && typeof value === "object") {
        for (const k of Object.keys(value)) visit(value, k, path + (Array.isArray(value) ? "[]" : `.${k}`));
        return;
      }
      parent[key] = altered(value);
      try {
        family(stop, document, context);
        const entry = listed.find(({ pattern }) => pattern.test(path));
        if (entry === undefined) complain(`${name} ${path}: altering ${show(JSON.stringify(value))} is not caught`);
        else entry.used += 1;
        counts.listed += 1;
      } catch (e) {
        if (e instanceof Mismatch) counts.mismatch += 1;
        else if (e instanceof Refused) counts.refused += 1;
        // Anything else is a defect of this tool, not a caught alteration.
        else complain(`${name} ${path}: ${e.stack}`);
      } finally {
        parent[key] = value;
      }
    };
    for (const k of Object.keys(document)) visit(document, k, `.${k}`);
    for (const { pattern, used } of listed) if (used === 0) complain(`${name}: ${pattern} lists no uncompared field`);
    if (counts.listed !== NOT_COMPARED[name].listed) complain(`${name}: ${counts.listed} fields not compared, expected ${NOT_COMPARED[name].listed}`);
    const fields = counts.mismatch + counts.refused + counts.listed;
    console.log(
      `self-test ${name}: ${fields} fields altered one at a time, ${counts.mismatch} mismatched, ` +
        `${counts.refused} refused by a rule, ${counts.listed} listed as not compared`,
    );
    if (JSON.stringify(document) !== JSON.stringify(JSON.parse(files.get(name).toString("utf8")))) complain(`${name}: not restored`);
  }
  console.log(`self-test: ${failed} failures`);
  return failed === 0;
}

const args = process.argv.slice(2);
if (args.some((a) => a !== "--self-test")) {
  console.error("usage: node derive.mjs [--self-test]");
  process.exit(1);
}
const ok = derive() && (!args.includes("--self-test") || selfTest());
process.exitCode = ok ? 0 : 1;
