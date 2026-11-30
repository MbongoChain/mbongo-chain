/**
 * The canonical transaction hash of any transaction, from its wire form.
 *
 * `transactionHash(tx)` is `BLAKE3(SCALE(tx))`: the full signed encoding,
 * signature included, with no domain tag. It is the value the node computes
 * for every transaction (`compute_tx_hash` in
 * `crates/mbongo-node/src/backend.rs`), the value `submit_transaction`
 * returns, and the value `docs/specs/PROTOCOL_LOCK_v0.4.md` freezes.
 *
 * It encodes **the transaction's own fields**, whatever they are: type,
 * sender, receiver, the full `u128` amount, the full `u64` nonce, the payload
 * and the 64-byte signature. The typed `computeTaskTransactionHash` and
 * `anchorReceiptTransactionHash` take a transaction this package built, in
 * which consensus pins sender, receiver and amount; this function takes a
 * transaction as a node returned it, and pins nothing.
 *
 * ## What it is not
 *
 * - **Not a validity check.** It does not verify the signature, the nonce,
 *   the balance or any consensus rule. A transaction the node would refuse
 *   still has a hash, and a 64-byte signature that verifies for nothing
 *   still hashes deterministically.
 * - **Not the task identity.** `computeTaskId(task)` covers the task alone,
 *   under its own domain tag.
 * - **Not a block hash** and not a block's `transactions_root`.
 *
 * ## Fail closed
 *
 * Every field is checked before anything is encoded. Malformed hex, a wrong
 * width, an unknown type or payload variant, an out-of-range integer, and a
 * payload version this package does not implement all throw. Nothing is
 * truncated, defaulted or guessed, and no partial hash is ever returned.
 *
 * Correctness is checked against the shared fixtures Rust also reads:
 * `test-vectors/transaction/nonce-boundary-v2.json`,
 * `test-vectors/transaction/anchor-receipt-v2.json`,
 * `test-vectors/compute-task/compute-task-v2.json`,
 * `test-vectors/compute-task/anchor-binding-v2.json` and
 * `test-vectors/rpc/compute-task-rpc-v3.json`.
 */

import { blake3 } from "@noble/hashes/blake3.js";

import { encodeComputeTask, wireComputeTaskToComputeTask } from "./compute-task.js";
import { MbongoComputeTaskError, MbongoNumericRangeError, MbongoReceiptError } from "./errors.js";
import { U128_MAX, U64_MAX } from "./numeric.js";
import { encodeReceipt } from "./receipt.js";
import { wireReceiptToReceipt } from "./retrieval.js";
import type { Transaction, WireComputeTask, WireReceipt } from "./types.js";

const ADDRESS_BYTES = 32;
const SIGNATURE_BYTES = 64;
const AMOUNT_BYTES = 16;
const NONCE_BYTES = 8;

/** `TransactionType`, from its pinned `#[codec(index = n)]` values. */
function txTypeIndex(txType: unknown): number {
  switch (txType) {
    case "Transfer":
      return 0x00;
    case "ComputeTask":
      return 0x01;
    case "Stake":
      return 0x02;
    case "AnchorReceipt":
      return 0x03;
    default:
      throw new TypeError(`transaction.tx_type: unknown transaction type ${describe(txType)}`);
  }
}

/** `TransactionPayload`, from its pinned `#[codec(index = n)]` values. */
const PAYLOAD_NONE = 0x00;
const PAYLOAD_ANCHOR_RECEIPT = 0x01;
const PAYLOAD_COMPUTE_TASK = 0x02;

function describe(value: unknown): string {
  return typeof value === "string" ? JSON.stringify(value) : typeof value;
}

/** A `0x`-prefixed, lowercase hex string of exactly `length` bytes. */
function hexField(field: string, value: unknown, length: number): Uint8Array {
  if (typeof value !== "string") {
    throw new TypeError(`${field}: expected a hex string, got ${typeof value}`);
  }
  if (!value.startsWith("0x")) {
    throw new TypeError(`${field}: expected a 0x-prefixed hex string`);
  }
  const body = value.slice(2);
  if (body.length !== length * 2) {
    throw new TypeError(
      `${field}: expected exactly ${length} bytes (${length * 2} hex characters), got ${body.length} hex characters`,
    );
  }
  if (!/^[0-9a-f]*$/.test(body)) {
    throw new TypeError(`${field}: expected lowercase hexadecimal characters`);
  }
  const out = new Uint8Array(length);
  for (let i = 0; i < length; i++) {
    out[i] = Number.parseInt(body.slice(i * 2, i * 2 + 2), 16);
  }
  return out;
}

/**
 * A fixed-width little-endian unsigned integer, as SCALE encodes `u64` and
 * `u128`: never compact. The value must be a `bigint` already inside the
 * field's domain; nothing is truncated or rounded.
 */
function unsignedField(field: string, value: unknown, max: bigint, bytes: number): Uint8Array {
  if (typeof value !== "bigint") {
    throw new TypeError(`${field}: expected a bigint, got ${typeof value}`);
  }
  if (value < 0n) {
    throw new MbongoNumericRangeError(field, value, "is negative");
  }
  if (value > max) {
    throw new MbongoNumericRangeError(field, value, `exceeds the maximum for this field (${max})`);
  }
  const out = new Uint8Array(bytes);
  let v = value;
  for (let i = 0; i < bytes; i++) {
    out[i] = Number(v & 0xffn);
    v >>= 8n;
  }
  return out;
}

