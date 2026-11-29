/**
 * Server-only operator configuration of the network this Explorer is meant to
 * show. It comes from the environment, never from the node: an endpoint must
 * not choose the network it is checked against (RFC 0006 §7).
 *
 * - `MBONGO_EXPECTED_CHAIN_ID`: the full 32-byte `chain_id`, `0x` and exactly
 *   64 hex characters.
 * - `MBONGO_EXPECTED_GENESIS_HASH`, optional, the same form: the hash of block
 *   0. It needs `MBONGO_EXPECTED_CHAIN_ID` as well.
 *
 * Unset or empty means not configured. Anything else that is not exactly that
 * form is refused: a malformed value is never trusted, nor read as "unset".
 */

const HEX_32 = /^0x[0-9a-fA-F]{64}$/;

export type ExpectedIdentity =
  | { configured: false }
  | { configured: true; chainId: string; genesisHash?: string };

/** A configuration value that is present but not usable. */
export class ExplorerConfigError extends Error {
  constructor(readonly variable: string) {
    super(`${variable} must be 0x followed by exactly 64 hex characters`);
    this.name = "ExplorerConfigError";
  }
}

/**
 * Reads the expected identity, lowercased.
 *
 * @throws {ExplorerConfigError} a value is malformed, or a genesis hash is set
 * without a chain id.
 */
export function readExpectedIdentity(env: Record<string, string | undefined> = process.env): ExpectedIdentity {
  const chainId = env.MBONGO_EXPECTED_CHAIN_ID;
  const genesisHash = env.MBONGO_EXPECTED_GENESIS_HASH;
  const set = (v: string | undefined) => v !== undefined && v !== "";
  if (set(chainId) && !HEX_32.test(chainId!)) throw new ExplorerConfigError("MBONGO_EXPECTED_CHAIN_ID");
  if (set(genesisHash) && !HEX_32.test(genesisHash!)) throw new ExplorerConfigError("MBONGO_EXPECTED_GENESIS_HASH");
  if (!set(chainId)) {
    // A genesis hash alone names no network to verify.
    if (set(genesisHash)) throw new ExplorerConfigError("MBONGO_EXPECTED_CHAIN_ID");
    return { configured: false };
  }
  return set(genesisHash)
    ? { configured: true, chainId: chainId!.toLowerCase(), genesisHash: genesisHash!.toLowerCase() }
    : { configured: true, chainId: chainId!.toLowerCase() };
}
