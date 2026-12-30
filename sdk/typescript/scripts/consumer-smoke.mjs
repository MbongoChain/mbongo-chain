#!/usr/bin/env node
/**
 * Packed consumer smoke test.
 *
 * Proves that the packaged artifact can actually be installed and used by an
 * outside project. Everything here runs against a tarball: the consumer lives
 * outside the repository, installs `@mbongo/sdk` from the `.tgz` by absolute
 * path, and imports it by package name only. Nothing is published, and no
 * Mbongo node is contacted.
 *
 * Two modes, differing only in where the tarball comes from:
 *
 *   node scripts/consumer-smoke.mjs
 *       packs one itself, as it always has.
 *
 *   node scripts/consumer-smoke.mjs --tarball <path>
 *       consumes exactly the tarball it is given, and packs nothing.
 *
 * The second mode exists so a release can test the artifact it is about to
 * publish rather than a second one built alongside it. Packing again would
 * produce a different file, and "the artifact tested is the artifact
 * published" would stop being provable. See docs/runbooks/RELEASE.md §6.
 *
 * The caller owns the file it supplies: this script never writes to it, and
 * never deletes it. It removes only the temporary directory it created.
 *
 * What the repository test suite cannot tell you, and this can:
 *   - `files` and the `exports` map describe a package Node can resolve
 *   - the declarations survive packing, so a TypeScript consumer typechecks
 *   - LICENSE is really inside the tarball, not merely beside it in git
 *
 * Subprocesses are spawned with `shell: false` and argv arrays, never through
 * a shell, so paths containing spaces or a Windows drive letter are passed
 * through verbatim rather than re-parsed.
 */

import { spawnSync } from "node:child_process";
import {
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { gunzipSync } from "node:zlib";

import { resolveNpmCli } from "./npm-cli.mjs";

const PKG_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const REPO_ROOT = path.resolve(PKG_DIR, "..", "..");
const EXPECTED_NAME = "@mbongo/sdk";
const EXPECTED_VERSION = "0.3.0";

const USAGE = `usage: node scripts/consumer-smoke.mjs [--tarball <path>]

  (no arguments)      pack the package here, then test that tarball
  --tarball <path>    test the given tarball; nothing is packed`;

/**
 * Fail on anything unrecognised rather than guessing. A mistyped flag that
 * silently fell through to packing would produce a pass for an artifact the
 * caller never asked about.
 */
function parseArgs(argv) {
  let tarball = null;
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] !== "--tarball") {
      throw new UsageError(`unknown argument: ${argv[i]}`);
    }
    if (tarball !== null) throw new UsageError("--tarball given more than once");
    const value = argv[++i];
    if (value === undefined || value.startsWith("--")) {
      throw new UsageError("--tarball needs a path");
    }
    tarball = value;
  }
  return tarball;
}

class UsageError extends Error {}

let failed = 0;

/** Counted so the run can assert how many times it packed. */
let packInvocations = 0;

function check(label, ok, detail) {
  if (ok) {
    console.log("  ok   " + label);
  } else {
    failed++;
    console.log("  FAIL " + label + (detail ? " -- " + detail : ""));
  }
}

/**
 * The npm CLI as a plain JavaScript file, so it can be run through
 * `process.execPath`. Spawning `npm.cmd` directly is refused by recent Node
 * versions unless a shell is used, and a shell is exactly what this test is
 * trying to avoid.
 *
 * The candidate layouts live in `npm-cli.mjs` so they can be tested against a
 * layout other than the one this process happens to run under.
 */
function npmCli() {
  return resolveNpmCli();
}

function run(args, cwd) {
  return spawnSync(process.execPath, args, {
    cwd,
    encoding: "utf8",
    shell: false,
  });
}

function runNpm(args, cwd) {
  if (args[0] === "pack") packInvocations++;
  return run([npmCli(), ...args], cwd);
}

/**
 * The three places this repository records the package version: `version` in
 * package.json, and `version` and `packages[""].version` in package-lock.json
 * (lockfileVersion 3). They must be one value. `npm ci` does not enforce this
 * — npm 11.9.0 installs with package.json at 0.3.1 and the lockfile at 0.3.0 —
 * so the smoke does, before any artifact is accepted. The release workflow
 * compares the same values against its tag.
 */