/** Re-raises a payload decoding error with the field's full path, same class. */
function withPath(prefix: string, err: unknown): unknown {
  if (err instanceof MbongoComputeTaskError) {
    return new MbongoComputeTaskError(
      `${prefix}.${err.field}`,
      err.message.slice(err.field.length + 2),
    );
  }
  if (err instanceof MbongoReceiptError) {
    return new MbongoReceiptError(`${prefix}.${err.field}`, err.message.slice(err.field.length + 2));
  }
  return err;
}

/**
 * The payload variant's index followed by its canonical bytes. A receipt and
 * a task are decoded through the package's own converters and encoded by its
 * own encoders, so a version they do not implement is refused here as well.
 */
function encodePayload(payload: unknown): Uint8Array {
  if (payload === "None") {
    return Uint8Array.of(PAYLOAD_NONE);
  }
  if (payload === null || typeof payload !== "object" || Array.isArray(payload)) {
    throw new TypeError(
      `transaction.payload: expected "None" or a single-key payload object, got ${describe(payload)}`,
    );
  }
  const keys = Object.keys(payload);
  if (keys.length !== 1) {
    throw new TypeError(
      `transaction.payload: expected exactly one payload variant, got ${keys.length} keys`,
    );
  }
  const variant = keys[0]!;
  const body: unknown = (payload as Record<string, unknown>)[variant];
  if (variant === "AnchorReceipt") {
    const field = "transaction.payload.AnchorReceipt";
    let bytes: Uint8Array;
    try {
      bytes = encodeReceipt(wireReceiptToReceipt(body as WireReceipt));
    } catch (err) {
      throw withPath(field, err);
    }
    return concat([Uint8Array.of(PAYLOAD_ANCHOR_RECEIPT), bytes]);
  }
  if (variant === "ComputeTask") {
    const field = "transaction.payload.ComputeTask";
    let bytes: Uint8Array;
    try {
      bytes = encodeComputeTask(wireComputeTaskToComputeTask(body as WireComputeTask));
    } catch (err) {
      throw withPath(field, err);
    }
    return concat([Uint8Array.of(PAYLOAD_COMPUTE_TASK), bytes]);
  }
  throw new TypeError(`transaction.payload: unknown payload variant ${JSON.stringify(variant)}`);
}

function concat(parts: Uint8Array[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

/**
 * The full canonical SCALE encoding of a transaction, signature included:
 *
 * ```
 * tx_type[1] || sender[32] || receiver[32] || amount_u128_le[16]
 *            || nonce_u64_le[8] || payload || signature[64]
 * ```
 *
 * where `payload` is `0x00`, `0x01 || receipt bytes` or
 * `0x02 || task bytes`. Internal: the package exports only
 * {@link transactionHash}.
 *
 * Never mutates its input.
 *
 * @throws {TypeError} the transaction is not an object; a hex field is
 * malformed or the wrong width; `amount` or `nonce` is not a `bigint`; or the
 * type or payload variant is unknown.
 * @throws {MbongoNumericRangeError} `amount` is outside `0 ..= u128::MAX`, or
 * `nonce` outside `0 ..= u64::MAX`.
 * @throws {MbongoComputeTaskError} a `ComputeTask` payload is malformed, has
 * an unsupported version, or exceeds the `execution_spec` bound.
 * @throws {MbongoReceiptError} an `AnchorReceipt` payload is malformed, has
 * an unsupported version, or exceeds the metadata bound.
 */
export function encodeTransaction(tx: Transaction): Uint8Array {
  if (tx === null || typeof tx !== "object" || Array.isArray(tx)) {
    throw new TypeError(`transaction: expected an object, got ${typeof tx}`);
  }
  // Every field is decoded before any byte is assembled, in the canonical
  // order, so the first malformed field is the one reported.
  const txType = txTypeIndex(tx.tx_type);
  const sender = hexField("transaction.sender", tx.sender, ADDRESS_BYTES);
  const receiver = hexField("transaction.receiver", tx.receiver, ADDRESS_BYTES);
  const amount = unsignedField("transaction.amount", tx.amount, U128_MAX, AMOUNT_BYTES);
  const nonce = unsignedField("transaction.nonce", tx.nonce, U64_MAX, NONCE_BYTES);
  const payload = encodePayload(tx.payload);
  const signature = hexField("transaction.signature", tx.signature, SIGNATURE_BYTES);
  return concat([Uint8Array.of(txType), sender, receiver, amount, nonce, payload, signature]);
}

/**
 * The canonical transaction hash: `BLAKE3` over the full SCALE encoding of
 * the transaction, **signature included**, with no domain tag — the value
 * the node computes and `submit_transaction` returns (Protocol Lock v0.4).
 *
 * Takes the wire {@link Transaction} exactly as `getBlockByHeight` returns
 * it, and encodes its own fields. Use it to name any transaction you read
 * from a block. For a transaction you built and signed with this package,
 * `computeTaskTransactionHash` and `anchorReceiptTransactionHash` give the
 * same value.
 *
 * Computes a hash; verifies nothing. The signature is not checked, and no
 * consensus rule is applied: changing any byte of any field, the signature
 * included, changes the result.
 *
 * Supported payloads are `"None"`, receipt version 1 and compute task
 * version 1. Anything else throws rather than produce a hash for rules this
 * package does not implement.
 *
 * @returns 32 bytes.
 * @throws as `encodeTransaction`: a `TypeError` for a malformed field or an
 * unknown variant, a `MbongoNumericRangeError` for an out-of-range `amount`
 * or `nonce`, and a `MbongoComputeTaskError` or `MbongoReceiptError` for a
 * payload that cannot be canonically encoded.
 */
export function transactionHash(tx: Transaction): Uint8Array {
  return blake3(encodeTransaction(tx));
}
