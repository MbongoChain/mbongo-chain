/**
 * Transactions as the Explorer presents them (EXP-3 Phase 1): read from the
 * blocks the node serves, through the existing block data layer, and nothing
 * else. No transaction is ever submitted. The one other RPC method used is
 * `get_transaction_location`, by `lookupTransaction`.
 *
 * Identity. A transaction is referred to by its position: block height plus
 * index in the block body. That is a positional reference, not a transaction
 * identity: if the chain reorganizes, the same position can hold a different
 * transaction. A reference therefore carries the hash of the block it was
 * read from, when one was established, and a later read reports when the
 * block at that height has changed.
 *
 * Transaction hash (EXP-4A2). The canonical hash, BLAKE3 of the SCALE encoding
 * of the complete signed transaction, is derived by the SDK's
 * `transactionHash`, for the one transaction a detail page shows; never for a
 * table row. The Explorer has no encoder or BLAKE3 of its own. A transaction
 * the SDK refuses to encode (a payload version it does not implement, a payload
 * over its bound) is shown with its hash unavailable, never with another value
 * in its place. A hash identifies the transaction's content; it does not make a
 * positional reference immutable.
 *
 * Lookup by hash (EXP-4B3, RFC 0007). The node is asked once where a transaction
 * is. Its answer is never shown as it comes: the block it names is read through
 * the block data layer, and the location is given only if that block has the
 * hash the node stated and holds, at that position, a transaction with the hash
 * asked for. Blocks are never scanned for a hash.
 *
 * Fields. Exactly what the block carries, as normalized by `normalizeBlock`
 * (exact `bigint`s, validated hex, closed enums). The protocol defines no fee,
 * no per-transaction timestamp and no amount unit, and the node exposes no
 * execution result: inclusion in a block is reported as inclusion, never as
 * success. The one derived value is a ComputeTask's task id, computed by the
 * SDK's `computeTaskId` (RFC 0005); if the SDK cannot derive it, it is shown as
 * unavailable, never guessed.
 */

import {
  computeTaskId,
  MbongoComputeTaskError,
  MbongoNumericRangeError,
  MbongoReceiptError,
  transactionHash,
  wireComputeTaskToComputeTask,
  type Transaction,
  type TransactionType,
} from "@mbongo/sdk";

import { getBlockWithHash, type BlockHashResult, type ChainBlock, type DataOptions } from "./blocks";
import { readExpectedIdentity } from "./config";
import { getTransactionLocation } from "./rpc";

/** Transactions listed per page on a block's page. */
export const TX_PAGE_SIZE = 50;

/** The largest position or page number accepted from a URL. */
export const MAX_POSITION = 0xffff_ffff;

const HASH = /^0x[0-9a-f]{64}$/;

export type TransactionPayloadView =
  | { kind: "None" }
  | {
      kind: "ComputeTask";
      /** Derived by the SDK (RFC 0005); `null` when it cannot be derived. */
      taskId: string | null;
      version: number;
      submitter: string;
      executor: string;
      executionSpecBytes: number;
    }
  | { kind: "AnchorReceipt"; version: number; taskId: string; executor: string; metadataBytes: number };

export interface TransactionView {
  /** Index in the block body, from 0. */
  position: number;
  type: TransactionType;
  /** The signer: an ed25519 public key. */
  sender: string;
  receiver: string;
  /** As recorded: the protocol defines no unit or decimal places. */
  amount: bigint;
  nonce: bigint;
  payload: TransactionPayloadView;
  signature: string;
}

const hex = (bytes: ArrayLike<number>): string => "0x" + Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");

/** A transaction as its detail page shows it: the row view, plus its canonical hash. */
export interface TransactionDetailView extends TransactionView {
  /**
   * BLAKE3(SCALE(transaction)), signature included, derived by the SDK, as
   * `0x` + 64 lowercase hex. `null` when the SDK cannot encode this
   * transaction: unavailable, never replaced by another value.
   */
  hash: string | null;
}

/**
 * The canonical hash of `tx`, or `null` when the SDK refuses to encode it.
 *
 * Only the SDK's own refusals are caught: `TypeError` (a structural field),
 * `MbongoNumericRangeError`, and the payload errors of a version or bound it
 * does not implement. Anything else is a failure of the application and is
 * thrown, not shown as an unavailable hash.
 */