function recordedVersions() {
  const read = (file) => {
    try {
      return { doc: JSON.parse(readFileSync(path.join(PKG_DIR, file), "utf8")) };
    } catch (err) {
      return { error: `${file}: ${err.message}` };
    }
  };
  const manifest = read("package.json");
  const lock = read("package-lock.json");
  return {
    errors: [manifest.error, lock.error].filter(Boolean),
    versions: [
      ["package.json version", manifest.doc?.version],
      ["package-lock.json version", lock.doc?.version],
      ['package-lock.json packages[""].version', lock.doc?.packages?.[""]?.version],
    ],
  };
}

function firstLine(text) {
  return String(text ?? "").trim().split("\n")[0] ?? "";
}

/**
 * File list read from the archive itself, rather than from what `npm pack`
 * reported having written. In the supplied-tarball mode there is no pack
 * output to trust, and inspecting the bytes is the stronger evidence in both.
 *
 * A tar entry is a 512-byte header — name in the first 100 bytes, size as
 * octal at offset 124 — followed by the content padded to a 512 multiple.
 */
function tarballEntries(tarballPath) {
  const raw = gunzipSync(readFileSync(tarballPath));
  const names = [];
  let off = 0;
  while (off + 512 <= raw.length) {
    const name = raw.toString("utf8", off, off + 100).replace(/\0.*$/, "");
    if (!name) {
      off += 512;
      continue;
    }
    const size =
      parseInt(raw.toString("ascii", off + 124, off + 136).replace(/\0.*$/, "").trim(), 8) || 0;
    names.push(name.replace(/\\/g, "/"));
    off += 512 + Math.ceil(size / 512) * 512;
  }
  // npm puts everything under a leading `package/` directory.
  return names
    .filter((n) => n.startsWith("package/"))
    .map((n) => n.slice("package/".length))
    .filter(Boolean);
}

