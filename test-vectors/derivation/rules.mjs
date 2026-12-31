// The encoding and validity rules the vectors depend on, written from the
// protocol documents. README.md names the source of each one.
//
// Nothing here comes from the Rust crates or from sdk/typescript. BLAKE3 and the
// Ed25519 group come from @noble; SHA-512, Ed25519 keys and signatures come from
// OpenSSL, through node:crypto.

import crypto from "node:crypto";
import { ed25519 } from "@noble/curves/ed25519.js";
import { blake3 as nobleBlake3 } from "@noble/hashes/blake3.js";

export const U64_MAX = 2n ** 64n - 1n;
export const U128_MAX = 2n ** 128n - 1n;
export const ZERO32 = Buffer.alloc(32);

export const cat = (...parts) => Buffer.concat(parts);
export const ascii = (s) => Buffer.from(s, "ascii");
export const blake3 = (bytes) => Buffer.from(nobleBlake3(bytes));

/** An input the rules give no meaning to. Never a bug of this tool. */
export class Refused extends Error {}

/** Lowercase hex without a prefix, of `length` bytes when one is given. */
export function unhex(s, length) {
  if (typeof s !== "string" || !/^([0-9a-f]{2})*$/.test(s)) throw new Refused(`not lowercase hex: ${String(s).slice(0, 80)}`);
  if (length !== undefined && s.length !== 2 * length) throw new Refused(`${s.length / 2} bytes, not ${length}`);
  return Buffer.from(s, "hex");
}

// ── SCALE ────────────────────────────────────────────────────────────────

/** An integer written as a number or as decimal digits. */
export function integer(value) {
  if (!/^-?[0-9]+$/.test(String(value))) throw new Refused(`not an integer: ${value}`);
  return BigInt(value);
}

/** A fixed-width little-endian unsigned integer. */
export function uint(value, width) {
  let v = integer(value);
  if (v < 0n || v >= 1n << BigInt(8 * width)) throw new Refused(`${value} does not fit in ${width} bytes`);
  const out = Buffer.alloc(width);
  for (let i = 0; i < width; i++, v >>= 8n) out[i] = Number(v & 0xffn);
  return out;
}

/** A compact length. The vectors need the one-, two- and four-byte modes. */
export function compact(n) {
  if (n < 2 ** 6) return uint(n * 4, 1);
  if (n < 2 ** 14) return uint(n * 4 + 1, 2);
  if (n < 2 ** 30) return uint(n * 4 + 2, 4);
  throw new Refused(`compact length ${n}`);
}

export const vec = (bytes) => cat(compact(bytes.length), bytes);

// ── Ed25519 ──────────────────────────────────────────────────────────────

const PKCS8 = Buffer.from("302e020100300506032b657004220420", "hex");
const secret = (seed) => crypto.createPrivateKey({ key: cat(PKCS8, seed), format: "der", type: "pkcs8" });

const memo = (f) => {
  const seen = new Map();
  return (...args) => {
    const key = args.map((a) => a.toString("hex")).join("|");
    if (!seen.has(key)) seen.set(key, f(...args));
    return seen.get(key);
  };
};

export const publicKey = memo((seed) =>
  crypto.createPublicKey(secret(seed)).export({ format: "der", type: "spki" }).subarray(-32),
);
export const sign = memo((seed, message) => crypto.sign(null, message, secret(seed)));

const L = 2n ** 252n + 27742317777372353535851937790883648493n;
const Point = ed25519.Point;
const littleEndian = (bytes) => BigInt("0x" + Buffer.from(bytes).reverse().toString("hex"));

/** A point and whether its encoding is canonical, or null if it decodes to none. */
function decodePoint(bytes) {
  let point;
  try {
    // ZIP-215 decoding accepts y >= p and a sign bit on x = 0, so that a
    // non-canonical encoding can be told from bytes that are no point.
    point = Point.fromBytes(bytes, true);
  } catch {
    return null;
  }
  return { point, canonical: Buffer.from(point.toBytes()).equals(bytes) };
}

const challenge = (rBytes, key, message) =>
  littleEndian(crypto.createHash("sha512").update(cat(rBytes, key, message)).digest()) % L;
const times = (point, k) => (k === 0n ? Point.ZERO : point.multiplyUnsafe(k));