export function canonicalTransactionHash(tx: Transaction): string | null {
  let bytes: Uint8Array;
  try {
    bytes = transactionHash(tx);
  } catch (err) {
    if (
      err instanceof TypeError ||
      err instanceof MbongoNumericRangeError ||
      err instanceof MbongoComputeTaskError ||
      err instanceof MbongoReceiptError
    ) {
      return null;
    }
    throw err;
  }
  if (bytes.length !== 32) throw new Error(`transactionHash returned ${bytes.length} bytes, not 32`);
  return hex(bytes);
}

function payloadView(tx: Transaction): TransactionPayloadView {
  const p = tx.payload;
  if (p === "None") return { kind: "None" };
  if ("ComputeTask" in p) {
    const wire = p.ComputeTask;
    let taskId: string | null = null;
    try {
      taskId = hex(Array.from(computeTaskId(wireComputeTaskToComputeTask(wire))));
    } catch {
      taskId = null;
    }
    return {
      kind: "ComputeTask",
      taskId,
      version: wire.version,
      submitter: wire.submitter,
      executor: wire.executor,
      executionSpecBytes: wire.execution_spec.length,
    };
  }
  const r = p.AnchorReceipt;
  return { kind: "AnchorReceipt", version: r.version, taskId: hex(r.task_id), executor: r.executor, metadataBytes: r.metadata.length };
}

/** A transaction of a normalized block, at `position`. */
export function transactionView(tx: Transaction, position: number): TransactionView {
  return {
    position,
    type: tx.tx_type,
    sender: tx.sender,
    receiver: tx.receiver,
    amount: tx.amount,
    nonce: tx.nonce,
    payload: payloadView(tx),
    signature: tx.signature,
  };
}

// ── URL parameters ───────────────────────────────────────────────────────

/** A position or page number: decimal digits only, at most {@link MAX_POSITION}. */
export function parseIndex(input: string | string[] | undefined): { ok: true; value: number } | { ok: false } {
  if (typeof input !== "string" || !/^[0-9]+$/.test(input)) return { ok: false };
  const digits = input.replace(/^0+(?=[0-9])/, "");
  if (digits.length > 10) return { ok: false };
  const value = Number(digits);
  return value <= MAX_POSITION ? { ok: true, value } : { ok: false };
}

/** The block hash a positional reference was made from: absent, or `0x` + 64 lowercase hex. */
export function parseBlockRef(input: string | string[] | undefined): { ok: true; hash?: string } | { ok: false } {
  if (input === undefined) return { ok: true };
  if (typeof input !== "string" || !HASH.test(input)) return { ok: false };
  return { ok: true, hash: input };
}

/** A transaction hash to look up: `0x` + 64 lowercase hex, and nothing else. */
export function parseTransactionHash(input: string | string[] | undefined): { ok: true; hash: string } | { ok: false } {
  return typeof input === "string" && HASH.test(input) ? { ok: true, hash: input } : { ok: false };
}

/** The link to a transaction position, carrying the block hash it was read from when established. */
export function transactionHref(height: bigint, position: number, hash: BlockHashResult): string {
  const base = `/block/${height}/tx/${position}`;
  return hash.status === "OK" ? `${base}?block=${hash.hash}` : base;
}

// ── A block's transactions, paged ────────────────────────────────────────

export type TransactionPage =
  | { status: "OK"; total: number; page: number; pageCount: number; rows: TransactionView[] }
  | { status: "OUT_OF_RANGE"; total: number; page: number; pageCount: number };

/** Page `page` (from 0) of a block's transactions, in body order, {@link TX_PAGE_SIZE} per page. */
export function transactionPage(block: ChainBlock, page: number): TransactionPage {
  const txs = block.body.transactions;
  const total = txs.length;
  const pageCount = Math.max(1, Math.ceil(total / TX_PAGE_SIZE));
  if (page >= pageCount) return { status: "OUT_OF_RANGE", total, page, pageCount };
  const start = page * TX_PAGE_SIZE;
  const rows = txs.slice(start, start + TX_PAGE_SIZE).map((tx, i) => transactionView(tx, start + i));
  return { status: "OK", total, page, pageCount, rows };
}

// ── One transaction, by position ─────────────────────────────────────────

/** Whether the block a reference was made from is still the block at its height. */
export type ReferenceCheck = "NONE" | "SAME" | "CHANGED" | "UNKNOWN";