const CONSUMER_JS = [
  'import {',
  '  MbongoClient,',
  '  receiptHash,',
  '  verifyReceiptSignature,',
  '  signAnchorReceiptTransaction,',
  '  receiptsInBlock,',
  '  wireReceiptToReceipt,',
  '  MbongoRpcError,',
  '  RECEIPT_VERSION,',
  '  MAX_RECEIPT_METADATA_BYTES,',
  '  ANCHOR_RECEIPT_PAYLOAD_PREFIX_BYTES,',
  '  MbongoChainMismatchError,',
  '  RPC_METHODS,',
  '  TX_SIGNING_DOMAIN,',
  '  CHAIN_ID_BYTES,',
  '  transactionSigningPayload,',
  '  transactionLocationFailure,',
  '} from "@mbongo/sdk";',
  '',
  'function expect(label, ok) {',
  '  if (!ok) throw new Error("consumer assertion failed: " + label);',
  '}',
  '',
  'expect("MbongoClient is constructible", typeof MbongoClient === "function");',
  'expect(',
  '  "a client can be built without touching the network",',
  '  new MbongoClient("http://127.0.0.1:1/") instanceof MbongoClient,',
  ');',
  'for (const [name, fn] of Object.entries({',
  '  receiptHash,',
  '  verifyReceiptSignature,',
  '  signAnchorReceiptTransaction,',
  '  receiptsInBlock,',
  '  wireReceiptToReceipt,',
  '})) {',
  '  expect(name + " is callable", typeof fn === "function");',
  '}',
  'expect("MbongoRpcError extends Error", MbongoRpcError.prototype instanceof Error);',
  'expect("RECEIPT_VERSION is 1", RECEIPT_VERSION === 1);',
  'expect("metadata cap is 4096", MAX_RECEIPT_METADATA_BYTES === 4096);',
  'expect("anchor payload prefix is 90", ANCHOR_RECEIPT_PAYLOAD_PREFIX_BYTES === 90);',
  '',
  '// One offline semantic check: a block carrying no transactions yields no',
  '// receipts. Cheap, but it proves the installed code runs, not just imports.',
  'const empty = receiptsInBlock({',
  '  header: {',
  '    parent_hash: "0x" + "00".repeat(32),',
  '    state_root: "0x" + "00".repeat(32),',
  '    transactions_root: "0x" + "00".repeat(32),',
  '    timestamp: 0,',
  '    height: 0,',
  '    producer: "0x" + "00".repeat(32),',
  '  },',
  '  body: { transactions: [] },',
  '  producer_signature: "0x" + "00".repeat(64),',
  '});',
  'expect("an empty block yields no receipts", Array.isArray(empty) && empty.length === 0);',
  '',
  '// The v0.5 surface (S1-5, S1-11), from the installed package.',
  'expect("getChainInfo is a client method", typeof MbongoClient.prototype.getChainInfo === "function");',
  'expect("verifyChain is a client method", typeof MbongoClient.prototype.verifyChain === "function");',
  'expect("get_chain_info is in the method map", RPC_METHODS.getChainInfo === "get_chain_info");',
  'expect("getTransactionLocation is a client method", typeof MbongoClient.prototype.getTransactionLocation === "function");',
  'expect("get_transaction_location is in the method map", RPC_METHODS.getTransactionLocation === "get_transaction_location");',
  'expect("transactionLocationFailure ignores an unrelated error", transactionLocationFailure(new Error("x")) === undefined);',
  'expect("MbongoChainMismatchError extends Error", MbongoChainMismatchError.prototype instanceof Error);',
  'expect("CHAIN_ID_BYTES is 32", CHAIN_ID_BYTES === 32);',
  'expect(',
  '  "TX_SIGNING_DOMAIN is mbongo-tx:v2",',
  '  TX_SIGNING_DOMAIN instanceof Uint8Array &&',
  '    new TextDecoder().decode(TX_SIGNING_DOMAIN) === "mbongo-tx:v2",',
  ');',
  'expect("transactionSigningPayload is callable", typeof transactionSigningPayload === "function");',
  'const chainA = new Uint8Array(32).fill(0xab);',
  'const chainB = new Uint8Array(32).fill(0xab);',
  'chainB[31] = 0xac;',
  'const payload = transactionSigningPayload(new Uint8Array([1, 2, 3]), chainA);',
  'expect(',
  '  "the signing payload is the domain, the caller\'s chain_id, then the fields",',
  '  payload.length === 12 + 32 + 3 && payload[12] === 0xab && payload[44] === 1,',
  ');',
  'let refused = false;',
  'try { transactionSigningPayload(new Uint8Array(0), new Uint8Array(31)); } catch (e) { refused = e instanceof RangeError; }',
  'expect("a chain_id that is not 32 bytes is refused", refused);',
  '',
  '// One offline round trip through the installed decoder and comparison: a',
  '// stub node answers get_chain_info, and verifyChain accepts the configured',
  '// network and refuses one that differs in its last byte.',
  'const hexA = "0x" + "ab".repeat(32);',
  'const answer = { chain_id: hexA, genesis_hash: "0x" + "cd".repeat(32), authorities: ["0x" + "ef".repeat(32)] };',
  'const stub = async () => ({ status: 200, text: async () => JSON.stringify({ jsonrpc: "2.0", id: 1, result: answer }) });',
  'const chainClient = new MbongoClient("http://127.0.0.1:1/", { fetch: stub });',
  'const info = await chainClient.verifyChain(chainA);',
  'expect("verifyChain returns the decoded answer", info.chain_id === hexA && info.authorities.length === 1);',
  'let mismatch = null;',
  'try { await chainClient.verifyChain(chainB); } catch (e) { mismatch = e; }',
  'expect(',
  '  "verifyChain refuses another network with MbongoChainMismatchError",',
  '  mismatch instanceof MbongoChainMismatchError && mismatch.field === "chain_id",',
  ');',
  '',
  'console.log("consumer-js-ok");',
  '',
].join("\n");

