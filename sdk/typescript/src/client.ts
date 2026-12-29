/**
 * Baseline JSON-RPC client for the Mbongo Chain node.
 *
 * Covers the six methods specified by `docs/specs/rpc_v0.3.md`, which are
 * the six of the frozen `rpc_v0.2.md` with the transaction payload union
 * widened by one variant, and the two methods `rpc_v0.4` adds:
 * `get_chain_info` (RFC 0006 section 7) and `get_transaction_location`
 * (RFC 0007 section 5). Nothing else is exposed: reserved compute
 * methods are unavailable on the node and are not wrapped here. Receipt,
 * anchoring and compute-task helpers live in their own modules and compose
 * this client.
 *
 * ## Exact integers
 *
 * Requests and responses go through `json-exact.ts` rather than
 * `JSON.stringify` and `JSON.parse`. The wire is unchanged — integers remain
 * JSON numbers, method names and shapes are identical — but a `u64` no longer
 * loses digits crossing into JavaScript.
 *
 * The parser hands back every integer token as `bigint`. That is a transport
 * detail, not the public shape: {@link normalizeBlock} and its neighbours map
 * each field to the type its domain calls for, so `error.code` and
 * `receipt.version` stay numbers while `amount`, `nonce`, `height` and
 * `timestamp` stay exact.
 */

import { MbongoChainMismatchError, MbongoRpcError, MbongoTransportError } from "./errors.js";
import { MbongoJsonError, parseExact, stringifyExact } from "./json-exact.js";
import { normalizeAmount, normalizeU64 } from "./numeric.js";
import { CHAIN_ID_BYTES } from "./signing.js";
import type {
  Block,
  BlockBody,
  BlockHeader,
  ChainInfo,
  Hash,
  JSONRPCRequest,
  Transaction,
  TransactionInput,
  TransactionLocation,
  TransactionLocationFailure,
  TransactionPayload,
  WireComputeTask,
  WireReceipt,
} from "./types.js";

/**
 * The exact JSON-RPC method strings served by the node. These are wire
 * values fixed by the frozen spec; the TypeScript method names below are
 * only ergonomics.
 */
export const RPC_METHODS = {
  ping: "ping",
  getBlockHeight: "get_block_height",
  submitTransaction: "submit_transaction",
  produceBlock: "produce_block",
  getLatestBlockHash: "get_latest_block_hash",
  getBlockByHeight: "get_block_by_height",
  getChainInfo: "get_chain_info",
  getTransactionLocation: "get_transaction_location",
} as const;

/**
 * The response fields this client reads.
 *
 * Deliberately not the whole `Response` interface. Naming `Response` would
 * make a consumer's compilation depend on an ambient web-platform declaration
 * — a DOM lib, or `@types/node` — merely to describe a type this package
 * owns. The two members below are exactly the ones {@link MbongoClient}
 * touches.
 */
export interface MbongoFetchResponse {
  readonly status: number;
  text(): Promise<string>;
}

/**
 * The request options this client sends.
 *
 * Exactly the three fields the RPC call sets. `signal`, `credentials` and the
 * rest of `RequestInit` are absent because this client never sets them, and
 * declaring them would reintroduce the ambient dependency these types exist
 * to remove.
 */
export interface MbongoFetchInit {
  method: string;
  headers: Record<string, string>;
  body: string;
}

/**
 * The `fetch` contract {@link MbongoClient} requires.
 *
 * The platform `fetch` satisfies it structurally, so passing
 * `globalThis.fetch` stays valid. It is deliberately narrower than the
 * platform signature: `input` is a `string` because the client only ever
 * sends its own RPC URL, and `init` is required because the client always
 * supplies it — an optional one would force every custom implementation to
 * guard a field that is never missing.
 *
 * Being narrower is a real, accepted trade: code that reads the option back
 * out and requires the full `typeof globalThis.fetch` no longer compiles.
 */
export type MbongoFetch = (
  input: string,
  init: MbongoFetchInit,
) => Promise<MbongoFetchResponse>;

/** Client options. */
export interface MbongoClientOptions {
  /**
   * `fetch` implementation to use. Defaults to the global one. Provided so
   * tests can observe the exact request body without a network.
   */
  fetch?: MbongoFetch;
}

// ── Response normalisation ───────────────────────────────────────────────
//
// The exact parser returns integers as bigint. These functions decide what
// each field becomes in the public API, so parser types never leak.

