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
