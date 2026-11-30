import Link from "next/link";
import { BlockHash, FullHash } from "@/components/hash";
import { loadIdentity } from "@/components/identity";
import { FailureCard, StateCard } from "@/components/states";
import { stringifyExact } from "@/lib/exact-json";
import { formatInteger, formatTimestamp } from "@/lib/format";
import { parseHeight, U64_MAX } from "@/lib/height";
import { getTransactionAt, parseBlockRef, parseIndex, transactionHref, type TransactionPayloadView } from "@/lib/transactions";
import { describeFailure, failureLogLine } from "@/lib/view";
import { RawJson } from "../../raw-json";

export const dynamic = "force-dynamic";

interface PageProps {
  params: Promise<{ height: string; index: string }>;
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="detail-row">
      <dt className="detail-label">{label}</dt>
      <dd className="detail-value">{children}</dd>
    </div>
  );
}

const Note = ({ children }: { children: React.ReactNode }) => <p className="detail-note">{children}</p>;

function PayloadRows({ payload }: { payload: TransactionPayloadView }) {
  if (payload.kind === "None") return <Row label="Payload">None</Row>;
  if (payload.kind === "ComputeTask") {
    return (
      <>
        <Row label="Payload">ComputeTask (version {payload.version})</Row>
        <Row label="Task id">
          {payload.taskId === null ? (
            <span className="muted">Could not be derived from this payload</span>
          ) : (
            <>
              <FullHash value={payload.taskId} label="task id" />
              <Note>Derived from the payload by the SDK (RFC 0005); it is not carried in the transaction.</Note>
            </>
          )}
        </Row>
        <Row label="Task submitter">
          <FullHash value={payload.submitter} label="task submitter" />
        </Row>
        <Row label="Task executor">
          <FullHash value={payload.executor} label="task executor" />
        </Row>
        <Row label="Execution spec">{payload.executionSpecBytes} bytes</Row>
      </>
    );
  }
  return (
    <>
      <Row label="Payload">AnchorReceipt (version {payload.version})</Row>
      <Row label="Receipt task id">
        <FullHash value={payload.taskId} label="receipt task id" />
        <Note>As carried in the receipt.</Note>
      </Row>
      <Row label="Receipt executor">
        <FullHash value={payload.executor} label="receipt executor" />
      </Row>
      <Row label="Receipt metadata">{payload.metadataBytes} bytes</Row>
    </>
  );
}

