import Link from "next/link";
import type { BlockHashResult } from "@/lib/blocks";
import { formatInteger } from "@/lib/format";
import { transactionHref, type TransactionView } from "@/lib/transactions";
import { ShortHash } from "./hash";

/**
 * A block's transactions as a table, in block order. The first column is the
 * transaction's position in the block: a positional reference, not a hash.
 * It scrolls sideways inside its own focusable region on narrow screens.
 */
export function TransactionTable({
  rows,
  height,
  blockHash,
  caption,
}: {
  rows: TransactionView[];
  height: bigint;
  blockHash: BlockHashResult;
  caption: string;
}) {
  return (
    <div className="table-scroll" role="region" aria-label={caption} tabIndex={0}>
      <table className="block-table">
        <caption className="sr-only">{caption}</caption>
        <thead>
          <tr>
            <th scope="col">Position</th>
            <th scope="col">Type</th>
            <th scope="col">Sender</th>
            <th scope="col">Receiver</th>
            <th scope="col" className="num">
              Amount
            </th>
            <th scope="col" className="num">
              Nonce
            </th>
          </tr>
        </thead>
        <tbody>
          {rows.map((tx) => (
            <tr key={tx.position}>
              <th scope="row">
                <Link href={transactionHref(height, tx.position, blockHash)} className="block-link">
                  {tx.position}
                </Link>
              </th>
              <td>{tx.type}</td>
              <td>
                <ShortHash value={tx.sender} label="sender address" />
              </td>
              <td>
                <ShortHash value={tx.receiver} label="receiver address" />
              </td>
              <td className="num mono">{formatInteger(tx.amount)}</td>
              <td className="num mono">{formatInteger(tx.nonce)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
