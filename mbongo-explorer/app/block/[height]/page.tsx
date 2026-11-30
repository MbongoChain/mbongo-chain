import Link from "next/link";
import { BlockHash, FullHash } from "@/components/hash";
import { loadIdentity } from "@/components/identity";
import { FailureCard, StateCard } from "@/components/states";
import { getBlockWithHash } from "@/lib/blocks";
import { stringifyExact } from "@/lib/exact-json";
import { formatTimestamp } from "@/lib/format";
import { parseHeight, U64_MAX } from "@/lib/height";
import { parseIndex, transactionPage, TX_PAGE_SIZE } from "@/lib/transactions";
import { compareProducer, describeFailure, failureLogLine, PRODUCER_LABELS } from "@/lib/view";
import { TransactionTable } from "@/components/transaction-table";
import { RawJson } from "./raw-json";

export const dynamic = "force-dynamic";

interface PageProps {
  params: Promise<{ height: string }>;
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}

const BACK = { href: "/blocks", label: "Back to blocks" };

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="detail-row">
      <dt className="detail-label">{label}</dt>
      <dd className="detail-value">{children}</dd>
    </div>
  );
}

export default async function BlockDetailPage({ params, searchParams }: PageProps) {
  const { height: heightParam } = await params;
  const parsed = parseHeight(heightParam);
  const { txpage } = await searchParams;
  const txPageParsed = txpage === undefined ? ({ ok: true, value: 0 } as const) : parseIndex(txpage);
  if (!txPageParsed.ok) {
    return (
      <StateCard
        title="Invalid transaction page"
        message="The transaction page must be one non-negative integer, in decimal digits only."
        back={BACK}
      />
    );
  }

  if (!parsed.ok) {
    return (
      <StateCard
        title="Invalid block height"
        message={
          parsed.reason === "out-of-range"
            ? `Block height must be at most ${U64_MAX}.`
            : "Block height must be a non-negative integer, in decimal digits only."
        }
        back={BACK}
      />
    );
  }
  const height = parsed.height;

  // The tip is read first, so a height not produced yet is "not found" and an
  // unreachable node is "unavailable": the node answers both with -32603.
  let read;
  try {
    read = await getBlockWithHash(height);
  } catch (err) {
    console.error(failureLogLine(err));
    return <FailureCard failure={describeFailure(err)} back={BACK} />;
  }
  if (!read.found) {
    return (
      <StateCard
        title="Block not found"
        message={`There is no block at height ${height}. The chain tip is at height ${read.tip}.`}
        back={BACK}
      />
    );
  }

  const identity = await loadIdentity();
  const { block, hash, tip } = read;
  const { header } = block;
  const check = compareProducer(height, header.producer, identity);
  const txPage = transactionPage(block, txPageParsed.value);

  return (
    <>
      <Link href="/blocks" className="back-link">
        &larr; Back to blocks
      </Link>

      <h2 className="page-title">Block #{height.toString()}</h2>

      <dl className="detail-table">
        <Row label="Height">{header.height.toString()}</Row>
        <Row label="Block hash">
          <BlockHash hash={hash} full />
          {hash.status !== "OK" && (
            <p className="detail-note">
              {hash.reason === "inconsistent"
                ? "The node's statements about this block's hash did not agree, so no hash is shown."
                : "The hash could not be read from the node."}
            </p>
          )}
        </Row>
        <Row label="Parent hash">
          <FullHash value={header.parent_hash} label="parent hash" />
          {height > 0n && (
            <p className="detail-note">
              <Link href={`/block/${height - 1n}`}>Block #{(height - 1n).toString()}</Link>
            </p>
          )}
        </Row>
        <Row label="State root (not the block hash)">
          <FullHash value={header.state_root} label="state root" />
        </Row>
        <Row label="Transactions root">
          <FullHash value={header.transactions_root} label="transactions root" />
        </Row>
        <Row label="Timestamp (UTC)">{formatTimestamp(header.timestamp)}</Row>
        <Row label="Producer">
          <FullHash value={header.producer} label="producer address" />
          <p className="detail-note">
            <span className={`badge badge-${check === "MATCHES" ? "ok" : check === "DIFFERS" ? "error" : "neutral"}`} data-producer-check={check}>
              <span aria-hidden="true">{check === "MATCHES" ? "=" : check === "DIFFERS" ? "≠" : "–"}</span>{" "}
              {PRODUCER_LABELS[check]}
            </span>
          </p>
        </Row>
        <Row label="Producer signature">
          <FullHash value={block.producer_signature} label="producer signature" />
        </Row>
        <Row label="Transactions">{block.body.transactions.length}</Row>
      </dl>
      <p className="page-note">
        The authority check compares the block&apos;s producer with the authorities the node declares in its chain
        information. It is a consistency check of the node&apos;s own statements, not a cryptographic verification of
        this block.
      </p>

      <nav className="pager" aria-label="Neighbouring blocks">
        {height > 0n ? (
          <Link href={`/block/${height - 1n}`} rel="prev">
            &larr; Block #{(height - 1n).toString()}
          </Link>
        ) : (
          <span className="muted">Genesis block</span>
        )}
        {height < tip ? (
          <Link href={`/block/${height + 1n}`} rel="next">
            Block #{(height + 1n).toString()} &rarr;
          </Link>
        ) : (
          <span className="muted">Chain tip</span>
        )}
      </nav>

      <section className="tx-section" aria-labelledby="transactions-title">
        <h2 className="page-title" id="transactions-title">
          Transactions
        </h2>
        <p className="page-note">
          In block order. A position identifies a transaction only within this block as the node serves it now: it is
          a positional reference, not a transaction hash, and a chain reorganization can change what a position holds.
        </p>
        {txPage.status === "OUT_OF_RANGE" ? (
          <StateCard
            title="Transaction page not found"
            message={`This block has ${txPage.total} transactions: ${txPage.pageCount} page${txPage.pageCount === 1 ? "" : "s"} of up to ${TX_PAGE_SIZE}.`}
            back={{ href: `/block/${height}`, label: "First transactions" }}
          />
        ) : txPage.total === 0 ? (
          <div className="empty-card">This block contains no transactions.</div>
        ) : (
          <>
            <TransactionTable
              rows={txPage.rows}
              height={height}
              blockHash={hash}
              caption={`Transactions ${txPage.rows[0].position} to ${txPage.rows[txPage.rows.length - 1].position} of ${txPage.total}, in block order`}
            />
            {txPage.pageCount > 1 && (
              <nav className="pager" aria-label="Transaction pages">
                {txPage.page > 0 ? (
                  <Link href={`/block/${height}?txpage=${txPage.page - 1}`} rel="prev">
                    &larr; Previous
                  </Link>
                ) : (
                  <span className="muted" aria-disabled="true">
                    &larr; Previous
                  </span>
                )}
                <span className="pager-position">
                  Page {txPage.page + 1} of {txPage.pageCount}
                </span>
                {txPage.page + 1 < txPage.pageCount ? (
                  <Link href={`/block/${height}?txpage=${txPage.page + 1}`} rel="next">
                    Next &rarr;
                  </Link>
                ) : (
                  <span className="muted" aria-disabled="true">
                    Next &rarr;
                  </span>
                )}
              </nav>
            )}
          </>
        )}
      </section>

      <RawJson data={stringifyExact(block, 2)} />
    </>
  );
}
