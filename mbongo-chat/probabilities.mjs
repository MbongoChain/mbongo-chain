// `mbongo-token-probabilities:v1`: the digest of how probable the model found each token it wrote, and its five likeliest choices.
// runner.mjs puts it in the signed answer, in an environment that declares this format. Rules and limits:
// docs/architecture/INDEPENDENT_VERIFICATION.md
//
// The format fits any engine that gives the bytes of these tokens and the logarithm of their probability, and promises the SAME
// NUMBERS each time. One that promises only close numbers needs another format, with a rule to compare them. Nothing is rounded.
import { createHash } from "node:crypto";
import { canonical } from "./canonical.mjs";

export const PROBABILITIES = "mbongo-token-probabilities:v1";
/** The choices beside the token itself. Alone, a token that the model is sure of often has the same number in another computation. */
export const LIKELIEST = 5;
const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");
const check = (condition) => { if (!condition) throw new Error("the engine gave no usable probabilities"); };

/** The length of the token's bytes (4 bytes), those bytes, and its log probability (IEEE 754 binary64). Big-endian. */
function record({ bytes, logprob }) {
  check(Array.isArray(bytes) && bytes.every((b) => Number.isInteger(b) && b >= 0 && b < 256) && Number.isFinite(logprob) && logprob <= 0);
  const out = Buffer.alloc(bytes.length + 12);
  out.writeUInt32BE(bytes.length);
  out.set(bytes, 4);
  out.writeDoubleBE(logprob + 0, bytes.length + 4); // -0 is 0
  return out;
}

/**
 * SHA-256 of one line of canonical JSON, which names the order, the input and the text that the numbers belong to, then for each
 * token its record and those of the likeliest, in the engine's order. `tokens` has the shape of OpenAI's `logprobs.content`.
 * `job` is the digest that the task on the chain holds: it stands for the environment, the model and the sampling too.
 */
export function probabilityDigest({ job, input, text, tokens }) {
  check(/^[0-9a-f]{64}$/.test(job) && Array.isArray(tokens) && tokens.length > 0);
  const records = tokens.flatMap((token) => {
    check(token.top_logprobs?.length === LIKELIEST);
    return [token, ...token.top_logprobs].map(record);
  });
  const about = canonical({ format: PROBABILITIES, input: sha256(input), job, text: sha256(text), tokens: tokens.length });
  return sha256(Buffer.concat([Buffer.from(`${about}\n`), ...records]));
}