/**
 * Whether the equation without the cofactor holds, whatever the encodings and
 * the orders of the key and of R. When it does and the verdict is "invalid",
 * an encoding or an order is what refuses the signature.
 */
export function equationHolds(key, message, signature) {
  const rBytes = signature.subarray(0, 32);
  const [A, R] = [decodePoint(key), decodePoint(rBytes)];
  if (A === null || R === null) return false;
  const left = times(Point.BASE, littleEndian(signature.subarray(32)) % L);
  return left.equals(R.point.add(times(A.point, challenge(rBytes, key, message))));
}

/**
 * The first requirement of the strict definition that a signature does not
 * meet, or "valid". The library's own `verify` is not used: it checks the
 * cofactored equation, which the protocol does not accept.
 */
export const strictRule = memo((key, message, signature) => {
  if (key.length !== 32 || signature.length !== 64) return "malformed-length";
  const rBytes = signature.subarray(0, 32);
  const s = littleEndian(signature.subarray(32));
  if (s >= L) return "s-not-below-group-order";
  const points = [];
  for (const [name, bytes] of [["key", key], ["r", rBytes]]) {
    const decoded = decodePoint(bytes);
    if (decoded === null) return `${name}-not-a-point`;
    if (!decoded.canonical) return `${name}-non-canonical`;
    points.push(decoded.point);
  }
  const [A, R] = points;
  if (A.isSmallOrder()) return "key-small-order";
  if (R.isSmallOrder()) return "r-small-order";
  const left = times(Point.BASE, s);
  const right = R.add(times(A, challenge(rBytes, key, message)));
  if (left.equals(right)) return "valid";
  return left.subtract(right).clearCofactor().equals(Point.ZERO) ? "cofactored-equation-only" : "wrong-message";
});

// ── Tasks, receipts, transactions ────────────────────────────────────────

export const DOMAIN = {
  chain: ascii("mbongo:chain-id:v1"),
  transaction: ascii("mbongo-tx:v2"),
  block: ascii("mbongo-block:v1"),
  state: ascii("mbongo:state:v1"),
  task: ascii("mbongo:compute-task:v1"),
};
export const TX_TYPE = { Transfer: 0, ComputeTask: 1, Stake: 2, AnchorReceipt: 3 };
export const PAYLOAD = { None: 0, AnchorReceipt: 1, ComputeTask: 2 };
export const MAX_EXECUTION_SPEC = 1024;
export const MAX_RECEIPT_METADATA = 4096;

export const taskBytes = (t) =>
  cat(uint(t.version, 1), t.submitter, t.executor, t.salt, t.input_commitment, vec(t.execution_spec));
export const taskId = (task) => blake3(cat(DOMAIN.task, task));

export const receiptSigningPayload = (r) =>
  cat(uint(r.version, 1), r.task_id, r.input_commitment, r.output_commitment, r.executor, vec(r.metadata));

export const payload = {
  none: () => uint(PAYLOAD.None, 1),
  receipt: (receipt) => cat(uint(PAYLOAD.AnchorReceipt, 1), receipt),
  task: (task) => cat(uint(PAYLOAD.ComputeTask, 1), task),
};
/** Every field but the signature. */
export const txFields = (type, sender, receiver, amount, nonce, body) =>
  cat(uint(TX_TYPE[type] ?? `unknown type ${type}`, 1), sender, receiver, uint(amount, 16), uint(nonce, 8), body);
export const txSigningPayload = (chainId, fields) => cat(DOMAIN.transaction, chainId, fields);

/** Whether `bytes` are exactly one transaction, with nothing left over. */
export function isTransaction(bytes) {
  let at = 0;
  const take = (n) => {
    if (at + n > bytes.length) throw new Refused("short");
    at += n;
    return bytes.subarray(at - n, at);
  };
  const skipVec = () => {
    const first = take(1)[0];
    const mode = first & 3;
    if (mode === 3) throw new Refused("compact mode");
    const length = Number(littleEndian(cat(Buffer.from([first]), take([0, 1, 3][mode]))) >> 2n);
    if (!compact(length).equals(bytes.subarray(at - [1, 2, 4][mode], at))) throw new Refused("compact not minimal");
    take(length);
  };
  try {
    if (take(1)[0] > 3) return false;
    take(32 + 32 + 16 + 8);
    const variant = take(1)[0];
    if (variant > 2) return false;
    if (variant === PAYLOAD.AnchorReceipt) (take(1 + 32 * 4), skipVec(), take(64));
    if (variant === PAYLOAD.ComputeTask) (take(1 + 32 * 4), skipVec());
    take(64);
    return at === bytes.length;
  } catch (e) {
    if (e instanceof Refused) return false;
    throw e;
  }
}