const CONSUMER_TS = [
  'import {',
  '  MbongoClient,',
  '  receiptHash,',
  '  verifyReceiptSignature,',
  '  signAnchorReceiptTransaction,',
  '  receiptsInBlock,',
  '  MbongoChainMismatchError,',
  '  TX_SIGNING_DOMAIN,',
  '  CHAIN_ID_BYTES,',
  '  transactionSigningPayload,',
  '  transactionLocationFailure,',
  '} from "@mbongo/sdk";',
  'import type {',
  '  Receipt,',
  '  Block,',
  '  ChainInfo,',
  '  MbongoClientOptions,',
  '  Transaction,',
  '  TransactionInput,',
  '  TransactionLocation,',
  '  TransactionLocationFailure,',
  '  WireReceipt,',
  '} from "@mbongo/sdk";',
  '',
  '// Values and types both have to resolve from the installed declarations.',
  'export const client: MbongoClient = new MbongoClient("http://127.0.0.1:1/");',
  'export const hash: (receipt: Receipt) => Uint8Array = receiptHash;',
  'export const verify: (receipt: Receipt) => boolean = verifyReceiptSignature;',
  'export const extract: (block: Block) => Receipt[] = receiptsInBlock;',
  'export const sign: typeof signAnchorReceiptTransaction = signAnchorReceiptTransaction;',
  'export type ExportedTransaction = Transaction;',
  'export type ExportedWireReceipt = WireReceipt;',
  '',
  '// Issue #91: exact integers must be visible through the PACKED',
  '// declarations, not merely inside the source tree.',
  '//',
  '// Output is bigint. If a declaration regressed to number, these',
  '// annotations stop compiling.',
  'export const height: Promise<bigint> = client.getBlockHeight();',
  'export const heightOf = (b: Block): bigint => b.header.height;',
  'export const stampOf = (b: Block): bigint => b.header.timestamp;',
  'export const amountOf = (t: Transaction): bigint => t.amount;',
  'export const nonceOf = (t: Transaction): bigint => t.nonce;',
  '',
  '// Input still accepts a safe number, so existing callers compile',
  '// unchanged, and accepts a bigint for the full u64 domain.',
  'export const byNumber = () => client.getBlockByHeight(1);',
  'export const byBigint = () => client.getBlockByHeight(1n);',
  'export const legacyInput: TransactionInput = {',
  '  tx_type: \"Transfer\",',
  '  sender: \"0x11\",',
  '  receiver: \"0x22\",',
  '  amount: 100,',
  '  nonce: 0,',
  '  payload: \"None\",',
  '  signature: \"0x00\",',
  '};',
  'export const exactInput: TransactionInput = {',
  '  ...legacyInput,',
  '  amount: 100n,',
  '  nonce: 18446744073709551615n,',
  '};',
  'export const submitLegacy = () => client.submitTransaction(legacyInput);',
  'export const submitExact = () => client.submitTransaction(exactInput);',
  '',
  '// The SDK owns its fetch types, but the platform `fetch` must still',
  '// satisfy them. This is the assignment that would break if the structural',
  '// contract were ever narrowed past what a real fetch provides.',
  'export const nativeOptions: MbongoClientOptions = { fetch: globalThis.fetch };',
  '',
  '// The v0.5 surface (S1-5, S1-7, S1-11) through the PACKED declarations.',
  '// ChainInfo is exactly three string fields, with one authority.',
  'export const info: Promise<ChainInfo> = client.getChainInfo();',
  'export const chainIdOf = (i: ChainInfo): string => i.chain_id;',
  'export const genesisOf = (i: ChainInfo): string => i.genesis_hash;',
  'export const authoritiesOf = (i: ChainInfo): [string] => i.authorities;',
  '// EXP-4B3: a location is told apart by its status, and its height is exact.',
  'export const located: Promise<TransactionLocation> = client.getTransactionLocation("0x" + "00".repeat(32));',
  'export const byBytes = () => client.getTransactionLocation(new Uint8Array(32));',
  'export const placeOf = (l: TransactionLocation): [bigint, number] | null =>',
  '  l.status === "INCLUDED" ? [l.block_height, l.position] : null;',
  '// @ts-expect-error UNKNOWN carries no position',
  'export const noPlace = (l: Extract<TransactionLocation, { status: "UNKNOWN" }>) => l.position;',
  'export const whyNot = (e: unknown): TransactionLocationFailure | undefined => transactionLocationFailure(e);',
  '// verifyChain takes the caller\'s own bytes, and an optional genesis hash.',
  'export const verifyChain: (',
  '  expectedChainId: Uint8Array,',
  '  options?: { genesisHash?: Uint8Array },',
  ') => Promise<ChainInfo> = (id, options) => client.verifyChain(id, options);',
  'export const verified = () => client.verifyChain(new Uint8Array(32), { genesisHash: new Uint8Array(32) });',
  '// @ts-expect-error a chain id is bytes, never the hex string a node reports',
  'export const fromNode = () => client.verifyChain("0x" + "00".repeat(32));',
  '// @ts-expect-error the expected chain id is required',
  'export const noExpectation = () => client.verifyChain();',
  'export const mismatchField = (e: MbongoChainMismatchError): "chain_id" | "genesis_hash" => e.field;',
  'export const mismatchIsError: Error = new MbongoChainMismatchError("chain_id", "0x", "0x");',
  '// Signing takes the caller\'s chain_id as bytes.',
  'export const domain: Uint8Array = TX_SIGNING_DOMAIN;',
  'export const chainIdBytes: number = CHAIN_ID_BYTES;',
  'export const signed: Uint8Array = transactionSigningPayload(new Uint8Array(0), new Uint8Array(32));',
  '// Block results carry the producer fields.',
  'export const producerOf = (b: Block): string => b.header.producer;',
  'export const producerSignatureOf = (b: Block): string => b.producer_signature;',
  '',
].join("\n");

