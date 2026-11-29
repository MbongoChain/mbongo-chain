import Link from "next/link";
import { getRecentBlocks, type RecentBlocks } from "@/lib/blocks";
import { shortHash } from "@/lib/format";
import { RpcError } from "@/lib/rpc";

// Rendered per request, never at build time: a build must not call the node.
export const dynamic = "force-dynamic";

async function fetchRecentBlocks(): Promise<RecentBlocks | null> {
  try {
    return await getRecentBlocks(10);
  } catch (err) {
    // Server log only: the kind and code, never the node's message or URL.
    console.error(
      err instanceof RpcError
        ? `explorer: ${err.method} ${err.kind}${err.code === undefined ? "" : ` ${err.code}`}`
        : "explorer: unexpected failure",
    );
    return null;
  }
}

export default async function HomePage() {
  const data = await fetchRecentBlocks();

  if (!data) {
    return (
      <div className="error-card">
        <h2>Node unavailable</h2>
        <p>
          Could not connect to the Mbongo Chain RPC endpoint.
          Ensure the node is running and MBONGO_RPC_URL is configured.
        </p>
      </div>
    );
  }

  return (
    <>
      <div className="stat-card">
        <div className="stat-label">Current Block Height</div>
        <div className="stat-value">{data.tip.toString()}</div>
      </div>

      <h2 className="page-title">Recent Blocks</h2>
      <div className="block-list">
        {data.blocks.map(({ block, hash }) => (
          <div key={block.header.height.toString()} className="block-row">
            <Link href={`/block/${block.header.height}`} className="block-link">
              <span className="block-height">#{block.header.height.toString()}</span>
              {/* The block hash, as the node states it; never the state root. */}
              <span className="block-hash" title={hash.status === "OK" ? hash.hash : "hash unavailable"}>
                {hash.status === "OK" ? shortHash(hash.hash) : "hash unavailable"}
              </span>
            </Link>
          </div>
        ))}
        {data.blocks.length === 0 && (
          <div className="block-row">
            <span className="block-hash">No blocks found</span>
          </div>
        )}
      </div>
    </>
  );
}
