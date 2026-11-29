/** The latest instant `Date` can show: 8.64e15 ms after the epoch, in seconds. */
const MAX_DATE_SECONDS = 8_640_000_000_000n;

/**
 * A block timestamp, in seconds since the epoch, as UTC text. Timestamp 0 is
 * the genesis block. A value too large for `Date` is shown as its digits rather
 * than wrapped or rounded.
 */
export function formatTimestamp(seconds: bigint): string {
  if (seconds === 0n) return "genesis";
  if (seconds > MAX_DATE_SECONDS) return `${seconds} s (beyond the displayable range)`;
  return new Date(Number(seconds) * 1000).toISOString().replace("T", " ").replace(".000Z", " UTC");
}

/** A `u64` or `u128` as its exact decimal digits. Never through `number`. */
export function formatInteger(value: bigint): string {
  return value.toString();
}

/** A `0x` hash or address shortened for display: `0x12345678…9abcdef0`. */
export function shortHash(hash: string): string {
  return hash.length <= 20 ? hash : `${hash.slice(0, 10)}…${hash.slice(-8)}`;
}
