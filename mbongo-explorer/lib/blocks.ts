/**
 * The Explorer's block data layer, over the read-only RPC of `lib/rpc.ts`.
 *
 * Shapes. A block is normalized, strictly, into the SDK's `Block` type: every
 * `u64` and `u128` stays a `bigint`, byte arrays become `number[]` only after a
 * 0..255 range check, and hashes and signatures must be `0x` lowercase hex of
 * their exact length. Anything else is `malformed`, never repaired.
 *
 * Block hashes. A block result carries no hash, and the node exposes no way to
 * compute one here. A hash is therefore taken only from what the node states:
 *
 * - block n below the tip: the `parent_hash` of block n+1, which must report
 *   height n+1;
 * - the tip: `get_latest_block_hash`, accepted only if the height read after it
 *   is still the same tip. If the tip moved on, block n+1's `parent_hash` is
 *   used instead; if the height went back, nothing is accepted;
 * - block 0: whichever of those applies, and it must equal the genesis hash
 *   `get_chain_info` reports.
 *
 * Otherwise the hash is `HASH_UNAVAILABLE`, never guessed. These are the
 * node's statements, cross-checked for consistency, not a cryptographic
 * verification of block contents.
 *
 * Contents. ComputeTasks and AnchorReceipts are read with the SDK's pure helpers
 * (`computeTasksInBlock`, `computeTaskId`, `receiptsInBlock`,
 * `verifyReceiptSignature`). The SDK's network client is not used here; only
 * `getTransactionLocation` in `lib/rpc.ts` uses it, over that file's transport.
 */

import {
  computeTaskId,
  computeTasksInBlock,
  receiptsInBlock,
  verifyReceiptSignature,
  type Block as ChainBlock,
  type Transaction,
  type TransactionPayload,
  type TransactionType,
  type WireComputeTask,
  type WireReceipt,
} from "@mbongo/sdk";

import { BoundedCache, DEFAULT_CACHE_LIMITS } from "./cache";
import type { ExactJson } from "./exact-json";
import { U64_MAX } from "./height";
import {
  getBlockByHeight,
  getBlockHeight,
  getChainInfo,
  getLatestBlockHash,
  rpcEndpoint,
  RpcError,
  type RpcOptions,
} from "./rpc";

export type { ChainBlock };

export type BlockHashResult =
  | { status: "OK"; hash: string }
  | { status: "HASH_UNAVAILABLE"; reason: "inconsistent" | "unavailable" };

export interface BlockWithHash {
  block: ChainBlock;
  hash: BlockHashResult;
}

export interface RecentBlocks {
  tip: bigint;
  /** Newest first. */
  blocks: BlockWithHash[];
}

export interface DataOptions extends RpcOptions {
  /** For tests: the cache to use instead of the process-wide one. */
  cache?: BoundedCache<RecentBlocks>;
  /** For tests: the environment that keys the cache, instead of `process.env`. */
  env?: Record<string, string | undefined>;
  /** For tests: the most callers that may share one read (default {@link MAX_SHARED_WAITERS}). */
  maxSharedWaiters?: number;
}

/** The most recent blocks one call returns. */
export const MAX_RECENT_BLOCKS = 10;

const U128_MAX = (1n << 128n) - 1n;
const HASH = /^0x[0-9a-f]{64}$/;
const SIGNATURE = /^0x[0-9a-f]{128}$/;
const TX_TYPES: ReadonlySet<string> = new Set<TransactionType>(["Transfer", "ComputeTask", "Stake", "AnchorReceipt"]);

// ── Normalization ────────────────────────────────────────────────────────

function malformed(): never {
  throw new RpcError("malformed", "get_block_by_height");
}
const object = (v: ExactJson | undefined): { [k: string]: ExactJson } =>
  v !== null && typeof v === "object" && !Array.isArray(v) ? v : malformed();
const hash = (v: ExactJson | undefined): string => (typeof v === "string" && HASH.test(v) ? v : malformed());
const signature = (v: ExactJson | undefined): string =>
  typeof v === "string" && SIGNATURE.test(v) ? v : malformed();