const CONSUMER_TSCONFIG = {
  compilerOptions: {
    // NodeNext is the configuration that actually exercises the `exports`
    // map. If a consumer typechecks here, the SDK does not need to migrate
    // its own moduleResolution.
    //
    // `lib` is left unset here so TypeScript picks its default for the target,
    // the way an ordinary consumer project does. The stricter environment —
    // ES2022 with no DOM and no `@types` — is covered separately by
    // NODOM_TSCONFIG below, which is where the fetch typing is proved.
    target: "ES2022",
    module: "NodeNext",
    moduleResolution: "NodeNext",
    strict: true,
    noEmit: true,
    // Deliberately checking the installed declarations rather than skipping
    // them: a broken .d.ts in the tarball is precisely what this catches.
    skipLibCheck: false,
  },
  include: ["smoke.ts"],
};

/**
 * A consumer in the environment #107 was about: `lib: ["ES2022"]`, no DOM and
 * no `@types` at all. Before the SDK owned its fetch types this failed with
 * TS7017, because the declarations named `typeof globalThis.fetch`.
 *
 * It writes its own fetch using only SDK-owned types, which is the point: a
 * consumer should be able to describe a fetch implementation without
 * borrowing a web-platform declaration from somewhere.
 */
const CONSUMER_TS_NODOM = [
  'import { MbongoClient } from "@mbongo/sdk";',
  'import type {',
  '  MbongoClientOptions,',
  '  MbongoFetch,',
  '  MbongoFetchInit,',
  '  MbongoFetchResponse,',
  '} from "@mbongo/sdk";',
  '',
  '// Not one ambient web-platform name appears below.',
  'const mine: MbongoFetch = async (url: string, init: MbongoFetchInit) => {',
  '  const method: string = init.method;',
  '  const body: string = init.body;',
  '  const contentType: string = init.headers["Content-Type"];',
  '  const response: MbongoFetchResponse = {',
  '    status: url.length + method.length + body.length + contentType.length,',
  '    text: async () => "{}",',
  '  };',
  '  return response;',
  '};',
  '',
  'const options: MbongoClientOptions = { fetch: mine };',
  'export const client = new MbongoClient("http://127.0.0.1:1/", options);',
  'export const height = () => client.getBlockHeight();',
  '',
].join("\n");

/**
 * The control for the check above.
 *
 * A passing no-DOM check proves nothing on its own: it would also pass if the
 * configuration quietly stopped excluding DOM. This declaration is the exact
 * construct #107 was about, compiled the same way, and it has to fail.
 */
const CONTROL_TS = [
  'export interface Control {',
  '  fetch?: typeof globalThis.fetch;',
  '}',
  '',
].join("\n");

