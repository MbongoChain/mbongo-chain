import Link from "next/link";
import { getBlockHeight, getBlockByHeight, RpcError } from "@/lib/rpc";
import type { Block } from "@/types/block";

// Rendered per request, never at build time: a build must not call the node.
export const dynamic = "force-dynamic";

interface BlockEntry {
  height: bigint;
  stateRoot: string;
  timestamp: bigint;
}

async function fetchRecentBlocks(): Promise<{
  height: bigint;
  blocks: BlockEntry[];
} | null> {
  try {
    const height = await getBlockHeight();
    const count = height + 1n < 10n ? height + 1n : 10n;
    const fetches: Promise<Block | null>[] = [];
    for (let i = 0n; i < count; i++) {
      fetches.push(
        getBlockByHeight(height - i).catch(() => null),
      );
    }
    const results = await Promise.all(fetches);
    const blocks: BlockEntry[] = [];
    for (const block of results) {
      if (block) {
        blocks.push({
          height: block.header.height,
          stateRoot: block.header.state_root,
          timestamp: block.header.timestamp,
        });
      }
    }
    return { height, blocks };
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

function truncateHash(hash: string): string {
  if (hash.length <= 20) return hash;
  return `${hash.slice(0, 10)}...${hash.slice(-8)}`;
}

export default async function HomePage() {
  const data = await fetchRecentBlocks();

  if (!data) {
    return (
      <div className="error-card">
        <h2>Node unavailable</h2>
        <p>
          Could not connect to the Mbongo Chain RPC endpoint.
          Ensure the node is running and NEXT_PUBLIC_RPC_URL is configured.
        </p>
      </div>
    );
  }

  return (
    <>
      <div className="stat-card">
        <div className="stat-label">Current Block Height</div>
        <div className="stat-value">{data.height.toString()}</div>
      </div>

      <h2 className="page-title">Recent Blocks</h2>
      <div className="block-list">
        {data.blocks.map((block) => (
          <div key={block.height.toString()} className="block-row">
            <Link href={`/block/${block.height}`} className="block-link">
              <span className="block-height">#{block.height.toString()}</span>
              <span className="block-hash" title={block.stateRoot}>
                {truncateHash(block.stateRoot)}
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
