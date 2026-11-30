import { parseHeight } from "@/lib/height";
import { parseIndex } from "@/lib/transactions";

export const dynamic = "force-dynamic";

/** Longest raw value sent back to the form; anything longer is invalid anyway. */
const MAX_ECHO = 40;

/**
 * The lookup form's target: one block height and one position. A valid pair
 * is a 303 to that transaction's page; anything else goes back to the form,
 * which explains what is wrong. It reads nothing from the node. Locations are
 * relative paths, so no host is ever taken from the request.
 */
export function GET(request: Request): Response {
  const params = new URL(request.url).searchParams;
  const heights = params.getAll("height");
  const positions = params.getAll("position");
  const h = heights.length === 1 ? parseHeight(heights[0]) : null;
  const p = positions.length === 1 ? parseIndex(positions[0]) : { ok: false as const };
  if (h?.ok && p.ok) {
    return new Response(null, { status: 303, headers: { Location: `/block/${h.height}/tx/${p.value}` } });
  }
  const back = new URLSearchParams({
    height: (heights[0] ?? "").slice(0, MAX_ECHO),
    position: (positions[0] ?? "").slice(0, MAX_ECHO),
  });
  return new Response(null, { status: 303, headers: { Location: `/transactions?${back}` } });
}
