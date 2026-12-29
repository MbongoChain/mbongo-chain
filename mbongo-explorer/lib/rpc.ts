/**
 * The Explorer's only route to the node: server-side, read-only JSON-RPC.
 *
 * - The endpoint is `MBONGO_RPC_URL`, read on the server at request time. It has
 *   no `NEXT_PUBLIC_` prefix, so Next.js never inlines it into a browser bundle.
 *   It should name a node on loopback or a private network: the node's RPC also
 *   serves write methods and has no authentication (SEC-RPC-1, D-2).
 * - Only the six read methods below can be called. Anything else, including
 *   `submit_transaction` and `produce_block`, is refused before any request is
 *   made. There is no browser-facing proxy and no way to pass a method name in.
 * - Every request has a timeout, follows no redirect, and is never cached.
 * - The answer is read as a stream and refused once its decoded bytes pass
 *   `MAX_RPC_RESPONSE_BYTES`, whatever `Content-Length` says.
 * - Integers are read exactly, as `bigint`.
 * - Errors carry a kind, a JSON-RPC code and, for a location lookup, one of the
 *   four reasons RFC 0007 defines; never the node's message text, so nothing
 *   internal can reach a page.
 * - `getTransactionLocation` uses the SDK's client, for its typed and checked
 *   answer. That client is given this file's transport instead of `fetch`, so
 *   every rule above holds for it too.
 */

import {
  MbongoClient,
  MbongoRpcError,
  MbongoTransportError,
  transactionLocationFailure,
  type TransactionLocation,
  type TransactionLocationFailure,
} from "@mbongo/sdk";

import type { Block } from "../types/block";
import { parseExact, stringifyExact, type ExactJson } from "./exact-json";
import { U64_MAX } from "./height";
import { ConcurrencyLimiter, LimiterOverloadedError } from "./limiter";

/** The read methods the Explorer may call. Nothing else is ever sent. */
export const READ_METHODS = Object.freeze([
  "ping",
  "get_block_height",
  "get_latest_block_hash",
  "get_block_by_height",
  "get_chain_info",
  "get_transaction_location",
] as const);

export type ReadMethod = (typeof READ_METHODS)[number];

/** Used when `MBONGO_RPC_URL` is unset: a node on this machine. */
export const DEFAULT_RPC_URL = "http://127.0.0.1:9944";

/** How long one request may take before it is abandoned. */
export const DEFAULT_TIMEOUT_MS = 5_000;

/**
 * The largest answer the Explorer reads: 64 MiB of decoded body bytes.
 *
 * A block reaches a node over P2P in one frame of at most 16 MiB of SCALE
 * (`MAX_FRAME_SIZE`), and its `get_block_by_height` JSON is under 4 times its
 * SCALE size: a byte array element costs at most 4 characters ("255,") for 1
 * byte, and every fixed field less. For the largest block such a frame can
 * carry, the whole JSON-RPC answer is at most 67,104,941 bytes. So every block
 * a reference node can receive, or produce (1000 transactions at most), fits.
 *
 * Not covered: consensus sets no block size, so a producer other than the
 * reference one could store a larger block on its own node. That node's
 * answer for it is refused here as `malformed`, a bounded failure.
 */
export const MAX_RPC_RESPONSE_BYTES = 64 * 1024 * 1024;

/**
 * The largest `get_transaction_location` answer read: 64 KiB. The contract
 * bounds its result at 329 bytes; the margin is for an error's own text.
 */
const MAX_LOCATION_RESPONSE_BYTES = 64 * 1024;

export type RpcFailure =
  /** Not sent: a method outside the allow-list, bad parameters or configuration. */
  | "refused"
  /** The node could not be reached, or answered without a JSON-RPC body. */
  | "unavailable"
  /** No answer within the timeout. */
  | "timeout"
  /** The node answered with a JSON-RPC error object (see `code`). */
  | "rpc-error"
  /** The answer is not the JSON-RPC response this request expects. */
  | "malformed"
  /** Not sent: this process already has as many RPC calls running and waiting as it allows. */
  | "overloaded";

export class RpcError extends Error {
  constructor(
    readonly kind: RpcFailure,
    readonly method: string,
    readonly code?: number,
    /** Why a location lookup failed: one of RFC 0007's four reasons, never other text. */
    readonly reason?: TransactionLocationFailure,
  ) {
    // Deliberately no detail from the node: messages are not contract, and
    // they can carry internal paths or state.
    super(`RPC ${method}: ${kind}${code === undefined ? "" : ` (${code})`}${reason === undefined ? "" : ` ${reason}`}`);
    this.name = "RpcError";
  }
}