const u64 = (v: ExactJson | undefined): bigint => (typeof v === "bigint" && v >= 0n && v <= U64_MAX ? v : malformed());
const u128 = (v: ExactJson | undefined): bigint => (typeof v === "bigint" && v >= 0n && v <= U128_MAX ? v : malformed());
const u8 = (v: ExactJson | undefined): number => (typeof v === "bigint" && v >= 0n && v <= 255n ? Number(v) : malformed());
const bytes = (v: ExactJson | undefined, length?: number): number[] =>
  Array.isArray(v) && (length === undefined || v.length === length) ? v.map((b) => u8(b)) : malformed();

function receipt(v: ExactJson | undefined): WireReceipt {
  const r = object(v);
  return {
    version: u8(r.version),
    task_id: bytes(r.task_id, 32),
    input_commitment: bytes(r.input_commitment, 32),
    output_commitment: bytes(r.output_commitment, 32),
    executor: hash(r.executor),
    metadata: bytes(r.metadata),
    signature: signature(r.signature),
  };
}

function computeTask(v: ExactJson | undefined): WireComputeTask {
  const t = object(v);
  return {
    version: u8(t.version),
    submitter: hash(t.submitter),
    executor: hash(t.executor),
    salt: bytes(t.salt, 32),
    input_commitment: bytes(t.input_commitment, 32),
    execution_spec: bytes(t.execution_spec),
  };
}

function payload(v: ExactJson | undefined): TransactionPayload {
  if (v === "None") return "None";
  const p = object(v);
  const keys = Object.keys(p);
  if (keys.length !== 1) malformed();
  if (keys[0] === "AnchorReceipt") return { AnchorReceipt: receipt(p.AnchorReceipt) };
  if (keys[0] === "ComputeTask") return { ComputeTask: computeTask(p.ComputeTask) };
  return malformed();
}

function transaction(v: ExactJson): Transaction {
  const t = object(v);
  const type = t.tx_type;
  if (typeof type !== "string" || !TX_TYPES.has(type)) malformed();
  return {
    tx_type: type as TransactionType,
    sender: hash(t.sender),
    receiver: hash(t.receiver),
    amount: u128(t.amount),
    nonce: u64(t.nonce),
    payload: payload(t.payload),
    signature: signature(t.signature),
  };
}

/**
 * A block as the node serves it, in the SDK's `Block` shape, exactly.
 *
 * @throws {RpcError} `malformed`: any field is missing, mistyped or out of range.
 */
export function normalizeBlock(value: ExactJson | undefined): ChainBlock {
  const b = object(value);
  const header = object(b.header);
  const body = object(b.body);
  if (!Array.isArray(body.transactions)) malformed();
  return {
    header: {
      parent_hash: hash(header.parent_hash),
      state_root: hash(header.state_root),
      transactions_root: hash(header.transactions_root),
      timestamp: u64(header.timestamp),
      height: u64(header.height),
      producer: hash(header.producer),
    },
    body: { transactions: body.transactions.map(transaction) },
    producer_signature: signature(b.producer_signature),
  };
}

/** Fetches and normalizes the block at `height`, which must report that height. */
async function blockAt(height: bigint, options: RpcOptions): Promise<ChainBlock> {
  const block = normalizeBlock((await getBlockByHeight(height, options)) as unknown as ExactJson);
  if (block.header.height !== height) malformed();
  return block;
}

// ── Hashes ───────────────────────────────────────────────────────────────

const ok = (h: string): BlockHashResult => ({ status: "OK", hash: h });
const unavailable = (reason: "inconsistent" | "unavailable"): BlockHashResult => ({
  status: "HASH_UNAVAILABLE",
  reason,
});
const asHashFailure = (err: unknown): BlockHashResult => {
  if (err instanceof RpcError) return unavailable(err.kind === "malformed" ? "inconsistent" : "unavailable");
  throw err;
};

/** The hash of block `height`, given its successor block. */
function hashFromSuccessor(height: bigint, successor: ChainBlock): BlockHashResult {
  return successor.header.height === height + 1n ? ok(successor.header.parent_hash) : unavailable("inconsistent");
}

/**
 * The hash of the tip block at `tip`: `get_latest_block_hash`, if the tip did
 * not move while it was read, else the next block's `parent_hash`.
 */