// ── Genesis ──────────────────────────────────────────────────────────────

export const chainId = (file) => blake3(cat(DOMAIN.chain, file));

/** The strings of a canonical file hold no escape, quote or control character. */
const STRING = '"([^"\\\\\\u0000-\\u001f]*)"';
const ALLOCATION = `\\{"address":${STRING},"amount":${STRING}\\}`;
const plain = (pattern) => pattern.replaceAll("([^", "(?:[^");
const list = (item) => `\\[((?:${plain(item)}(?:,${plain(item)})*)?)\\]`;
const FILE = new RegExp(
  `^\\{"allocations":${list(ALLOCATION)},"authorities":${list(STRING)},"name":${STRING},"schema":${STRING},"timestamp":([0-9]+)\\}$`,
  "u",
);

/** The genesis a file defines, or the class of its first defect. */
export function parseGenesis(file) {
  if (file.length > 2 ** 20) return { error: "TooLarge" };
  let text;
  try {
    text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(file);
  } catch {
    return { error: "NotUtf8" };
  }
  const m = FILE.exec(text);
  if (m === null) return { error: "NotCanonical" };
  const [, allocationText, authorityText, name, schema, timestamp] = m;
  if (schema !== "mbongo-genesis:v1") return { error: "Schema" };
  if (!/^[a-z0-9-]{1,64}$/.test(name)) return { error: "Name" };
  const decimal = (s, max) => /^(0|[1-9][0-9]*)$/.test(s) && BigInt(s) <= max;
  if (!decimal(timestamp, U64_MAX)) return { error: "Timestamp" };
  const allocations = [...allocationText.matchAll(new RegExp(ALLOCATION, "gu"))].map(([, address, amount]) => ({ address, amount }));
  const key = (s) => /^[0-9a-f]{64}$/.test(s);
  if (!allocations.every((a) => key(a.address))) return { error: "Address" };
  if (!allocations.every((a) => decimal(a.amount, U128_MAX))) return { error: "Amount" };
  if (allocations.reduce((sum, a) => sum + BigInt(a.amount), 0n) > U128_MAX) return { error: "SupplyOverflow" };
  if (allocations.some((a, i) => i > 0 && allocations[i - 1].address >= a.address)) return { error: "AllocationOrder" };
  const authorities = [...authorityText.matchAll(new RegExp(STRING, "gu"))].map(([, a]) => a);
  if (authorities.length !== 1) return { error: "AuthorityCount" };
  const point = key(authorities[0]) ? decodePoint(unhex(authorities[0])) : null;
  if (point === null || !point.canonical || point.point.isSmallOrder()) return { error: "Authority" };
  return { name, timestamp, authority: authorities[0], allocations };
}

// ── Blocks and state ─────────────────────────────────────────────────────

export const headerBytes = (h) =>
  cat(h.parent_hash, h.state_root, h.transactions_root, uint(h.timestamp, 8), uint(h.height, 8), h.producer);
export const blockBytes = (header, transactions, signature) =>
  cat(header, compact(transactions.length), ...transactions, signature);
export const blockSigningHash = (chain, header) => blake3(cat(DOMAIN.block, chain, header));

/**
 * A u32 little-endian length before each encoded transaction. The rule was
 * read from `compute_transactions_root` in crates/mbongo-core/src/primitives.rs,
 * and is since adopted for the future protocol lock v0.5. See README.md,
 * "`transactions_root`: an adopted rule, first read from the code".
 */
export const transactionsRoot = (transactions) =>
  blake3(cat(...transactions.flatMap((t) => [uint(t.length, 4), t])));

/** The field order is read from crates/mbongo-core/src/account.rs: see README.md. */
export const accountBytes = (address, balance, nonce) => cat(address, uint(balance, 16), uint(nonce, 8));
export const allocationsBytes = (allocations) =>
  cat(compact(allocations.length), ...allocations.map((a) => cat(unhex(a.address), uint(a.amount, 16))));