export interface RpcOptions {
  /** Overrides `MBONGO_RPC_URL`. */
  url?: string;
  /** Overrides `DEFAULT_TIMEOUT_MS`. */
  timeoutMs?: number;
  /** For tests: a `fetch` to use instead of the global one. */
  fetch?: typeof fetch;
  /** For tests: overrides `MAX_RPC_RESPONSE_BYTES`. */
  maxResponseBytes?: number;
  /** For tests: a limiter to use instead of the process-wide one. */
  limiter?: ConcurrencyLimiter;
}

/**
 * Reads `res`'s body as UTF-8, refusing it once more than `limit` decoded bytes
 * arrive. `fetch` has already undone any `Content-Encoding`, so the count is of
 * the bytes that would be held, not of what crossed the wire.
 *
 * Each chunk is decoded as it arrives and then dropped, so the raw bytes are
 * never held twice. On refusal the reader is cancelled and the request aborted.
 */
async function readBounded(
  res: Response,
  limit: number,
  abort: AbortController,
  timeout: AbortSignal,
  method: string,
): Promise<string> {
  const refuse = (reader?: ReadableStreamDefaultReader<Uint8Array>): never => {
    reader?.cancel().catch(() => {});
    abort.abort();
    throw new RpcError("malformed", method);
  };

  // Without a content coding, Content-Length is the body's own length: an
  // oversized declaration is refused before a byte is read. A smaller or
  // missing one proves nothing, so the bytes are counted regardless.
  const declared = res.headers.get("content-length");
  const coding = res.headers.get("content-encoding")?.trim().toLowerCase();
  if (declared !== null && /^[0-9]+$/.test(declared) && (!coding || coding === "identity")) {
    if (declared.length > 15 || Number(declared) > limit) refuse();
  }
  if (res.body === null) return "";

  const reader = res.body.getReader();
  const decoder = new TextDecoder("utf-8", { fatal: true });
  const parts: string[] = [];
  let received = 0;
  for (;;) {
    let chunk: ReadableStreamReadResult<Uint8Array>;
    try {
      chunk = await reader.read();
    } catch {
      // The stream broke: the timeout fired, or the connection was lost.
      throw new RpcError(timeout.aborted ? "timeout" : "unavailable", method);
    }
    if (chunk.done) break;
    received += chunk.value.byteLength;
    if (received > limit) refuse(reader);
    try {
      parts.push(decoder.decode(chunk.value, { stream: true }));
    } catch {
      refuse(reader); // not UTF-8
    }
  }
  try {
    parts.push(decoder.decode()); // a sequence cut off at the end is not UTF-8 either
  } catch {
    throw new RpcError("malformed", method);
  }
  return parts.join("");
}

const allowed: ReadonlySet<string> = new Set(READ_METHODS);

/**
 * The process-wide limit on RPC calls: 2 running, 8 waiting, the rest refused
 * as `overloaded`. A call keeps its own timeout while it waits, and leaves the
 * queue when that timeout fires. See `lib/limiter.ts` for what this does not
 * protect.
 */
export const RPC_LIMITER = new ConcurrencyLimiter(2, 8);

/**
 * The endpoint calls go to, for keys that must not mix data from two nodes.
 *
 * @throws {RpcError} `refused`: the configured URL is not http or https.
 */
export function rpcEndpoint(options: RpcOptions = {}): string {
  return endpoint("endpoint", options.url);
}

function endpoint(method: string, url: string | undefined): string {
  const raw = url ?? process.env.MBONGO_RPC_URL ?? DEFAULT_RPC_URL;
  let parsed: URL;
  try {
    parsed = new URL(raw);
  } catch {
    throw new RpcError("refused", method);
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    throw new RpcError("refused", method);
  }
  return `${raw.replace(/\/+$/, "")}/rpc`;
}

let nextId = 1;

/**
 * Sends one JSON-RPC request and returns the response object it gets, with the
 * text it was read from. Every request the Explorer makes goes through here.
 *
 * `request` builds the body, once the method has been checked.
 *
 * @throws {RpcError} as {@link rpcCall}, except `rpc-error`: a JSON-RPC error
 * object is returned like any other response.
 */
