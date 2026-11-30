/**
 * Is the node the network the operator configured? A typed answer for EXP-2's
 * network badge; this layer renders nothing.
 *
 * - `VERIFIED`: the node's `chain_id` (and genesis hash, if configured) are the
 *   configured ones, all 32 bytes compared.
 * - `MISMATCH`: they differ. The node runs another network.
 * - `UNVERIFIED`: nothing is configured. What the node reports is shown as
 *   reported, never as trusted.
 * - `UNAVAILABLE`: the node gave no valid chain information (an RPC failure).
 * - `MISCONFIGURED`: the configuration itself is malformed, so nothing can be
 *   verified. The node is not asked.
 *
 * Only `get_chain_info`, an allow-listed read method, is called. A network
 * failure is `UNAVAILABLE` and never `MISMATCH`: a wrong network and an
 * unreachable one are different facts.
 *
 * Cache. `VERIFIED` and `UNVERIFIED` answers are kept for at most 2 s, keyed
 * by the endpoint and the configured identity, so two nodes or two
 * configurations never share an answer. `MISMATCH`, `UNAVAILABLE` and
 * `MISCONFIGURED` are never stored: each request asks again.
 *
 * Single flight. Concurrent cache misses for the same key share one lookup:
 * one `get_chain_info` call, holding one limiter slot, whose answer every
 * caller receives, and which alone stores a `VERIFIED` or `UNVERIFIED`
 * answer. The registry belongs to the cache, so the key, and the isolation of
 * endpoints and configured identities, are the cache's. An entry is removed
 * as soon as its lookup settles, whatever the outcome, so a lookup that
 * failed is asked again by the next call. The lookup is bounded by the RPC
 * timeout; callers have no cancellation of their own, so none can abandon a
 * lookup another caller still waits for. At most `maxEntries` lookups (the
 * cache's own bound, 32) are in flight at once; past that, a call is
 * `UNAVAILABLE` (`overloaded`) and asks nothing. Callers sharing a cache are
 * expected to share the RPC options (in production, the defaults): the first
 * caller's options carry the shared lookup.
 */

import { BoundedCache, DEFAULT_CACHE_LIMITS } from "./cache";
import { ExplorerConfigError, readExpectedIdentity } from "./config";
import { getChainInfo, rpcEndpoint, RpcError, type RpcFailure, type RpcOptions } from "./rpc";

export interface ReportedChain {
  chainId: string;
  genesisHash: string;
  authorities: string[];
}

export type ChainIdentityStatus =
  | ({ status: "VERIFIED"; genesisChecked: boolean } & ReportedChain)
  | { status: "MISMATCH"; field: "chain_id" | "genesis_hash"; expected: string; reported: string }
  | ({ status: "UNVERIFIED" } & ReportedChain)
  | { status: "UNAVAILABLE"; reason: RpcFailure }
  | { status: "MISCONFIGURED"; variable: string };

export interface ChainOptions extends RpcOptions {
  /** For tests: the environment to read instead of `process.env`. */
  env?: Record<string, string | undefined>;
  /** For tests: the cache to use instead of the process-wide one. */
  cache?: BoundedCache<ChainIdentityStatus>;
}

const identityCache = new BoundedCache<ChainIdentityStatus>(DEFAULT_CACHE_LIMITS);

/** Lookups in flight, per cache: the single-flight registry. */
const inFlightByCache = new WeakMap<BoundedCache<ChainIdentityStatus>, Map<string, Promise<ChainIdentityStatus>>>();

export async function getChainIdentityStatus(options: ChainOptions = {}): Promise<ChainIdentityStatus> {
  let expected;
  try {
    expected = readExpectedIdentity(options.env);
  } catch (err) {
    if (err instanceof ExplorerConfigError) return { status: "MISCONFIGURED", variable: err.variable };
    throw err;
  }

  let key: string;
  try {
    key = [
      rpcEndpoint(options),
      expected.configured ? expected.chainId : "",
      expected.configured ? (expected.genesisHash ?? "") : "",
      "identity",
    ].join("|");
  } catch (err) {
    if (err instanceof RpcError) return { status: "UNAVAILABLE", reason: err.kind };
    throw err;
  }
  const cache = options.cache ?? identityCache;
  const hit = cache.get(key);
  if (hit !== undefined) return hit;

  let inFlight = inFlightByCache.get(cache);
  if (inFlight === undefined) {
    inFlight = new Map();
    inFlightByCache.set(cache, inFlight);
  }
  const pending = inFlight.get(key);
  if (pending !== undefined) return pending;
  if (inFlight.size >= cache.limits.maxEntries) return { status: "UNAVAILABLE", reason: "overloaded" };

  const registry = inFlight;
  const lookup = askNode(expected, options).then((status) => {
    if (status.status === "VERIFIED" || status.status === "UNVERIFIED") {
      // 32-byte hex strings: a few hundred bytes, whatever the authority count.
      cache.set(key, status, 256 + 80 * status.authorities.length);
    }
    return status;
  });
  registry.set(key, lookup);
  // Removed once settled, on success or failure. Both outcomes are handled
  // here, so this cleanup never leaves a rejection unhandled; each caller
  // still receives the lookup's own outcome.
  const settle = () => {
    if (registry.get(key) === lookup) registry.delete(key);
  };
  lookup.then(settle, settle);
  return lookup;
}

/** For tests: lookups now in flight for `cache` (the process-wide one by default). */
export function identityLookupsInFlight(cache: BoundedCache<ChainIdentityStatus> = identityCache): number {
  return inFlightByCache.get(cache)?.size ?? 0;
}

async function askNode(
  expected: ReturnType<typeof readExpectedIdentity>,
  options: ChainOptions,
): Promise<ChainIdentityStatus> {
  let info;
  try {
    info = await getChainInfo(options);
  } catch (err) {
    if (err instanceof RpcError) return { status: "UNAVAILABLE", reason: err.kind };
    throw err;
  }
  const reported: ReportedChain = {
    chainId: info.chain_id,
    genesisHash: info.genesis_hash,
    authorities: [...info.authorities],
  };

  if (!expected.configured) return { status: "UNVERIFIED", ...reported };
  // Both sides are validated 0x + 64 lowercase hex: equal strings are equal bytes.
  if (reported.chainId !== expected.chainId) {
    return { status: "MISMATCH", field: "chain_id", expected: expected.chainId, reported: reported.chainId };
  }
  if (expected.genesisHash !== undefined && reported.genesisHash !== expected.genesisHash) {
    return { status: "MISMATCH", field: "genesis_hash", expected: expected.genesisHash, reported: reported.genesisHash };
  }
  return { status: "VERIFIED", genesisChecked: expected.genesisHash !== undefined, ...reported };
}
