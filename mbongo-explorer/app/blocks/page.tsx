import Link from "next/link";
import { BlockTable } from "@/components/block-table";
import { FailureCard, StateCard } from "@/components/states";
import { BLOCKS_PAGE_SIZE, getBlockPage, type BlockPage } from "@/lib/blocks";
import { blocksHref, describeFailure, failureLogLine, parseBlocksQuery } from "@/lib/view";

export const dynamic = "force-dynamic";

interface PageProps {
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}

const BACK = { href: "/blocks", label: "Latest blocks" };

export default async function BlocksPage({ searchParams }: PageProps) {
  const query = parseBlocksQuery(await searchParams);
  if (!query.ok) {
    return (
      <StateCard
        title="Invalid page"
        message={`The ${query.parameter} parameter must be one non-negative integer, in decimal digits only.`}
        back={BACK}
      />
    );
  }

  let result: BlockPage;
  try {
    result = await getBlockPage(query.snapshot, query.page);
  } catch (err) {
    console.error(failureLogLine(err));
    return <FailureCard failure={describeFailure(err)} />;
  }

  if (result.status === "AHEAD") {
    return (
      <StateCard
        title="Page unavailable"
        message={`This list starts at height ${result.snapshot}, above the node's tip at height ${result.currentTip}.`}
        back={BACK}
      />
    );
  }
  if (result.status === "OUT_OF_RANGE") {
    return (
      <StateCard
        title="Page not found"
        message={`Page ${result.page} is past block 0 for the chain at height ${result.snapshot}.`}
        back={BACK}
      />
    );
  }

  const { snapshot, page, blocks, currentTip } = result;
  const top = blocks[0].block.header.height;
  const bottom = blocks[blocks.length - 1].block.header.height;
  const newer = currentTip - snapshot;

  return (
    <>
      <h2 className="page-title">Blocks</h2>
      <p className="page-note">
        Blocks {top.toString()} to {bottom.toString()}, newest first, of the chain at height {snapshot.toString()}. Up
        to {BLOCKS_PAGE_SIZE} per page.
      </p>
      {newer > 0n && (
        <p className="info-card" role="status">
          {newer.toString()} newer {newer === 1n ? "block has" : "blocks have"} been produced since this list was
          opened. <Link href="/blocks">Show the latest blocks</Link>
        </p>
      )}
      <BlockTable blocks={blocks} caption={`Blocks ${top} to ${bottom}, newest first`} />
      <nav className="pager" aria-label="Pagination">
        {page > 0n ? (
          <Link href={blocksHref(snapshot, page - 1n)} rel="prev">
            &larr; Newer
          </Link>
        ) : (
          <span className="muted" aria-disabled="true">
            &larr; Newer
          </span>
        )}
        <span className="pager-position">Page {(page + 1n).toString()}</span>
        {result.hasOlder ? (
          <Link href={blocksHref(snapshot, page + 1n)} rel="next">
            Older &rarr;
          </Link>
        ) : (
          <span className="muted" aria-disabled="true">
            Older &rarr;
          </span>
        )}
      </nav>
    </>
  );
}