function fail(path: string, detail: string): never {
  throw new MbongoTransportError(`${path} ${detail}`);
}

function expectObject(path: string, value: unknown): Record<string, unknown> {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    fail(path, `is not an object`);
  }
  return value as Record<string, unknown>;
}

function expectString(path: string, value: unknown): string {
  if (typeof value !== "string") fail(path, `is not a string`);
  return value;
}

/** An exact integer field: the parser produced a bigint, and it stays one. */
function expectBigint(path: string, value: unknown): bigint {
  if (typeof value !== "bigint") {
    fail(path, `is not an integer (got ${typeof value})`);
  }
  return value;
}

/**
 * A bounded integer field that belongs in `number`.
 *
 * Converted only after the bound is checked, so an out-of-range value is
 * reported rather than silently rounded.
 */
function expectBoundedNumber(path: string, value: unknown, max: bigint): number {
  const v = expectBigint(path, value);
  if (v < 0n || v > max) fail(path, `is outside 0..${max}`);
  return Number(v);
}

/**
 * A signed bounded integer field. JSON-RPC error codes are negative
 * (`-32603` and friends), so this is deliberately not the unsigned helper.
 */
function expectSignedNumber(path: string, value: unknown, min: bigint, max: bigint): number {
  const v = expectBigint(path, value);
  if (v < min || v > max) fail(path, `is outside ${min}..${max}`);
  return Number(v);
}

function expectByteArray(path: string, value: unknown): number[] {
  if (!Array.isArray(value)) fail(path, `is not an array`);
  return value.map((b, i) => expectBoundedNumber(`${path}[${i}]`, b, 255n));
}

function normalizeReceipt(path: string, value: unknown): WireReceipt {
  const r = expectObject(path, value);
  return {
    version: expectBoundedNumber(`${path}.version`, r.version, 255n),
    task_id: expectByteArray(`${path}.task_id`, r.task_id),
    input_commitment: expectByteArray(`${path}.input_commitment`, r.input_commitment),
    output_commitment: expectByteArray(`${path}.output_commitment`, r.output_commitment),
    executor: expectString(`${path}.executor`, r.executor),
    metadata: expectByteArray(`${path}.metadata`, r.metadata),
    signature: expectString(`${path}.signature`, r.signature),
  };
}

function normalizeComputeTask(path: string, value: unknown): WireComputeTask {
  const t = expectObject(path, value);
  return {
    version: expectBoundedNumber(`${path}.version`, t.version, 255n),
    submitter: expectString(`${path}.submitter`, t.submitter),
    executor: expectString(`${path}.executor`, t.executor),
    salt: expectByteArray(`${path}.salt`, t.salt),
    input_commitment: expectByteArray(`${path}.input_commitment`, t.input_commitment),
    execution_spec: expectByteArray(`${path}.execution_spec`, t.execution_spec),
  };
}

/**
 * The payload union is closed (`rpc_v0.3` §4.1): `"None"`, `AnchorReceipt`
 * and `ComputeTask`. Anything else fails here rather than being carried as
 * an opaque object — a caller reading a block must not silently receive a
 * payload this package cannot describe.
 */
function normalizePayload(path: string, value: unknown): TransactionPayload {
  if (value === "None") return "None";
  const p = expectObject(path, value);
  if ("AnchorReceipt" in p) {
    return { AnchorReceipt: normalizeReceipt(`${path}.AnchorReceipt`, p.AnchorReceipt) };
  }
  if ("ComputeTask" in p) {
    return { ComputeTask: normalizeComputeTask(`${path}.ComputeTask`, p.ComputeTask) };
  }
  fail(path, `is not a known payload variant`);
}

function normalizeTransaction(path: string, value: unknown): Transaction {
  const t = expectObject(path, value);
  return {
    tx_type: expectString(`${path}.tx_type`, t.tx_type) as Transaction["tx_type"],
    sender: expectString(`${path}.sender`, t.sender),
    receiver: expectString(`${path}.receiver`, t.receiver),
    amount: expectBigint(`${path}.amount`, t.amount),
    nonce: expectBigint(`${path}.nonce`, t.nonce),
    payload: normalizePayload(`${path}.payload`, t.payload),
    signature: expectString(`${path}.signature`, t.signature),
  };
}