async function exchange(
  method: ReadMethod,
  request: () => { id: bigint; body: string },
  options: RpcOptions,
): Promise<{ status: number; text: string; response: { [key: string]: ExactJson } }> {
  // The type allows only read methods; this holds at runtime too, whatever a
  // caller casts.
  if (typeof method !== "string" || !allowed.has(method)) {
    throw new RpcError("refused", String(method));
  }
  if (typeof window !== "undefined") throw new RpcError("refused", method);
  const target = endpoint(method, options.url);
  const timeoutMs = options.timeoutMs ?? DEFAULT_TIMEOUT_MS;
  const doFetch = options.fetch ?? fetch;
  const { id, body } = request();

  const limit = options.maxResponseBytes ?? MAX_RPC_RESPONSE_BYTES;
  // One signal for the whole exchange, headers and body: the timeout, or this
  // function giving up on an answer it refuses.
  const timeout = AbortSignal.timeout(timeoutMs);
  const abort = new AbortController();
  const signal = AbortSignal.any([timeout, abort.signal]);

  // A slot first: the timeout already runs, so a call that waits too long
  // leaves the queue as a timeout.
  let release: () => void;
  try {
    release = await (options.limiter ?? RPC_LIMITER).acquire(signal);
  } catch (err) {
    if (err instanceof LimiterOverloadedError) throw new RpcError("overloaded", method);
    throw new RpcError(timeout.aborted ? "timeout" : "unavailable", method);
  }

  let res: Response;
  let text: string;
  try {
    res = await doFetch(target, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body,
      cache: "no-store",
      redirect: "error",
      signal,
    });
  } catch {
    release();
    throw new RpcError(timeout.aborted ? "timeout" : "unavailable", method);
  }
  try {
    // The slot is held while the body is read: that is when memory is used.
    text = await readBounded(res, limit, abort, timeout, method);
  } finally {
    release();
  }
  const status = res.status;

  let response: ExactJson;
  try {
    response = parseExact(text);
  } catch {
    // A non-2xx answer without JSON is a node or proxy failure, not a reply.
    throw new RpcError(status >= 200 && status < 300 ? "malformed" : "unavailable", method);
  }
  if (response === null || typeof response !== "object" || Array.isArray(response)) {
    throw new RpcError("malformed", method);
  }
  if (response.jsonrpc !== "2.0" || response.id !== id) {
    throw new RpcError("malformed", method);
  }
  return { status, text, response };
}

/**
 * Calls one allow-listed read method and returns its exact `result`.
 *
 * @throws {RpcError} `refused` before any request for a method outside
 * {@link READ_METHODS}, and `overloaded` when this process has too many calls
 * running and waiting; otherwise `unavailable`, `timeout`, `rpc-error` or
 * `malformed`.
 */
export async function rpcCall(
  method: ReadMethod,
  params?: { [key: string]: ExactJson },
  options: RpcOptions = {},
): Promise<ExactJson> {
  const { response } = await exchange(
    method,
    () => {
      const id = nextId++;
      const body = stringifyExact(
        params === undefined
          ? { jsonrpc: "2.0", method, id }
          : { jsonrpc: "2.0", method, params, id },
      );
      return { id: BigInt(id), body };
    },
    options,
  );
  if ("error" in response) {
    const error = response.error;
    const code =
      error !== null && typeof error === "object" && !Array.isArray(error) && typeof error.code === "bigint"
        ? error.code
        : undefined;
    throw new RpcError(
      "rpc-error",
      method,
      code !== undefined && code >= -2147483648n && code <= 2147483647n ? Number(code) : undefined,
    );
  }
  if (!("result" in response)) throw new RpcError("malformed", method);
  return response.result;
}

const isObject = (v: ExactJson): v is { [key: string]: ExactJson } =>
  v !== null && typeof v === "object" && !Array.isArray(v);

const isU64 = (v: ExactJson): v is bigint => typeof v === "bigint" && v >= 0n && v <= U64_MAX;

const HASH = /^0x[0-9a-f]{64}$/;

/** Health check: the node answers `"pong"`. */
export async function ping(options?: RpcOptions): Promise<string> {
  const result = await rpcCall("ping", undefined, options);
  if (typeof result !== "string") throw new RpcError("malformed", "ping");
  return result;
}

