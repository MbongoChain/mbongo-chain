import type { BlockHashResult } from "@/lib/blocks";
import { shortHash } from "@/lib/format";
import { CopyButton } from "./copy-button";

/** A full-length hash, selectable and copyable. */
export function FullHash({ value, label }: { value: string; label: string }) {
  return (
    <span className="hash-full">
      <code className="mono">{value}</code>
      <CopyButton value={value} label={label} />
    </span>
  );
}

/** A shortened hash for tables, with the full value in its title and copy button. */
export function ShortHash({ value, label }: { value: string; label: string }) {
  return (
    <span className="hash-short">
      <code className="mono" title={value}>
        {shortHash(value)}
      </code>
      <CopyButton value={value} label={label} />
    </span>
  );
}

/** A block hash as the node states it; never a state root in its place. */
export function BlockHash({ hash, full = false }: { hash: BlockHashResult; full?: boolean }) {
  if (hash.status !== "OK") return <span className="muted">Hash unavailable</span>;
  return full ? <FullHash value={hash.hash} label="block hash" /> : <ShortHash value={hash.hash} label="block hash" />;
}