export type TransactionAt =
  | { status: "BLOCK_NOT_FOUND"; tip: bigint }
  | { status: "POSITION_NOT_FOUND"; tip: bigint; count: number; hash: BlockHashResult; reference: ReferenceCheck }
  | {
      status: "OK";
      tip: bigint;
      block: ChainBlock;
      hash: BlockHashResult;
      count: number;
      tx: TransactionDetailView;
      reference: ReferenceCheck;
    };

function checkReference(expected: string | undefined, hash: BlockHashResult): ReferenceCheck {
  if (expected === undefined) return "NONE";
  if (hash.status !== "OK") return "UNKNOWN";
  return hash.hash === expected ? "SAME" : "CHANGED";
}

/**
 * The transaction at `position` in the block at `height`, as the node serves
 * that block now. `expectedBlock` is the block hash the reference was made
 * from, if any: the result says whether the block at that height is still the
 * same.
 *
 * @throws {RpcError} the tip or the block could not be read, or the block is malformed.
 */
export async function getTransactionAt(
  height: bigint,
  position: number,
  expectedBlock: string | undefined,
  options: DataOptions = {},
): Promise<TransactionAt> {
  const read = await getBlockWithHash(height, options);
  if (!read.found) return { status: "BLOCK_NOT_FOUND", tip: read.tip };
  const txs = read.block.body.transactions;
  const reference = checkReference(expectedBlock, read.hash);
  if (position >= txs.length) {
    return { status: "POSITION_NOT_FOUND", tip: read.tip, count: txs.length, hash: read.hash, reference };
  }
  return {
    status: "OK",
    tip: read.tip,
    block: read.block,
    hash: read.hash,
    count: txs.length,
    // The one transaction shown is the one hashed.
    tx: { ...transactionView(txs[position], position), hash: canonicalTransactionHash(txs[position]) },
    reference,
  };
}

// ── One transaction, by hash ─────────────────────────────────────────────

/** What a lookup by hash established. Only `INCLUDED` carries a location, and it has been checked. */
export type TransactionLookup =
  | { status: "INCLUDED"; hash: string; height: bigint; position: number; blockHash: string }
  /** The node holds no location for this hash. It says nothing more about the transaction. */
  | { status: "UNKNOWN"; hash: string }
  /** The node answered for another chain than the configured one: nothing in its answer is used. */
  | { status: "OTHER_NETWORK"; hash: string }
  /** The node stated a location, and the blocks it serves do not match it. */
  | { status: "CONTRADICTED"; hash: string }
  /** The node stated a location that could not be checked. */
  | { status: "NOT_VERIFIED"; hash: string; missing: "block-hash" | "transaction-hash" };

/**
 * Where the transaction `hash` is, asked once and then checked independently
 * (RFC 0007 §4.1): the block at the stated height is read, its hash is
 * established as for any block page, and the transaction at the stated position
 * is hashed by the SDK.
 *
 * @throws {ExplorerConfigError} the configured network is malformed, so the
 * node's cannot be compared with it. The node is not asked.
 * @throws {RpcError} the lookup failed, with the node's `reason` if it gave one,
 * or the block it named could not be read. Never a location, and never `UNKNOWN`.
 */
export async function lookupTransaction(hash: string, options: DataOptions = {}): Promise<TransactionLookup> {
  const expected = readExpectedIdentity(options.env);
  const stated = await getTransactionLocation(hash, options);
  if (expected.configured && stated.chain_id !== expected.chainId) return { status: "OTHER_NETWORK", hash };
  if (stated.status === "UNKNOWN") return { status: "UNKNOWN", hash };

  const read = await getBlockWithHash(stated.block_height, options);
  if (!read.found) return { status: "CONTRADICTED", hash };
  if (read.hash.status !== "OK") return { status: "NOT_VERIFIED", hash, missing: "block-hash" };
  if (read.hash.hash !== stated.block_hash) return { status: "CONTRADICTED", hash };
  const tx = read.block.body.transactions.at(stated.position);
  if (tx === undefined) return { status: "CONTRADICTED", hash };
  const derived = canonicalTransactionHash(tx);
  if (derived === null) return { status: "NOT_VERIFIED", hash, missing: "transaction-hash" };
  if (derived !== hash) return { status: "CONTRADICTED", hash };
  return { status: "INCLUDED", hash, height: stated.block_height, position: stated.position, blockHash: stated.block_hash };
}
