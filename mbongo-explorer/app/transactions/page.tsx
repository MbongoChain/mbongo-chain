import Link from "next/link";
import { FullHash } from "@/components/hash";
import { FailureCard, StateCard } from "@/components/states";
import { parseHeight } from "@/lib/height";
import { lookupTransaction, parseIndex, parseTransactionHash, transactionHref } from "@/lib/transactions";
import { describeLookupFailure, describeLookupOutcome, failureLogLine } from "@/lib/view";

export const dynamic = "force-dynamic";

interface PageProps {
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}

/**
 * What a lookup by hash gives, asked of the node now. /transactions/find sends
 * a checked location straight to the transaction's page, so this shows the
 * other outcomes; it shows a location too, for a direct link here or for a
 * transaction included in the meantime.
 */
async function LookupResult({ hash }: { hash: string }) {
  let found;
  try {
    found = await lookupTransaction(hash);
  } catch (err) {
    console.error(failureLogLine(err));
    const failure = describeLookupFailure(err);
    return (
      <div className="lookup-result" data-lookup={failure.state}>
        <FailureCard failure={failure} />
      </div>
    );
  }
  if (found.status === "INCLUDED") {
    return (
      <div className="lookup-result info-card" role="status" data-lookup="INCLUDED">
        <h3>Transaction found</h3>
        <p>
          <Link href={transactionHref(found.height, found.position, { status: "OK", hash: found.blockHash })}>
            Block #{found.height.toString()}, position {found.position}
          </Link>
        </p>
        <p>
          Block hash: <FullHash value={found.blockHash} label="block hash" />
        </p>
      </div>
    );
  }
  const { title, message } = describeLookupOutcome(found.status);
  if (found.status !== "UNKNOWN") {
    return (
      <div className="lookup-result" data-lookup={found.status}>
        <StateCard title={title} message={message} />
      </div>
    );
  }
  return (
    <div className="lookup-result info-card" role="status" data-lookup="UNKNOWN">
      <h3>{title}</h3>
      <p>{message}</p>
      <p>
        Hash looked up: <FullHash value={hash} label="transaction hash" />
      </p>
    </div>
  );
}

/**
 * Finds a transaction by its hash, or by its position: one block height and one
 * position in that block. Both forms submit to /transactions/find. The node is
 * asked where a hash is, once, and the block it names is checked; blocks are
 * never scanned for one.
 */
export default async function TransactionLookupPage({ searchParams }: PageProps) {
  const { height, position, hash } = await searchParams;
  const lookup = parseTransactionHash(hash);
  const hashError = hash !== undefined && !lookup.ok;
  const asked = height !== undefined || position !== undefined;
  const h = typeof height === "string" ? parseHeight(height) : null;
  const p = parseIndex(position);
  const heightError = asked && !h?.ok;
  const positionError = asked && !p.ok;
  return (
    <>
      <h2 className="page-title">Find a transaction</h2>
      {lookup.ok && <LookupResult hash={lookup.hash} />}
      <form className="lookup-form lookup-form-hash" method="get" action="/transactions/find" noValidate>
        <h3>By transaction hash</h3>
        <p className="page-note">
          The node says where the transaction is, and the Explorer checks that answer against the block.
        </p>
        <label htmlFor="lookup-hash">Transaction hash</label>
        <input
          id="lookup-hash"
          name="hash"
          autoComplete="off"
          autoCapitalize="none"
          spellCheck={false}
          defaultValue={lookup.ok ? lookup.hash : undefined}
          aria-invalid={hashError}
          aria-describedby={hashError ? "lookup-hash-error" : undefined}
        />
        {hashError && (
          <p className="field-error" id="lookup-hash-error">
            A transaction hash is 0x followed by exactly 64 characters, digits and lowercase a to f.
          </p>
        )}
        <button type="submit" className="raw-json-toggle">
          Find by hash
        </button>
      </form>
      {asked && h?.ok && p.ok && (
        <p className="info-card">
          <Link href={`/block/${h.height}/tx/${p.value}`}>
            Open position {p.value} in block #{h.height.toString()}
          </Link>
        </p>
      )}
      <form className="lookup-form" method="get" action="/transactions/find" noValidate>
        <h3>By position</h3>
        <p className="page-note">One block height, and one position in that block.</p>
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
          Find by position
        </button>
      </form>
    </>
  );
}
