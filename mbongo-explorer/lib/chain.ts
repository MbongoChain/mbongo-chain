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
 */

import { ExplorerConfigError, readExpectedIdentity } from "./config";
import { getChainInfo, RpcError, type RpcFailure, type RpcOptions } from "./rpc";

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
}

export async function getChainIdentityStatus(options: ChainOptions = {}): Promise<ChainIdentityStatus> {
  let expected;
  try {
    expected = readExpectedIdentity(options.env);
  } catch (err) {
    if (err instanceof ExplorerConfigError) return { status: "MISCONFIGURED", variable: err.variable };
    throw err;
  }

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
