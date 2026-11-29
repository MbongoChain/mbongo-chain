import Link from "next/link";
import { BlockTable } from "@/components/block-table";
import { BlockHash, FullHash } from "@/components/hash";
import { loadIdentity } from "@/components/identity";
import { IdentityDetail } from "@/components/network-badge";
import { FailureCard } from "@/components/states";
import { getRecentBlocks, MAX_RECENT_BLOCKS, type RecentBlocks } from "@/lib/blocks";
import { formatTimestamp } from "@/lib/format";
import { describeFailure, failureLogLine, type FailureView } from "@/lib/view";

// Rendered per request, never at build time: a build must not call the node.
export const dynamic = "force-dynamic";

async function fetchRecentBlocks(): Promise<RecentBlocks | FailureView> {
  try {
    return await getRecentBlocks(MAX_RECENT_BLOCKS);
  } catch (err) {
    console.error(failureLogLine(err));
    return describeFailure(err);
  }
}

export default async function OverviewPage() {
  const [identity, data] = await Promise.all([loadIdentity(), fetchRecentBlocks()]);

  if (!("blocks" in data)) return <FailureCard failure={data} />;

  const latest = data.blocks[0];
  return (
    <>
      <h2 className="page-title">Overview</h2>
      {identity.status === "MISMATCH" && (
        <div className="warning-card" role="alert">
          This node is not on the configured network. The blocks below are the node&apos;s own, from another chain.
        </div>
      )}

      <div className="stat-grid">
        <section className="stat-card" aria-labelledby="stat-height">
          <h3 className="stat-label" id="stat-height">
            Current block height
          </h3>
          <div className="stat-value">{data.tip.toString()}</div>
        </section>
        <section className="stat-card" aria-labelledby="stat-network">
          <h3 className="stat-label" id="stat-network">
            Network status
          </h3>
          <IdentityDetail status={identity} />
        </section>
        <section className="stat-card stat-wide" aria-labelledby="stat-tip">
          <h3 className="stat-label" id="stat-tip">
            Tip block hash
          </h3>
          {latest ? <BlockHash hash={latest.hash} full /> : <span className="muted">Hash unavailable</span>}
        </section>
        <section className="stat-card" aria-labelledby="stat-time">
          <h3 className="stat-label" id="stat-time">
            Latest block time (UTC)
          </h3>
          <div className="stat-text">{latest ? formatTimestamp(latest.block.header.timestamp) : "Unavailable"}</div>
        </section>
        <section className="stat-card" aria-labelledby="stat-producer">
          <h3 className="stat-label" id="stat-producer">
            Latest producer
          </h3>
          {latest && latest.block.header.height !== 0n ? (
            <FullHash value={latest.block.header.producer} label="producer address" />
          ) : (
            <span className="muted">Genesis block: no producer</span>
          )}
        </section>
      </div>

      <div className="section-head">
        <h2 className="page-title">Recent blocks</h2>
        <Link href="/blocks">View all blocks &rarr;</Link>
      </div>
      {data.blocks.length === 0 ? (
        <div className="empty-card">No blocks found.</div>
      ) : (
        <BlockTable blocks={data.blocks} caption={`The ${data.blocks.length} most recent blocks, newest first`} />
      )}
    </>
  );
}