function normalizeHeader(path: string, value: unknown): BlockHeader {
  const h = expectObject(path, value);
  return {
    parent_hash: expectString(`${path}.parent_hash`, h.parent_hash),
    state_root: expectString(`${path}.state_root`, h.state_root),
    transactions_root: expectString(`${path}.transactions_root`, h.transactions_root),
    timestamp: expectBigint(`${path}.timestamp`, h.timestamp),
    height: expectBigint(`${path}.height`, h.height),
    producer: expectString(`${path}.producer`, h.producer),
  };
}

function normalizeBlock(path: string, value: unknown): Block {
  const b = expectObject(path, value);
  const body = expectObject(`${path}.body`, b.body);
  if (!Array.isArray(body.transactions)) {
    fail(`${path}.body.transactions`, `is not an array`);
  }
  const transactions = body.transactions.map((tx, i) =>
    normalizeTransaction(`${path}.body.transactions[${i}]`, tx),
  );
  const normalizedBody: BlockBody = { transactions };
  return {
    header: normalizeHeader(`${path}.header`, b.header),
    body: normalizedBody,
    producer_signature: expectString(`${path}.producer_signature`, b.producer_signature),
  };
}

/** `0x` and exactly 64 lowercase hex characters: 32 bytes, the only form accepted. */
const HEX_32 = /^0x[0-9a-f]{64}$/;

function expectHex32(path: string, value: unknown): string {
  const s = expectString(path, value);
  if (!HEX_32.test(s)) fail(path, `is not 0x and 64 lowercase hex characters`);
  return s;
}

const CHAIN_INFO_KEYS = ["authorities", "chain_id", "genesis_hash"];

/**
 * The `get_chain_info` result (RFC 0006 section 7): exactly three keys, each
 * value 32 bytes in `0x` and lowercase hex, and exactly one authority, as
 * `mbongo-genesis:v1` defines. Anything else is refused, not repaired: a
 * truncated identifier, another case, a byte array or an extra key.
 */
function normalizeChainInfo(path: string, value: unknown): ChainInfo {
  const o = expectObject(path, value);
  const keys = Object.keys(o).sort();
  if (keys.length !== CHAIN_INFO_KEYS.length || keys.some((k, i) => k !== CHAIN_INFO_KEYS[i])) {
    fail(path, `does not have exactly the keys ${CHAIN_INFO_KEYS.join(", ")}`);
  }
  const authorities = o.authorities;
  if (!Array.isArray(authorities)) fail(`${path}.authorities`, `is not an array`);
  if (authorities.length !== 1) {
    fail(`${path}.authorities`, `does not hold exactly one authority (mbongo-genesis:v1)`);
  }
  return {
    chain_id: expectHex32(`${path}.chain_id`, o.chain_id),
    genesis_hash: expectHex32(`${path}.genesis_hash`, o.genesis_hash),
    authorities: [expectHex32(`${path}.authorities[0]`, authorities[0])],
  };
}

const U32_MAX = 0xffff_ffffn;
const U64_MAX = 0xffff_ffff_ffff_ffffn;

const LOCATION_KEYS = {
  INCLUDED: ["block_hash", "block_height", "chain_id", "position", "status", "transaction_hash"],
  UNKNOWN: ["chain_id", "status", "transaction_hash"],
} as const;

/**
 * The `get_transaction_location` result (RFC 0007 section 5.3) for the hash
 * that was asked: exactly the keys of its status, and that same hash. Anything
 * else is refused, so an answer about another transaction, or one with a
 * status this package does not know, is never returned as a location.
 */
function normalizeTransactionLocation(
  path: string,
  value: unknown,
  asked: string,
): TransactionLocation {
  const o = expectObject(path, value);
  const status = o.status;
  if (status !== "INCLUDED" && status !== "UNKNOWN") {
    fail(`${path}.status`, `is neither INCLUDED nor UNKNOWN`);
  }
  const expected = LOCATION_KEYS[status];
  const keys = Object.keys(o).sort();
  if (keys.length !== expected.length || keys.some((k, i) => k !== expected[i])) {
    fail(path, `(${status}) does not have exactly the keys ${expected.join(", ")}`);
  }
  const transaction_hash = expectHex32(`${path}.transaction_hash`, o.transaction_hash);
  if (transaction_hash !== asked) {
    fail(`${path}.transaction_hash`, `is not the hash that was asked for`);
  }
  const chain_id = expectHex32(`${path}.chain_id`, o.chain_id);
  if (status === "UNKNOWN") return { status, transaction_hash, chain_id };
  const block_height = expectBigint(`${path}.block_height`, o.block_height);
  if (block_height < 0n || block_height > U64_MAX) {
    fail(`${path}.block_height`, `is outside 0..${U64_MAX}`);
  }
  return {
    status,
    transaction_hash,
    chain_id,
    block_height,
    block_hash: expectHex32(`${path}.block_hash`, o.block_hash),
    position: expectBoundedNumber(`${path}.position`, o.position, U32_MAX),
  };
}