async function tipHash(tip: bigint, options: RpcOptions): Promise<BlockHashResult> {
  try {
    const latest = await getLatestBlockHash(options);
    const after = await getBlockHeight(options);
    // The height never decreases: if it was `tip` before and after, the hash
    // read in between is the hash of the block at `tip`.
    if (after === tip) return ok(latest);
    if (after < tip) return unavailable("inconsistent");
    return hashFromSuccessor(tip, await blockAt(tip + 1n, options));
  } catch (err) {
    return asHashFailure(err);
  }
}

/** Block 0's hash must be the genesis hash the node reports. */
async function checkGenesis(result: BlockHashResult, options: RpcOptions): Promise<BlockHashResult> {
  if (result.status !== "OK") return result;
  try {
    const info = await getChainInfo(options);
    return info.genesis_hash === result.hash ? result : unavailable("inconsistent");
  } catch (err) {
    return asHashFailure(err);
  }
}

/** Runs `fn` over `items`, at most `limit` at a time, keeping order. */
async function mapLimited<T, R>(items: readonly T[], limit: number, fn: (item: T) => Promise<R>): Promise<R[]> {
  const out: R[] = new Array(items.length);
  let next = 0;
  const worker = async () => {
    for (;;) {
      const i = next++;
      if (i >= items.length) return;
      out[i] = await fn(items[i]);
    }
  };
  await Promise.all(Array.from({ length: Math.min(limit, items.length) }, worker));
  return out;
}

/**
 * The block at `height` and its hash, or `null` if `height` is above the tip.
 *
 * @throws {RpcError} the tip or the block itself could not be read. A hash
 * that cannot be established is `HASH_UNAVAILABLE`, not an error.
 */
export async function getBlockWithHash(
  height: bigint,
  options: RpcOptions = {},
): Promise<{ tip: bigint; found: false } | ({ tip: bigint; found: true } & BlockWithHash)> {
  const tip = await getBlockHeight(options);
  if (height > tip) return { tip, found: false };
  const block = await blockAt(height, options);
  let result: BlockHashResult;
  if (height < tip) {
    try {
      result = hashFromSuccessor(height, await blockAt(height + 1n, options));
    } catch (err) {
      result = asHashFailure(err);
    }
  } else {
    result = await tipHash(tip, options);
  }
  if (height === 0n) result = await checkGenesis(result, options);
  return { tip, found: true, block, hash: result };
}

// ── Recent blocks, cached ────────────────────────────────────────────────

const recentCache = new BoundedCache<RecentBlocks>(DEFAULT_CACHE_LIMITS);

/** Keys never mix two endpoints, or two configured identities. */
function cacheKey(kind: string, options: DataOptions): string {
  const env = options.env ?? process.env;
  return [
    rpcEndpoint(options),
    env.MBONGO_EXPECTED_CHAIN_ID ?? "",
    env.MBONGO_EXPECTED_GENESIS_HASH ?? "",
    kind,
  ].join("|");
}

/**
 * Approximate retained size of a value, in bytes, counting no further than
 * `cap`: strings by length, other scalars as 8, plus a small overhead per
 * container. Enough to keep the cache bounded without serializing anything.
 */
export function approximateSize(value: unknown, cap: number): number {
  let total = 0;
  const stack: unknown[] = [value];
  while (stack.length > 0 && total <= cap) {
    const v = stack.pop();
    if (typeof v === "string") total += v.length + 8;
    else if (v === null || typeof v !== "object") total += 8;
    else {
      total += 16;
      for (const child of Array.isArray(v) ? v : Object.values(v)) stack.push(child);
    }
  }
  return total;
}

// ── Shared reads ─────────────────────────────────────────────────────────

/** The most callers that may wait on one shared read, its starter included. */
export const MAX_SHARED_WAITERS = 64;

interface Flight {
  promise: Promise<unknown>;
  waiters: number;
}

/** Reads in flight, per cache: the single-flight registry. */
const flightsByCache = new WeakMap<object, Map<string, Flight>>();

