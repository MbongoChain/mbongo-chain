/** The largest block height the protocol can represent: `u64::MAX`. */
export const U64_MAX = 18446744073709551615n;

export type HeightInput =
  | { ok: true; height: bigint }
  | { ok: false; reason: "invalid" | "out-of-range" };

/**
 * Reads a block height from user input, exactly.
 *
 * Only ASCII decimal digits are accepted: no sign, space, exponent, fraction,
 * hex prefix or trailing characters, so `12abc` and `1e3` are refused rather
 * than read as 12 and 1. The value is a `bigint`, never a `number`, so every
 * `u64` keeps its digits; anything above `u64::MAX` is out of range.
 */
export function parseHeight(input: string): HeightInput {
  if (!/^[0-9]+$/.test(input)) return { ok: false, reason: "invalid" };
  const digits = input.replace(/^0+(?=[0-9])/, "");
  // u64::MAX has 20 digits: longer input is out of range without building it.
  if (digits.length > 20) return { ok: false, reason: "out-of-range" };
  const height = BigInt(digits);
  if (height > U64_MAX) return { ok: false, reason: "out-of-range" };
  return { ok: true, height };
}