const LOCATION_FAILURES: readonly TransactionLocationFailure[] = [
  "NOT_READY",
  "STORAGE_UNAVAILABLE",
  "INDEX_CORRUPT",
  "INDEX_INCONSISTENT",
];

/**
 * Why {@link MbongoClient.getTransactionLocation} failed, when the node said
 * so: `data.reason` of its `-32603` error. `undefined` for every other error,
 * and for a reason outside the closed set of RFC 0007 section 5.4.
 *
 * No failure means that the transaction is unknown: `UNKNOWN` is a result,
 * never an error.
 */
export function transactionLocationFailure(
  error: unknown,
): TransactionLocationFailure | undefined {
  if (!(error instanceof MbongoRpcError) || error.code !== -32603) return undefined;
  const data = error.data;
  if (data === null || typeof data !== "object") return undefined;
  const reason = (data as Record<string, unknown>).reason;
  return LOCATION_FAILURES.find((r) => r === reason);
}

/** A caller's transaction hash as the wire carries it, checked before any request. */
function requireTransactionHash(hash: unknown): string {
  if (hash instanceof Uint8Array && hash.length === 32) return hex0x(hash);
  if (typeof hash === "string" && HEX_32.test(hash)) return hash;
  throw new RangeError("hash: expected 32 bytes, or 0x and 64 lowercase hex characters");
}

/** A caller's expected 32-byte value, checked before any request is sent. */
function requireExpected32(name: string, value: unknown): Uint8Array {
  if (!(value instanceof Uint8Array) || value.length !== CHAIN_ID_BYTES) {
    throw new RangeError(`${name}: expected ${CHAIN_ID_BYTES} bytes`);
  }
  return value;
}

function hex0x(bytes: Uint8Array): string {
  return `0x${Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("")}`;
}

/** Whether all 32 bytes are equal. Never a prefix. */
function sameBytes(expected: Uint8Array, reported: string): boolean {
  const theirs = reported.slice(2);
  let differ = 0;
  for (let i = 0; i < CHAIN_ID_BYTES; i++) {
    differ |= expected[i] ^ parseInt(theirs.slice(2 * i, 2 * i + 2), 16);
  }
  return differ === 0;
}

/** Converts a caller's transaction into the exact form that goes on the wire. */
function normalizeTransactionInput(tx: TransactionInput): Transaction {
  return {
    ...tx,
    amount: normalizeAmount("transaction.amount", tx.amount),
    nonce: normalizeU64("transaction.nonce", tx.nonce),
  };
}

export class MbongoClient {
  private requestId = 0;
  private readonly fetchImpl: MbongoFetch;

  constructor(
    private readonly rpcUrl: string,
    options: MbongoClientOptions = {},
  ) {
    // The same property off the same object as before; only the typing
    // differs. Reaching `globalThis.fetch` by name would need the ambient
    // declaration this package no longer depends on, so the global is read
    // through the contract it has to satisfy anyway. When the runtime has no
    // `fetch`, this is `undefined` and the first call throws — exactly as it
    // did before.
    this.fetchImpl =
      options.fetch ?? (globalThis as unknown as { fetch: MbongoFetch }).fetch;
  }

  /** Health check. Resolves to the string `"pong"`. */
  async ping(): Promise<string> {
    return expectString("ping result", await this.call(RPC_METHODS.ping));
  }

  /**
   * Current chain height.
   *
   * `u64` on the wire, returned as `bigint` so the whole domain is exact.
   * Always a `bigint`, including for small heights: a type that changed with
   * the value would need a check at every call site.
   */
  async getBlockHeight(): Promise<bigint> {
    return expectBigint(
      "get_block_height result",
      await this.call(RPC_METHODS.getBlockHeight),
    );
  }