/** The height of the chain tip, exactly. */
export async function getBlockHeight(options?: RpcOptions): Promise<bigint> {
  const result = await rpcCall("get_block_height", undefined, options);
  if (!isU64(result)) throw new RpcError("malformed", "get_block_height");
  return result;
}

/** The hash of the block at the chain tip. */
export async function getLatestBlockHash(options?: RpcOptions): Promise<string> {
  const result = await rpcCall("get_latest_block_hash", undefined, options);
  if (typeof result !== "string" || !HASH.test(result)) {
    throw new RpcError("malformed", "get_latest_block_hash");
  }
  return result;
}

/**
 * The block at `height`, as the node serves it. `height` is sent as its exact
 * digits. Heights and timestamps come back as `bigint`.
 */
export async function getBlockByHeight(height: bigint, options?: RpcOptions): Promise<Block> {
  if (typeof height !== "bigint" || height < 0n || height > U64_MAX) {
    throw new RpcError("refused", "get_block_by_height");
  }
  const result = await rpcCall("get_block_by_height", { height }, options);
  const header = isObject(result) ? result.header : null;
  const body = isObject(result) ? result.body : null;
  if (
    !isObject(result) ||
    !isObject(header) ||
    !isObject(body) ||
    typeof header.parent_hash !== "string" ||
    typeof header.state_root !== "string" ||
    typeof header.transactions_root !== "string" ||
    !isU64(header.timestamp) ||
    !isU64(header.height) ||
    !Array.isArray(body.transactions)
  ) {
    throw new RpcError("malformed", "get_block_by_height");
  }
  return result as unknown as Block;
}

/**
 * Where the node says a transaction is (RFC 0007 §5): `INCLUDED` with a block
 * and a position, or `UNKNOWN`. The node's statement only: nothing may be shown
 * from it before `lookupTransaction` (lib/transactions.ts) has checked it.
 *
 * The SDK's client builds the request and checks the answer; the request itself
 * goes through {@link exchange}.
 *
 * @throws {RpcError} as {@link rpcCall}. An `rpc-error` carries the node's
 * `reason` when it is one of the four the contract defines.
 */
export async function getTransactionLocation(hash: string, options: RpcOptions = {}): Promise<TransactionLocation> {
  const method = "get_transaction_location";
  if (typeof hash !== "string" || !HASH.test(hash)) throw new RpcError("refused", method);
  // The SDK reports any failure of its transport as one kind of error; the
  // original is kept here, so a timeout is still told from a malformed answer.
  let failure: RpcError | undefined;
  const client = new MbongoClient(endpoint(method, options.url), {
    fetch: async (_url, init) => {
      try {
        const { status, text } = await exchange(
          method,
          () => {
            const sent = parseExact(init.body);
            if (!isObject(sent) || sent.method !== method || typeof sent.id !== "bigint") {
              throw new RpcError("refused", method);
            }
            return { id: sent.id, body: init.body };
          },
          { ...options, maxResponseBytes: options.maxResponseBytes ?? MAX_LOCATION_RESPONSE_BYTES },
        );
        return { status, text: async () => text };
      } catch (err) {
        if (err instanceof RpcError) failure = err;
        throw err;
      }
    },
  });
  try {
    return await client.getTransactionLocation(hash);
  } catch (err) {
    if (failure !== undefined) throw failure;
    if (err instanceof MbongoRpcError) {
      throw new RpcError("rpc-error", method, err.code, transactionLocationFailure(err));
    }
    // An answer the SDK refused: not a location, or about another hash.
    if (err instanceof MbongoTransportError) throw new RpcError("malformed", method);
    throw err;
  }
}

/** The network the node says it runs (RFC 0006 §7). Not yet shown by the UI. */
export async function getChainInfo(
  options?: RpcOptions,
): Promise<{ chain_id: string; genesis_hash: string; authorities: string[] }> {
  const result = await rpcCall("get_chain_info", undefined, options);
  if (
    !isObject(result) ||
    typeof result.chain_id !== "string" ||
    !HASH.test(result.chain_id) ||
    typeof result.genesis_hash !== "string" ||
    !HASH.test(result.genesis_hash) ||
    !Array.isArray(result.authorities) ||
    !result.authorities.every((a) => typeof a === "string" && HASH.test(a))
  ) {
    throw new RpcError("malformed", "get_chain_info");
  }
  return result as { chain_id: string; genesis_hash: string; authorities: string[] };
}