export default async function TransactionPage({ params, searchParams }: PageProps) {
  const { height: heightParam, index: indexParam } = await params;
  const { block: blockParam } = await searchParams;
  const parsedHeight = parseHeight(heightParam);
  if (!parsedHeight.ok) {
    return (
      <StateCard
        title="Invalid block height"
        message={
          parsedHeight.reason === "out-of-range"
            ? `Block height must be at most ${U64_MAX}.`
            : "Block height must be a non-negative integer, in decimal digits only."
        }
        back={{ href: "/blocks", label: "Back to blocks" }}
      />
    );
  }
  const height = parsedHeight.height;
  const back = { href: `/block/${height}`, label: `Back to block #${height}` };
  const parsedIndex = parseIndex(indexParam);
  if (!parsedIndex.ok) {
    return (
      <StateCard
        title="Invalid transaction position"
        message="A transaction position must be a non-negative integer, in decimal digits only."
        back={back}
      />
    );
  }
  const reference = parseBlockRef(blockParam);
  if (!reference.ok) {
    return (
      <StateCard
        title="Invalid block reference"
        message="The block reference must be one block hash: 0x followed by 64 lowercase hex characters."
        back={back}
      />
    );
  }
  const position = parsedIndex.value;

  let read;
  try {
    read = await getTransactionAt(height, position, reference.hash);
  } catch (err) {
    console.error(failureLogLine(err));
    return <FailureCard failure={describeFailure(err)} back={back} />;
  }
  if (read.status === "BLOCK_NOT_FOUND") {
    return (
      <StateCard
        title="Block not found"
        message={`There is no block at height ${height}. The chain tip is at height ${read.tip}.`}
        back={{ href: "/blocks", label: "Back to blocks" }}
      />
    );
  }

  const changed =
    read.reference === "CHANGED" ? (
      <div className="warning-card" role="alert">
        The block at height {height.toString()} has changed since this link was made. This position may now hold a
        different transaction: what follows is what the node serves at this position now.
      </div>
    ) : read.reference === "UNKNOWN" ? (
      <div className="info-card" role="status">
        The hash of block #{height.toString()} could not be established, so it cannot be confirmed that this is the
        block this link was made from.
      </div>
    ) : null;

  if (read.status === "POSITION_NOT_FOUND") {
    return (
      <>
        {changed}
        <StateCard
          title="No transaction at this position"
          message={
            read.count === 0
              ? `Block #${height} contains no transactions.`
              : `Block #${height} has ${read.count} transactions, at positions 0 to ${read.count - 1}.`
          }
          back={back}
        />
      </>
    );
  }

  const identity = await loadIdentity();
  const { tx, block, hash, count } = read;

  return (
    <>
      <Link href={back.href} className="back-link">
        &larr; {back.label}
      </Link>
      <h2 className="page-title">
        Transaction at position {position} in block #{height.toString()}
      </h2>
      {identity.status === "MISMATCH" && (
        <div className="warning-card" role="alert">
          This node is not on the configured network. The transaction below is the node&apos;s own, from another chain.
        </div>
      )}
      {changed}

      <dl className="detail-table">
        <Row label="Transaction hash">
          {tx.hash === null ? (
            <>
              <span className="muted" data-tx-hash="UNAVAILABLE">
                Hash unavailable
              </span>
              <Note>
                The SDK cannot encode this transaction (for example, a payload version it does not implement), so its
                hash is not shown. This does not mean the transaction is invalid.
              </Note>
            </>
          ) : (
            <>
              <span data-tx-hash="OK">
                <FullHash value={tx.hash} label="transaction hash" />
              </span>
              <Note>
                This hash is computed locally by the SDK from the complete signed transaction. It is not a signature
                verification or an execution result.
              </Note>
            </>
          )}
        </Row>
        <Row label="Positional reference">
          Block #{height.toString()}, position {position} of {count}
          <Note>
            Not a transaction hash. It identifies this transaction only within this block as the node serves it now; a
            chain reorganization can change what this position holds.
          </Note>
        </Row>
        <Row label="Block">
          <Link href={`/block/${height}`}>#{height.toString()}</Link>
        </Row>
        <Row label="Block hash">
          <BlockHash hash={hash} full />
        </Row>
        <Row label="Block timestamp (UTC)">
          {formatTimestamp(block.header.timestamp)}
          <Note>Transactions carry no timestamp of their own.</Note>
        </Row>
        <Row label="Type">{tx.type}</Row>
        <Row label="Sender (signer)">
          <FullHash value={tx.sender} label="sender address" />
          <Note>The ed25519 public key the transaction is signed with.</Note>
        </Row>
        <Row label="Receiver">
          <FullHash value={tx.receiver} label="receiver address" />
        </Row>
        <Row label="Amount">
          {formatInteger(tx.amount)}
          <Note>As recorded. The protocol defines no unit or decimal places for display.</Note>
        </Row>
        <Row label="Nonce">{formatInteger(tx.nonce)}</Row>
        <PayloadRows payload={tx.payload} />
        <Row label="Signature">
          <FullHash value={tx.signature} label="transaction signature" />
          <Note>Shown as recorded; the Explorer does not verify it.</Note>
        </Row>
        <Row label="Fee">
          <span className="muted">Not provided by the protocol</span>
        </Row>
        <Row label="Execution result">
          <span className="muted">Not exposed by the node</span>
          <Note>The transaction is included in this block; success is not inferred from inclusion.</Note>
        </Row>
      </dl>

      <nav className="pager" aria-label="Neighbouring transactions">
        {position > 0 ? (
          <Link href={transactionHref(height, position - 1, hash)} rel="prev">
            &larr; Position {position - 1}
          </Link>
        ) : (
          <span className="muted">First in block</span>
        )}
        {position + 1 < count ? (
          <Link href={transactionHref(height, position + 1, hash)} rel="next">
            Position {position + 1} &rarr;
          </Link>
        ) : (
          <span className="muted">Last in block</span>
        )}
      </nav>

      <RawJson data={stringifyExact(block.body.transactions[position], 2)} />
    </>
  );
}