export const stateRoot = (previous, encoded) => blake3(cat(DOMAIN.state, previous, encoded));

/** The genesis block of a file, as RFC 0006 sections 1 and 4 derive it. */
export function genesisBlock(file) {
  const genesis = parseGenesis(file);
  if (genesis.error) throw new Refused(`genesis file: ${genesis.error}`);
  const chain = chainId(file);
  const allocations = allocationsBytes(genesis.allocations);
  const root = stateRoot(chain, allocations);
  const header = headerBytes({
    parent_hash: ZERO32,
    state_root: root,
    transactions_root: transactionsRoot([]),
    timestamp: genesis.timestamp,
    height: 0,
    producer: ZERO32,
  });
  const encoding = blockBytes(header, [], Buffer.alloc(64));
  return { ...genesis, chain, allocationsEncoding: allocations, root, encoding, hash: blake3(encoding) };
}

/**
 * What a stored transaction that is not skipped is refused with, by the kind of
 * its entry. RFC 0006 section 6 says "by its existing rule": Lock v0.4 section 5.
 */
const STORED_REFUSAL = { "01": "TaskAlreadyRegistered", "02": "TaskIdAlreadyAnchored" };

/**
 * Accounts, with the state transition of RFC 0006 section 6 and the entries
 * of section 4. Transactions are identified by any string `id`.
 */
export class State {
  constructor(accounts = new Map(), stored = new Set()) {
    this.accounts = accounts;
    this.stored = stored;
  }

  /** An uncommitted view on this state, holding what one block changes. */
  view() {
    const accounts = new Map(this.accounts);
    const entries = new Map();
    const touch = (address) => entries.set("00" + address, null);
    const advance = (tx) => {
      const sender = accounts.get(tx.sender);
      if (sender === undefined) return tx.receiver === null ? "SenderAccountMissing" : "InsufficientBalance";
      if (BigInt(tx.nonce) !== sender.nonce || sender.nonce === U64_MAX) return "InvalidNonce";
      return null;
    };
    return {
      /** null when applied, "skipped", or the error. A failure changes nothing. */
      apply: (tx) => {
        const plainTransfer = tx.receiver !== null;
        if (this.stored.has(tx.id)) return plainTransfer ? "skipped" : STORED_REFUSAL[tx.entry.kind];
        const error = advance(tx);
        if (error !== null) return error;
        const sender = accounts.get(tx.sender);
        const amount = BigInt(tx.amount);
        if (plainTransfer) {
          if (sender.balance < amount) return "InsufficientBalance";
          const debited = { balance: sender.balance - amount, nonce: sender.nonce + 1n };
          const receiver = tx.receiver === tx.sender ? debited : (accounts.get(tx.receiver) ?? { balance: 0n, nonce: 0n });
          if (receiver.balance + amount > U128_MAX) return "InsufficientBalance";
          accounts.set(tx.sender, debited);
          accounts.set(tx.receiver, { ...receiver, balance: receiver.balance + amount });
          touch(tx.receiver);
        } else {
          accounts.set(tx.sender, { ...sender, nonce: sender.nonce + 1n });
          entries.set(tx.entry.kind + tx.entry.key, tx.entry.value);
        }
        touch(tx.sender);
        return null;
      },
      /** The entries, in canonical order, each with its value after the block. */
      changes: () =>
        [...entries.keys()].sort().map((k) => {
          const address = k.slice(2);
          const account = k.startsWith("00") ? accounts.get(address) : null;
          return {
            kind: Number(k.slice(0, 2)),
            key: address,
            account,
            value: account ? accountBytes(unhex(address), account.balance, account.nonce) : entries.get(k),
          };
        }),
      commit: (transactions) => new State(accounts, new Set([...this.stored, ...transactions.map((t) => t.id)])),
    };
  }

  supply() {
    return [...this.accounts.values()].reduce((sum, a) => sum + a.balance, 0n);
  }
}

export const changesBytes = (changes) =>
  cat(compact(changes.length), ...changes.map((c) => cat(uint(c.kind, 1), unhex(c.key), vec(c.value))));