  /**
   * Submits an already-signed transaction and resolves to its hex-encoded
   * hash.
   *
   * **This package does not sign.** The caller supplies a complete,
   * correctly signed `Transaction` object; the SDK serialises it as-is. The
   * historical `[signed_tx_hex]` form is not supported, because the node
   * does not accept it.
   *
   * `amount` and `nonce` accept a `bigint` or a safe non-negative `number`.
   * An unsafe number is refused before any network call: it was rounded
   * before this package saw it, and a rounded amount would be settled as a
   * different value than the caller meant.
   */
  async submitTransaction(transaction: TransactionInput): Promise<Hash> {
    const exact = normalizeTransactionInput(transaction);
    return expectString(
      "submit_transaction result",
      await this.call(RPC_METHODS.submitTransaction, exact),
    );
  }

  /**
   * Asks the node to produce a block, and resolves to its hex-encoded hash.
   *
   * Takes no parameters. The node bounds block size itself; that limit is
   * not part of the RPC contract and is not exposed here.
   */
  async produceBlock(): Promise<Hash> {
    return expectString(
      "produce_block result",
      await this.call(RPC_METHODS.produceBlock),
    );
  }

  /** Hex-encoded hash of the block at the current chain tip. */
  async getLatestBlockHash(): Promise<Hash> {
    return expectString(
      "get_latest_block_hash result",
      await this.call(RPC_METHODS.getLatestBlockHash),
    );
  }

  /**
   * Fetches the block at `height`.
   *
   * Accepts a `bigint` or a safe non-negative `number`, and sends the
   * canonical `{"height": N}` object with the height as an exact integer
   * token. The node also tolerates a bare number, but that is an
   * implementation detail of the current runtime rather than contract, so
   * this client never emits it.
   */
  async getBlockByHeight(height: number | bigint): Promise<Block> {
    const exact = normalizeU64("height", height);
    const block = await this.call(RPC_METHODS.getBlockByHeight, { height: exact });
    return normalizeBlock("block", block);
  }

  /**
   * The network the node says it runs (RFC 0006 section 7): its full
   * `chain_id`, the hash of its block 0, and its authority.
   *
   * What a node reports is not a configuration. Compare it with the network
   * you configured, with {@link verifyChain}; never sign for the `chain_id`
   * it returns.
   *
   * @throws {MbongoTransportError} the result is not exactly the three keys,
   * each `0x` and 64 lowercase hex characters, with one authority.
   * @throws {MbongoRpcError} the node answered with an error. `-32601`
   * ({@link MbongoRpcError.isMethodUnavailable}) means it does not serve the
   * method, as a v0.4 node does not; there is no fallback.
   */
  async getChainInfo(): Promise<ChainInfo> {
    return normalizeChainInfo("get_chain_info result", await this.call(RPC_METHODS.getChainInfo));
  }

  /**
   * Checks that the node runs the network the caller configured, and returns
   * what it reported.
   *
   * `expectedChainId` is the caller's own: the `chain_id` of the genesis it
   * means to use, from its configuration, never from a node. All 32 bytes
   * are compared, not the 8-byte prefix that P2P identifiers carry. When
   * `options.genesisHash` is given, the hash of block 0 is compared too.
   *
   * This detects an endpoint on another network. It does not authenticate
   * the endpoint: an endpoint can repeat the right values. A signature stays
   * on its network because it is made for the caller's own `chainId`
   * (RFC 0006 section 2), which this method does not change.
   *
   * @throws {RangeError} `expectedChainId` or `options.genesisHash` is not
   * 32 bytes. Checked before any request is sent.
   * @throws {MbongoChainMismatchError} the node reports another `chain_id`,
   * or another `genesis_hash` when one was given.
   * @throws {MbongoTransportError} the result is malformed.
   * @throws {MbongoRpcError} the node answered with an error, `-32601`
   * included.
   */
  async verifyChain(
    expectedChainId: Uint8Array,
    options: { genesisHash?: Uint8Array } = {},
  ): Promise<ChainInfo> {
    const chainId = requireExpected32("expectedChainId", expectedChainId);
    const genesisHash =
      options.genesisHash === undefined
        ? undefined
        : requireExpected32("options.genesisHash", options.genesisHash);
    const info = await this.getChainInfo();
    if (!sameBytes(chainId, info.chain_id)) {
      throw new MbongoChainMismatchError("chain_id", hex0x(chainId), info.chain_id);
    }
    if (genesisHash !== undefined && !sameBytes(genesisHash, info.genesis_hash)) {
      throw new MbongoChainMismatchError("genesis_hash", hex0x(genesisHash), info.genesis_hash);
    }
    return info;
  }

