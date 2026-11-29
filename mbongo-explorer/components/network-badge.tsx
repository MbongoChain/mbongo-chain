import type { ChainIdentityStatus } from "@/lib/chain";
import { identityView } from "@/lib/view";
import { loadIdentity } from "./identity";

/** The badge for a status: a symbol and a text label, never colour alone. */
export function IdentityBadge({ status }: { status: ChainIdentityStatus }) {
  const view = identityView(status);
  return (
    <span className={`badge badge-${view.tone}`} data-identity={view.status} title={view.explanation}>
      <span aria-hidden="true">{view.symbol}</span> {view.label}
    </span>
  );
}

/** The header's network badge. */
export async function NetworkBadge() {
  const status = await loadIdentity();
  return (
    <span className="network-badge">
      <span className="sr-only">Network status: </span>
      <IdentityBadge status={status} />
    </span>
  );
}

/** The badge with its explanation, for the overview. */
export function IdentityDetail({ status }: { status: ChainIdentityStatus }) {
  const view = identityView(status);
  return (
    <>
      <IdentityBadge status={status} />
      <p className="stat-note">{view.explanation}</p>
    </>
  );
}
