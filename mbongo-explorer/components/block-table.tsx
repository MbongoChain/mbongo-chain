import Link from "next/link";
import type { BlockWithHash } from "@/lib/blocks";
import { formatTimestamp } from "@/lib/format";
import { BlockHash, ShortHash } from "./hash";

/**
 * Blocks as a table: height, hash, producer, transaction count, time. It
 * scrolls sideways inside its own region on narrow screens; the region is
 * focusable so it can be scrolled from the keyboard.
 */
export function BlockTable({ blocks, caption }: { blocks: BlockWithHash[]; caption: string }) {
  return (
    <div className="table-scroll" role="region" aria-label={caption} tabIndex={0}>
      <table className="block-table">
        <caption className="sr-only">{caption}</caption>
        <thead>
          <tr>
            <th scope="col">Height</th>
            <th scope="col">Block hash</th>
            <th scope="col">Producer</th>
            <th scope="col" className="num">
              Transactions
            </th>
            <th scope="col">Time (UTC)</th>
          </tr>
        </thead>
        <tbody>
          {blocks.map(({ block, hash }) => {
            const h = block.header.height.toString();
            return (
              <tr key={h}>
                <th scope="row">
                  <Link href={`/block/${h}`} className="block-link">
                    #{h}
                  </Link>
                </th>
                <td>
                  <BlockHash hash={hash} />
                </td>
                <td>
                  {block.header.height === 0n ? (
                    <span className="muted">Genesis</span>
                  ) : (
                    <ShortHash value={block.header.producer} label="producer address" />
                  )}
                </td>
                <td className="num">{block.body.transactions.length}</td>
                <td className="nowrap">{formatTimestamp(block.header.timestamp)}</td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}
