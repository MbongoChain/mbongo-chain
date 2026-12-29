import { parseHeight } from "@/lib/height";
import { lookupTransaction, parseIndex, parseTransactionHash, transactionHref } from "@/lib/transactions";

export const dynamic = "force-dynamic";

/** Longest raw height or position sent back to the form; anything longer is invalid anyway. */
const MAX_ECHO = 40;
/** The same for a hash. Longer than a hash, so that cutting never makes a valid one. */
const MAX_HASH_ECHO = 80;

/** A 303 to a relative path, so no host is ever taken from the request. */
const seeOther = (location: string) =>
  new Response(null, { status: 303, headers: { Location: location, "Cache-Control": "no-store" } });

/**
 * The lookup forms' target.
 *
 * With `hash`: the node is asked once where that transaction is, and its answer
 * is checked against the block it names. A checked location is a 303 to that
 * transaction's page, with the block's hash. Anything else is a 303 to
 * /transactions for the same hash, which asks again and explains: the outcome
 * itself is never put in the URL, where a link could forge it. A malformed hash
 * goes there too, and is never sent to the node.
 *
 * With `height` and `position`: a valid pair is a 303 to that transaction's
 * page, and reads nothing from the node; anything else goes back to the form.
 */
export async function GET(request: Request): Promise<Response> {
  const params = new URL(request.url).searchParams;
  if (params.has("hash")) return findByHash(params.getAll("hash"));

  const heights = params.getAll("height");
  const positions = params.getAll("position");
  const h = heights.length === 1 ? parseHeight(heights[0]) : null;
  const p = positions.length === 1 ? parseIndex(positions[0]) : { ok: false as const };
  if (h?.ok && p.ok) return seeOther(`/block/${h.height}/tx/${p.value}`);
  const back = new URLSearchParams({
    height: (heights[0] ?? "").slice(0, MAX_ECHO),
    position: (positions[0] ?? "").slice(0, MAX_ECHO),
  });
  return seeOther(`/transactions?${back}`);
}

async function findByHash(values: string[]): Promise<Response> {
  // One value only, without the spaces a paste can add. A repeated one is refused, never guessed.
  const raw = values.length === 1 ? values[0].trim() : "";
  const asked = parseTransactionHash(raw);
  if (asked.ok) {
    try {
      const found = await lookupTransaction(asked.hash);
      if (found.status === "INCLUDED") {
        return seeOther(transactionHref(found.height, found.position, { status: "OK", hash: found.blockHash }));
      }
    } catch {
      // The page asks again, then logs and explains what it gets.
    }
  }
  return seeOther(`/transactions?${new URLSearchParams({ hash: raw.slice(0, MAX_HASH_ECHO) })}`);
}
