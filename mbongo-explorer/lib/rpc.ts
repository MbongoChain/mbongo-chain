/**
 * The Explorer's only route to the node: server-side, read-only JSON-RPC.
 *
 * - The endpoint is `MBONGO_RPC_URL`, read on the server at request time. It has
 *   no `NEXT_PUBLIC_` prefix, so Next.js never inlines it into a browser bundle.
 *   It should name a node on loopback or a private network: the node's RPC also
 *   serves write methods and has no authentication (SEC-RPC-1, D-2).
 * - Only the five read methods below can be called. Anything else, including
 *   `submit_transaction` and `produce_block`, is refused before any request is
 *   made. There is no browser-facing proxy and no way to pass a method name in.
 * - Every request has a timeout, follows no redirect, and is never cached.
 * - Integers are read exactly, as `bigint`.
 * - Errors carry a kind and a JSON-RPC code, never the node's message text, so
 *   nothing internal can reach a page.
 */

import type { Block } from "../types/block";
import { parseExact, stringifyExact, type ExactJson } from "./exact-json";
import { U64_MAX } from "./height";

/** The read methods the Explorer may call. Nothing else is ever sent. */
export const READ_METHODS = Object.freeze([
  "ping",
  "get_block_height",
  "get_latest_block_hash",
  "get_block_by_height",
  "get_chain_info",
] as const);

export type ReadMethod = (typeof READ_METHODS)[number];

/** Used when `MBONGO_RPC_URL` is unset: a node on this machine. */
export const DEFAULT_RPC_URL = "http://127.0.0.1:9944";

/** How long one request may take before it is abandoned. */
export const DEFAULT_TIMEOUT_MS = 5_000;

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
  | "malformed";

export class RpcError extends Error {
  constructor(
    readonly kind: RpcFailure,
    readonly method: string,
    readonly code?: number,
  ) {
    // Deliberately no detail from the node: messages are not contract, and
    // they can carry internal paths or state.
    super(`RPC ${method}: ${kind}${code === undefined ? "" : ` (${code})`}`);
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
}

const allowed: ReadonlySet<string> = new Set(READ_METHODS);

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
 * Calls one allow-listed read method and returns its exact `result`.
 *
 * @throws {RpcError} `refused` before any request for a method outside
 * {@link READ_METHODS}; otherwise `unavailable`, `timeout`, `rpc-error` or
 * `malformed`.
 */
export async function rpcCall(
  method: ReadMethod,
  params?: { [key: string]: ExactJson },
  options: RpcOptions = {},
): Promise<ExactJson> {
  // The type allows only read methods; this holds at runtime too, whatever a
  // caller casts.
  if (typeof method !== "string" || !allowed.has(method)) {
    throw new RpcError("refused", String(method));
  }
  if (typeof window !== "undefined") throw new RpcError("refused", method);
  const target = endpoint(method, options.url);
  const timeoutMs = options.timeoutMs ?? DEFAULT_TIMEOUT_MS;
  const doFetch = options.fetch ?? fetch;
  const id = nextId++;
  const body = stringifyExact(
    params === undefined
      ? { jsonrpc: "2.0", method, id }
      : { jsonrpc: "2.0", method, params, id },
  );

  let text: string;
  let status: number;
  try {
    const res = await doFetch(target, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body,
      cache: "no-store",
      redirect: "error",
      signal: AbortSignal.timeout(timeoutMs),
    });
    status = res.status;
    text = await res.text();
  } catch (err) {
    const name = (err as { name?: string } | null)?.name;
    throw new RpcError(name === "TimeoutError" || name === "AbortError" ? "timeout" : "unavailable", method);
  }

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
  if (response.jsonrpc !== "2.0" || response.id !== BigInt(id)) {
    throw new RpcError("malformed", method);
  }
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
