import Link from "next/link";
import { parseHeight } from "@/lib/height";
import { parseIndex } from "@/lib/transactions";

export const dynamic = "force-dynamic";

interface PageProps {
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}

/**
 * Finds a transaction by its position: one block height and one position in
 * that block. The form submits to /transactions/find, which redirects a valid
 * pair to the transaction's page. Nothing is read from the node here. There is
 * no search by transaction hash: a detail page shows the hash of the one
 * transaction it displays, but the node's read-only RPC has no lookup by hash,
 * and the Explorer never scans blocks for one.
 */
export default async function TransactionLookupPage({ searchParams }: PageProps) {
  const { height, position } = await searchParams;
  const asked = height !== undefined || position !== undefined;
  const h = typeof height === "string" ? parseHeight(height) : null;
  const p = parseIndex(position);
  const heightError = asked && !h?.ok;
  const positionError = asked && !p.ok;
  return (
    <>
      <h2 className="page-title">Find a transaction</h2>
      <p className="page-note">
        By position only: one block height and one position in that block. There is no search by transaction hash in
        this version, and nothing is searched across blocks.
      </p>
      {asked && h?.ok && p.ok && (
        <p className="info-card">
          <Link href={`/block/${h.height}/tx/${p.value}`}>
            Open position {p.value} in block #{h.height.toString()}
          </Link>
        </p>
      )}
      <form className="lookup-form" method="get" action="/transactions/find" noValidate>
        <label htmlFor="lookup-height">Block height</label>
        <input
          id="lookup-height"
          name="height"
          inputMode="numeric"
          autoComplete="off"
          aria-invalid={heightError}
          aria-describedby={heightError ? "lookup-height-error" : undefined}
        />
        {heightError && (
          <p className="field-error" id="lookup-height-error">
            A block height is a non-negative integer, in decimal digits only, at most 18446744073709551615.
          </p>
        )}
        <label htmlFor="lookup-position">Position in the block</label>
        <input
          id="lookup-position"
          name="position"
          inputMode="numeric"
          autoComplete="off"
          aria-invalid={positionError}
          aria-describedby={positionError ? "lookup-position-error" : undefined}
        />
        {positionError && (
          <p className="field-error" id="lookup-position-error">
            A position is a non-negative integer, in decimal digits only, starting at 0.
          </p>
        )}
        <button type="submit" className="raw-json-toggle">
          Find
        </button>
      </form>
    </>
  );
}