/** The no-DOM, no-`@types` environment, pointed at one file. */
const nodomTsconfig = (entry) => ({
  compilerOptions: {
    target: "ES2022",
    module: "NodeNext",
    moduleResolution: "NodeNext",
    strict: true,
    noEmit: true,
    skipLibCheck: false,
    // The whole point: the default for ES2022 would pull in DOM, and any
    // installed `@types` package could supply an ambient `fetch` too.
    lib: ["ES2022"],
    types: [],
    typeRoots: [],
  },
  include: [entry],
});

let suppliedTarball;
try {
  suppliedTarball = parseArgs(process.argv.slice(2));
} catch (err) {
  if (!(err instanceof UsageError)) throw err;
  console.error(err.message + "\n\n" + USAGE);
  process.exit(2);
}

const tmpRoot = mkdtempSync(path.join(tmpdir(), "mbongo-sdk-101b-"));

try {
  console.log("packed consumer smoke");
  console.log(
    "  node " +
      process.version +
      " in " +
      tmpRoot +
      (suppliedTarball === null ? "" : " — supplied tarball, packing nothing"),
  );

  // --- the recorded versions must be one version ------------------------
  // Not tied to any particular version: whatever the manifest says, the
  // lockfile must say it twice too.
  const recorded = recordedVersions();
  const missing = recorded.versions.filter(([, v]) => typeof v !== "string" || v === "");
  check(
    "package.json and package-lock.json each record a version",
    recorded.errors.length === 0 && missing.length === 0,
    [...recorded.errors, ...missing.map(([where]) => where + " is missing")].join("; "),
  );
  check(
    "package.json, package-lock.json and its root package record the same version",
    missing.length === 0 && new Set(recorded.versions.map(([, v]) => v)).size === 1,
    recorded.versions.map(([where, v]) => `${where} = ${v ?? "<missing>"}`).join(", "),
  );
  if (failed > 0) {
    throw new Error("the recorded package versions disagree: nothing is packed or installed");
  }

  // --- the artifact must come from a fresh build ------------------------
  check(
    "dist/ is present (run the build first)",
    existsSync(path.join(PKG_DIR, "dist", "index.js")) &&
      existsSync(path.join(PKG_DIR, "dist", "index.d.ts")),
  );
  if (failed > 0) throw new Error("nothing to pack");

  // --- obtain the tarball ------------------------------------------------
  let tarball;
  if (suppliedTarball === null) {
    const packDir = path.join(tmpRoot, "pack");
    mkdirSync(packDir);
    const packed = runNpm(["pack", "--json", "--pack-destination", packDir], PKG_DIR);
    check("npm pack succeeded", packed.status === 0, firstLine(packed.stderr));
    if (packed.status !== 0) throw new Error("pack failed");

    const meta = JSON.parse(packed.stdout)[0];
    tarball = path.join(packDir, meta.filename);
    check("tarball written to the temporary directory", existsSync(tarball), tarball);
    check(
      "archive filename is derived, not the package name",
      meta.filename === "mbongo-sdk-" + EXPECTED_VERSION + ".tgz",
      meta.filename,
    );
  } else {
    // Never fall back to packing: a caller who named a tarball wants that one
    // tested, and quietly testing a different artifact would be worse than
    // failing.
    tarball = path.resolve(suppliedTarball);
    if (!existsSync(tarball)) throw new Error(`no such tarball: ${tarball}`);
    if (!statSync(tarball).isFile()) throw new Error(`not a file: ${tarball}`);
    check("supplied tarball resolved", true, tarball);
    check("nothing was packed for the supplied tarball", packInvocations === 0);
    // Validity comes from the archive, not from the name the caller gave it.
    check(
      "supplied file is a package archive",
      tarballEntries(tarball).includes("package.json"),
    );
  }

  const files = tarballEntries(tarball);
  // npm force-includes package.json, README and LICENSE whatever `files`
  // says, so this gate catches the file being absent from the package
  // directory rather than being filtered out of it.
  check("LICENSE is inside the tarball", files.includes("LICENSE"));
  check("README.md is inside the tarball", files.includes("README.md"));
  check("package.json is inside the tarball", files.includes("package.json"));
  check("dist/ is inside the tarball", files.some((f) => f.startsWith("dist/")));
  const unwanted = files.filter((f) =>
    /^(src|test|scripts|node_modules)\/|tsconfig|\.map$|\.tgz$/.test(f),
  );
  check(
    "no sources, tests, config or sourcemaps packed",
    unwanted.length === 0,
    unwanted.join(", "),
  );

  // --- an outside consumer ----------------------------------------------
  const consumerDir = path.join(tmpRoot, "consumer");
  mkdirSync(consumerDir);
  writeFileSync(
    path.join(consumerDir, "package.json"),
    JSON.stringify(
      {
        name: "mbongo-sdk-consumer-smoke",
        version: "0.0.0",
        private: true,
        type: "module",
      },
      null,
      2,
    ) + "\n",
  );
  check(
    "the consumer lives outside the repository",
    !path.resolve(consumerDir).startsWith(path.resolve(REPO_ROOT) + path.sep),
    consumerDir,
  );

  const install = runNpm(
    ["install", tarball, "--no-audit", "--no-fund", "--loglevel=error"],
    consumerDir,
  );
  check(
    "npm install of the local tarball succeeded",
    install.status === 0,
    firstLine(install.stderr),
  );
  if (install.status !== 0) throw new Error("install failed");

  const installed = path.join(consumerDir, "node_modules", "@mbongo", "sdk");
  check("resolved to node_modules/@mbongo/sdk", existsSync(installed));

  // --- the package must come from the tarball, not a registry or a link --
  const lock = JSON.parse(readFileSync(path.join(consumerDir, "package-lock.json"), "utf8"));
  const entry = lock.packages["node_modules/@mbongo/sdk"] ?? {};
  const resolved = String(entry.resolved ?? "");
  check(
    "installed from the local tarball, not from a registry",
    resolved.length > 0 && !/registry\./.test(resolved) && /\.tgz$/.test(resolved),
    resolved || "(no resolved field)",
  );
  check(
    "not a link, symlink or workspace",
    entry.link !== true && !lstatSync(installed).isSymbolicLink(),
  );

  // --- installed metadata survived pack and install ----------------------
  const im = JSON.parse(readFileSync(path.join(installed, "package.json"), "utf8"));
  check("installed name", im.name === EXPECTED_NAME, im.name);
  check("installed version", im.version === EXPECTED_VERSION, im.version);
  check("installed license", im.license === "Apache-2.0", String(im.license));
  check(
    "installed exports map intact",
    im.exports?.["."]?.types === "./dist/index.d.ts" &&
      im.exports?.["."]?.import === "./dist/index.js",
    JSON.stringify(im.exports),
  );
  check(
    "installed main and types intact",
    im.main === "dist/index.js" && im.types === "dist/index.d.ts",
  );

  // --- the licence really travels with the code -------------------------
  const installedLicense = readFileSync(path.join(installed, "LICENSE"));
  const sourceLicense = readFileSync(path.join(PKG_DIR, "LICENSE"));
  const rootLicense = readFileSync(path.join(REPO_ROOT, "LICENSE"));
  const text = (buf) => buf.toString("utf8").replace(/\r\n/g, "\n");
  check("LICENSE present after install", installedLicense.length > 0);
  check(
    "packing and installing preserved LICENSE byte for byte",
    installedLicense.equals(sourceLicense),
    installedLicense.length + " vs " + sourceLicense.length + " bytes",
  );
  // Compared with line endings normalised: a checkout may render either the
  // root or the SDK copy with CRLF depending on platform and git settings,
  // and that difference says nothing about the licence that ships.
  check(
    "installed LICENSE is the repository licence text",
    text(installedLicense) === text(rootLicense),
  );
  check(
    "installed LICENSE is Apache-2.0",
    text(installedLicense).includes("Apache License") &&
      text(installedLicense).includes("Version 2.0"),
  );

  // --- JavaScript ESM consumer ------------------------------------------
  writeFileSync(path.join(consumerDir, "smoke.mjs"), CONSUMER_JS);
  const js = run([path.join(consumerDir, "smoke.mjs")], consumerDir);
  check(
    "JavaScript ESM consumer imported and ran the package",
    js.status === 0 && js.stdout.includes("consumer-js-ok"),
    firstLine(js.stderr) || firstLine(js.stdout),
  );

  // --- the exports map is enforced, not decorative ----------------------
  const subpath = run(
    ["--input-type=module", "-e", 'import("@mbongo/sdk/dist/index.js")'],
    consumerDir,
  );
  check(
    "an undeclared subpath import is refused by the exports map",
    subpath.status !== 0 && /ERR_PACKAGE_PATH_NOT_EXPORTED/.test(subpath.stderr),
    firstLine(subpath.stderr),
  );

  // --- TypeScript consumer ----------------------------------------------
  writeFileSync(path.join(consumerDir, "smoke.ts"), CONSUMER_TS);
  writeFileSync(
    path.join(consumerDir, "tsconfig.json"),
    JSON.stringify(CONSUMER_TSCONFIG, null, 2) + "\n",
  );
  // The pinned compiler from the SDK, pointed at the consumer project. tsc
  // resolves modules from the project it is given, not from where its binary
  // lives, so the declarations still have to come from node_modules.
  const tsc = path.join(PKG_DIR, "node_modules", "typescript", "bin", "tsc");
  check("the pinned TypeScript compiler is available", existsSync(tsc), tsc);
  const ts = run([tsc, "--project", path.join(consumerDir, "tsconfig.json")], consumerDir);
  check(
    "TypeScript consumer typechecks against the installed declarations (NodeNext)",
    ts.status === 0,
    firstLine(ts.stdout) || firstLine(ts.stderr),
  );

  // --- the declarations must not require an ambient fetch (#107) ---------
  writeFileSync(path.join(consumerDir, "nodom.ts"), CONSUMER_TS_NODOM);
  writeFileSync(
    path.join(consumerDir, "tsconfig.nodom.json"),
    JSON.stringify(nodomTsconfig("nodom.ts"), null, 2) + "\n",
  );
  const nodom = run(
    [tsc, "--project", path.join(consumerDir, "tsconfig.nodom.json")],
    consumerDir,
  );
  check(
    "TypeScript consumer typechecks with lib ES2022, no DOM and no @types",
    nodom.status === 0,
    firstLine(nodom.stdout) || firstLine(nodom.stderr),
  );

  // Without this the check above could pass because the configuration stopped
  // excluding DOM rather than because the declarations stopped needing it.
  writeFileSync(path.join(consumerDir, "control.ts"), CONTROL_TS);
  writeFileSync(
    path.join(consumerDir, "tsconfig.control.json"),
    JSON.stringify(nodomTsconfig("control.ts"), null, 2) + "\n",
  );
  const control = run(
    [tsc, "--project", path.join(consumerDir, "tsconfig.control.json")],
    consumerDir,
  );
  check(
    "control: `typeof globalThis.fetch` still fails in that same environment",
    control.status !== 0 && /TS7017/.test(control.stdout + control.stderr),
    firstLine(control.stdout) || firstLine(control.stderr),
  );

  // --- nothing leaked into the repository -------------------------------
  const strays = [PKG_DIR, REPO_ROOT].flatMap((dir) =>
    readdirSync(dir)
      .filter((f) => f.endsWith(".tgz"))
      .map((f) => path.join(dir, f)),
  );
  check("no tarball left in the repository", strays.length === 0, strays.join(", "));

  // Stated as a count so a regression that starts packing in the supplied
  // mode fails here rather than being noticed later.
  const expectedPacks = suppliedTarball === null ? 1 : 0;
  check(
    `npm pack ran exactly ${expectedPacks} time(s)`,
    packInvocations === expectedPacks,
    `actual ${packInvocations}`,
  );
  if (suppliedTarball !== null) {
    check("the supplied tarball still exists", existsSync(path.resolve(suppliedTarball)));
  }
} finally {
  rmSync(tmpRoot, { recursive: true, force: true });
  console.log(
    "  " +
      (existsSync(tmpRoot)
        ? "WARNING: temporary directory survived"
        : "temporary directory removed"),
  );
}

if (failed > 0) {
  console.error("\npacked consumer smoke FAILED (" + failed + " check(s))");
  process.exit(1);
}
console.log("\npacked consumer smoke passed");
