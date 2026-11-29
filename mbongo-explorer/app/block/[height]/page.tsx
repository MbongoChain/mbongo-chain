import Link from "next/link";
import { stringifyExact } from "@/lib/exact-json";
import { formatTimestamp } from "@/lib/format";
import { parseHeight, U64_MAX } from "@/lib/height";
import { getBlockByHeight, getBlockHeight, RpcError } from "@/lib/rpc";
import type { Block } from "@/types/block";
import { RawJson } from "./raw-json";

interface PageProps {
  params: Promise<{ height: string }>;
}

/** Server log only: the kind and code, never the node's message or URL. */
function logFailure(err: unknown): void {
  if (err instanceof RpcError) {
    console.error(`explorer: ${err.method} ${err.kind}${err.code === undefined ? "" : ` ${err.code}`}`);
  } else {
    console.error("explorer: unexpected failure");
  }
}

function errorCard(title: string, message: string) {
  return (
    <>
      <Link href="/" className="back-link">&larr; Back to blocks</Link>
      <div className="error-card">
        <h2>{title}</h2>
        <p>{message}</p>
      </div>
    </>
  );
}

export default async function BlockDetailPage({ params }: PageProps) {
  const { height: heightParam } = await params;
  const parsed = parseHeight(heightParam);

  if (!parsed.ok) {
    return errorCard(
      "Invalid block height",
      parsed.reason === "out-of-range"
        ? `Block height must be at most ${U64_MAX}.`
        : "Block height must be a non-negative integer, in decimal digits only.",
    );
  }
  const height = parsed.height;

  // The tip first, so that a height not produced yet is "not found", and an
  // unreachable node is "unavailable": the node answers both with -32603.
  let tip: bigint;
  try {
    tip = await getBlockHeight();
  } catch (err) {
    logFailure(err);
    return errorCard(
      "Node unavailable",
      `Could not fetch block at height ${height}. The node may be offline.`,
    );
  }
  if (height > tip) {
    return errorCard(
      "Block not found",
      `There is no block at height ${height}. The chain tip is at height ${tip}.`,
    );
  }

  let block: Block;
  try {
    block = await getBlockByHeight(height);
  } catch (err) {
    logFailure(err);
    const answered = err instanceof RpcError && (err.kind === "rpc-error" || err.kind === "malformed");
    return errorCard(
      answered ? "Block unavailable" : "Node unavailable",
      answered
        ? `The node could not serve block ${height}.`
        : `Could not fetch block at height ${height}. The node may be offline.`,
    );
  }

  return (
    <>
      <Link href="/" className="back-link">&larr; Back to blocks</Link>

      <h2 className="page-title">Block #{height.toString()}</h2>

      <div className="detail-table">
        <div className="detail-row">
          <span className="detail-label">Height</span>
          <span className="detail-value">{block.header.height.toString()}</span>
        </div>
        <div className="detail-row">
          <span className="detail-label">State Root</span>
          <span className="detail-value">{block.header.state_root}</span>
        </div>
        <div className="detail-row">
          <span className="detail-label">Parent Hash</span>
          <span className="detail-value">{block.header.parent_hash}</span>
        </div>
        <div className="detail-row">
          <span className="detail-label">Transactions Root</span>
          <span className="detail-value">{block.header.transactions_root}</span>
        </div>
        <div className="detail-row">
          <span className="detail-label">Timestamp</span>
          <span className="detail-value">{formatTimestamp(block.header.timestamp)}</span>
        </div>
        <div className="detail-row">
          <span className="detail-label">Transaction Count</span>
          <span className="detail-value">{block.body.transactions.length}</span>
        </div>
      </div>

      <RawJson data={stringifyExact(block, 2)} />
    </>
  );
}