  /**
   * Where the node says a transaction is, from its hash (RFC 0007 section 5):
   * `INCLUDED` with a block and a position, or `UNKNOWN`.
   *
   * `hash` is the canonical transaction hash: what {@link submitTransaction}
   * resolves to, or the bytes `transactionHash` returns.
   *
   * **Re-verify an `INCLUDED` answer before acting on it** (RFC 0007 section
   * 4.1). This method checks the shape of the answer, and that it is about the
   * hash asked for; it does not read the block. It does not compare
   * `chain_id` with your configuration either.
   *
   * @throws {RangeError} `hash` is not 32 bytes, nor `0x` and 64 lowercase
   * hex characters. Checked before any request is sent.
   * @throws {MbongoRpcError} the node answered with an error.
   * {@link transactionLocationFailure} gives the reason of a `-32603`. `-32601`
   * ({@link MbongoRpcError.isMethodUnavailable}) means the node does not serve
   * the method; there is no fallback. Neither means `UNKNOWN`.
   * @throws {MbongoTransportError} the result is malformed, or is about
   * another hash.
   */
  async getTransactionLocation(hash: Hash | Uint8Array): Promise<TransactionLocation> {
    const asked = requireTransactionHash(hash);
    return normalizeTransactionLocation(
      "get_transaction_location result",
      await this.call(RPC_METHODS.getTransactionLocation, { hash: asked }),
      asked,
    );
  }

  /**
   * Issues one JSON-RPC call and returns the exact-parsed `result`.
   *
   * `params` is omitted entirely when the method takes none, matching the
   * frozen spec rather than sending an empty array.
   *
   * @throws {MbongoTransportError} the host was unreachable, the HTTP status
   * was not successful, or the body was not a well-formed JSON-RPC response.
   * @throws {MbongoRpcError} the node returned a JSON-RPC error object.
   */
  private async call(method: string, params?: unknown): Promise<unknown> {
    const id = ++this.requestId;
    const request: JSONRPCRequest = { jsonrpc: "2.0", id, method };
    if (params !== undefined) {
      request.params = params;
    }

    let response: MbongoFetchResponse;
    try {
      response = await this.fetchImpl(this.rpcUrl, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        // Not JSON.stringify: it cannot serialise a bigint at all.
        body: stringifyExact(request),
      });
    } catch (cause) {
      throw new MbongoTransportError(
        `request to ${this.rpcUrl} failed: ${String(cause)}`,
      );
    }

    let body: unknown;
    try {
      // Not response.json(): it would round every integer past 2^53 - 1
      // before this client could look at it, and the digits are gone by then.
      body = parseExact(await response.text());
    } catch (cause) {
      // A JSON-RPC error is still delivered with a non-2xx status, so the
      // status alone is not the failure; an unparsable body is.
      const detail = cause instanceof MbongoJsonError ? `: ${cause.message}` : "";
      throw new MbongoTransportError(
        `response from ${this.rpcUrl} was not valid JSON${detail}`,
        response.status,
      );
    }

    if (
      body === null ||
      typeof body !== "object" ||
      (body as Record<string, unknown>).jsonrpc !== "2.0"
    ) {
      throw new MbongoTransportError(
        "response is not a JSON-RPC 2.0 object",
        response.status,
      );
    }

    const rpc = body as Record<string, unknown>;
    if ("error" in rpc) {
      const err = expectObject("error", rpc.error);
      throw new MbongoRpcError({
        // i32 on the wire and compared against numeric constants by callers,
        // so it stays a number rather than inheriting the parser's bigint.
        code: expectSignedNumber("error.code", err.code, -2147483648n, 2147483647n),
        message: expectString("error.message", err.message),
        ...(err.data === undefined ? {} : { data: err.data }),
      });
    }
    if (!("result" in rpc)) {
      throw new MbongoTransportError(
        "JSON-RPC response has neither result nor error",
        response.status,
      );
    }
    return rpc.result;
  }
}