/**
 * Runs `start` once for concurrent callers with the same `key`: the first
 * caller starts the read, later ones receive the same outcome. Each read is
 * one complete read under the EXP-1 rules, so a caller gets exactly what it
 * would have read alone, never parts of two reads. The entry is removed as soon
 * as the read settles, whatever the outcome, so a failed read is never shared
 * with a later caller. Bounded: at most `maxEntries` reads in flight per
 * scope, and `maxWaiters` callers per read; past either, the call is refused
 * as `overloaded` and reads nothing. Every RPC call keeps its own timeout, so
 * a read, and its waiters, are bounded by those.
 */
function sharedRead<V>(scope: object, key: string, maxEntries: number, maxWaiters: number, start: () => Promise<V>): Promise<V> {
  let flights = flightsByCache.get(scope);
  if (flights === undefined) {
    flights = new Map();
    flightsByCache.set(scope, flights);
  }
  const existing = flights.get(key);
  if (existing !== undefined) {
    if (existing.waiters >= maxWaiters) return Promise.reject(new RpcError("overloaded", "get_block_height"));
    existing.waiters++;
    return existing.promise as Promise<V>;
  }
  if (flights.size >= maxEntries) return Promise.reject(new RpcError("overloaded", "get_block_height"));
  const promise = start();
  const flight: Flight = { promise, waiters: 1 };
  const registry = flights;
  registry.set(key, flight);
  // Both outcomes are handled here, so this cleanup never leaves a rejection
  // unhandled; each caller still receives the read's own outcome.
  const settle = () => {
    if (registry.get(key) === flight) registry.delete(key);
  };
  promise.then(settle, settle);
  return promise;
}

/** For tests: reads now in flight for `cache` (the process-wide one by default). */
export function sharedReadsInFlight(cache: object = recentCache): number {
  return flightsByCache.get(cache)?.size ?? 0;
}

/**
 * The `count` most recent blocks (at most 10), newest first, with their
 * hashes. Blocks are read at most 2 at a time. The result is cached for up to
 * 2 s, and only when every hash was established: an inconsistent read is
 * returned, never stored. Concurrent cache misses for the same count, endpoint
 * and configured identity share one read.
 */
export async function getRecentBlocks(count = MAX_RECENT_BLOCKS, options: DataOptions = {}): Promise<RecentBlocks> {
  if (!Number.isInteger(count) || count < 1 || count > MAX_RECENT_BLOCKS) {
    throw new RangeError(`count must be 1 to ${MAX_RECENT_BLOCKS}`);
  }
  const cache = options.cache ?? recentCache;
  const key = cacheKey(`recent:${count}`, options);
  const hit = cache.get(key);
  if (hit !== undefined) return hit;

  return sharedRead(cache, key, cache.limits.maxEntries, options.maxSharedWaiters ?? MAX_SHARED_WAITERS, async () => {
    const tip = await getBlockHeight(options);
    const result = await readRange(tip, count, tip, options);
    const recent: RecentBlocks = { tip, blocks: result };
    // Stored before the shared entry is removed, so no caller misses both.
    if (result.every((b) => b.hash.status === "OK")) {
      cache.set(key, recent, approximateSize(recent, cache.limits.maxEntryBytes + 1));
    }
    return recent;
  });
}

/**
 * Blocks `top` down to `top - count + 1` (never below 0), newest first, with
 * their hashes, given the chain tip `currentTip >= top`. Blocks are read at
 * most 2 at a time. The top block's hash comes from block `top + 1` when
 * there is one, else from the tip check.
 */
async function readRange(top: bigint, count: number, currentTip: bigint, options: RpcOptions): Promise<BlockWithHash[]> {
  const heights: bigint[] = [];
  for (let h = top; heights.length < count; h--) {
    heights.push(h);
    if (h === 0n) break;
  }
  const blocks = await mapLimited(heights, 2, (h) => blockAt(h, options));

  const result: BlockWithHash[] = [];
  for (let i = 0; i < blocks.length; i++) {
    const h = heights[i];
    let hashResult: BlockHashResult;
    if (i > 0) {
      // blocks[i - 1] is block h + 1 (newest first).
      hashResult = hashFromSuccessor(h, blocks[i - 1]);
    } else if (top < currentTip) {
      try {
        hashResult = hashFromSuccessor(h, await blockAt(h + 1n, options));
      } catch (err) {
        hashResult = asHashFailure(err);
      }
    } else {
      hashResult = await tipHash(top, options);
    }
    if (h === 0n) hashResult = await checkGenesis(hashResult, options);
    result.push({ block: blocks[i], hash: hashResult });
  }
  return result;
}

// ── Pages of blocks, against a snapshot tip ──────────────────────────────

/** The most blocks one page holds. */
export const BLOCKS_PAGE_SIZE = 20;

export type BlockPage =
  | {
      status: "OK";
      /** The tip the page numbering is fixed to. */
      snapshot: bigint;
      /** The chain tip when the page was read; at least `snapshot`. */
      currentTip: bigint;
      page: bigint;
      /** Newest first: `snapshot - 20 × page` down, at most 20, never below 0. */
      blocks: BlockWithHash[];
      /** Page `page + 1` exists: this page does not reach block 0. */
      hasOlder: boolean;
    }
  /** The snapshot is above the chain tip: no such page on this node. */
  | { status: "AHEAD"; snapshot: bigint; currentTip: bigint }
  /** Page `page` starts below block 0. */
  | { status: "OUT_OF_RANGE"; snapshot: bigint; currentTip: bigint; page: bigint };

/**
 * Page `page` (0 is newest) of the chain as it stood at `snapshot` (the current
 * tip when `undefined`): blocks
 * `snapshot - 20 × page` down to `snapshot - 20 × page - 19`, never below 0.
 *
 * The heights depend only on `snapshot` and `page`, never on the current tip,
 * so a chain that grows between two pages neither repeats nor skips a height.
 * All arithmetic is `bigint`, so it holds up to `u64::MAX`.
 *
 * Concurrent reads of the same page (same snapshot, or both "latest", same
 * page number, endpoint and configured identity) share one read. Pages are not
 * cached.
 *
 * @throws {RangeError} a negative or out-of-range argument.
 * @throws {RpcError} the tip or a block could not be read.
 */
export async function getBlockPage(
  requested: bigint | undefined,
  page: bigint,
  options: DataOptions = {},
): Promise<BlockPage> {
  if (requested !== undefined && (requested < 0n || requested > U64_MAX)) throw new RangeError("snapshot must be a u64");
  if (page < 0n || page > U64_MAX) throw new RangeError("page must be a u64");
  const scope = options.cache ?? recentCache;
  const key = cacheKey(`page:${requested ?? "latest"}:${page}`, options);
  return sharedRead(scope, key, scope.limits.maxEntries, options.maxSharedWaiters ?? MAX_SHARED_WAITERS, () =>
    readPage(requested, page, options),
  );
}

async function readPage(requested: bigint | undefined, page: bigint, options: RpcOptions): Promise<BlockPage> {
  const currentTip = await getBlockHeight(options);
  const snapshot = requested ?? currentTip;
  if (snapshot > currentTip) return { status: "AHEAD", snapshot, currentTip };
  const top = snapshot - BigInt(BLOCKS_PAGE_SIZE) * page;
  if (top < 0n) return { status: "OUT_OF_RANGE", snapshot, currentTip, page };
  const blocks = await readRange(top, BLOCKS_PAGE_SIZE, currentTip, options);
  const bottom = blocks[blocks.length - 1].block.header.height;
  return { status: "OK", snapshot, currentTip, page, blocks, hasOlder: bottom > 0n };
}

// ── Contents, through the SDK's pure helpers ─────────────────────────────

const hex = (b: Uint8Array): string => "0x" + Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");

export interface BlockContents {
  tasks: { taskId: string; submitter: string; executor: string }[];
  receipts: { taskId: string; executor: string; signatureValid: boolean }[];
}

/**
 * The ComputeTasks and AnchorReceipts a block commits, with each task's
 * derived `task_id` and each receipt's strict signature check.
 *
 * @throws the SDK's error, when a task or receipt cannot be decoded: the SDK
 * fails rather than under-report a block.
 */
export function blockContents(block: ChainBlock): BlockContents {
  return {
    tasks: computeTasksInBlock(block).map((t) => ({
      taskId: hex(computeTaskId(t)),
      submitter: hex(t.submitter),
      executor: hex(t.executor),
    })),
    receipts: receiptsInBlock(block).map((r) => ({
      taskId: hex(r.taskId),
      executor: hex(r.executor),
      signatureValid: verifyReceiptSignature(r),
    })),
  };
}
