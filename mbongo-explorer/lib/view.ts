/**
 * What the Explorer's pages say, as pure functions of the data layer's typed
 * results: the network badge, the producer check, failure messages and the
 * `/blocks` query. Nothing here fetches or renders.
 *
 * Every text is fixed or built from validated values (hashes, heights). No
 * node message, URL or configuration value reaches a page through here.
 */

import type { ChainIdentityStatus } from "./chain";
import { ExplorerConfigError } from "./config";
import { parseHeight } from "./height";
import { RpcError } from "./rpc";
import type { TransactionLookup } from "./transactions";

// ── Network identity ─────────────────────────────────────────────────────

export type Tone = "ok" | "warn" | "error" | "neutral";

export interface IdentityView {
  status: ChainIdentityStatus["status"];
  label: string;
  /** A text symbol shown with the label, so the state never rests on colour. */
  symbol: string;
  tone: Tone;
  explanation: string;
}

export const IDENTITY_LABELS: Readonly<Record<ChainIdentityStatus["status"], string>> = Object.freeze({
  VERIFIED: "Verified",
  MISMATCH: "Chain mismatch",
  UNVERIFIED: "Unverified",
  UNAVAILABLE: "Node unavailable",
  MISCONFIGURED: "Configuration error",
});

const CONFIG_SETTING: Readonly<Record<string, string>> = Object.freeze({
  MBONGO_EXPECTED_CHAIN_ID: "expected chain ID",
  MBONGO_EXPECTED_GENESIS_HASH: "expected genesis hash",
});

/**
 * The badge for a chain identity status. Only `VERIFIED`, an independently
 * configured identity that the node matched, is shown as good.
 */
export function identityView(s: ChainIdentityStatus): IdentityView {
  const label = IDENTITY_LABELS[s.status];
  switch (s.status) {
    case "VERIFIED":
      return {
        status: s.status,
        label,
        symbol: "✓",
        tone: "ok",
        explanation: s.genesisChecked
          ? "The node's chain ID and genesis hash match the configured network."
          : "The node's chain ID matches the configured network.",
      };
    case "MISMATCH":
      return {
        status: s.status,
        label,
        symbol: "✕",
        tone: "error",
        explanation: `The node reports a different ${s.field === "chain_id" ? "chain ID" : "genesis hash"} from the configured network. Its data is not from that network.`,
      };
    case "UNVERIFIED":
      return {
        status: s.status,
        label,
        symbol: "?",
        tone: "warn",
        explanation: "No expected network is configured. The node's chain identity is shown as reported, not verified.",
      };
    case "UNAVAILABLE":
      return {
        status: s.status,
        label,
        symbol: "–",
        tone: "neutral",
        explanation:
          s.reason === "overloaded"
            ? "The Explorer is busy and did not ask the node. Try again in a moment."
            : "The node did not return valid chain information, so the network cannot be checked.",
      };
    case "MISCONFIGURED":
      return {
        status: s.status,
        label,
        symbol: "!",
        tone: "error",
        explanation: `The Explorer's ${CONFIG_SETTING[s.variable] ?? "network"} setting is malformed, so the network cannot be verified.`,
      };
  }
}

// ── Producer against the declared authority ──────────────────────────────

export type ProducerCheck = "MATCHES" | "DIFFERS" | "AUTHORITY_UNAVAILABLE" | "GENESIS";

export const PRODUCER_LABELS: Readonly<Record<ProducerCheck, string>> = Object.freeze({
  MATCHES: "Matches declared authority",
  DIFFERS: "Differs from declared authority",
  AUTHORITY_UNAVAILABLE: "Authority unavailable",
  GENESIS: "Not applicable: the genesis block has no producer",
});

/**
 * Whether a block's producer is one of the authorities `get_chain_info`
 * declares. A consistency check between two of the node's statements, not a
 * cryptographic verification: the producer signature is not checked here.
 *
 * Authorities are taken only from a `VERIFIED` or `UNVERIFIED` status; for any
 * other status there is no declared authority to compare with. Block 0 has a
 * zero producer and no signature by definition (RFC 0006 §3).
 */
export function compareProducer(height: bigint, producer: string, identity: ChainIdentityStatus): ProducerCheck {
  if (height === 0n) return "GENESIS";
  if (identity.status !== "VERIFIED" && identity.status !== "UNVERIFIED") return "AUTHORITY_UNAVAILABLE";
  if (identity.authorities.length === 0) return "AUTHORITY_UNAVAILABLE";
  return identity.authorities.includes(producer) ? "MATCHES" : "DIFFERS";
}

// ── Failures ─────────────────────────────────────────────────────────────

export type FailureState =
  | "BUSY"
  | "NODE_UNAVAILABLE"
  | "MALFORMED"
  | "DATA_UNAVAILABLE"
  | "UNEXPECTED"
  // Lookup by hash only.
  | "INDEX_INCONSISTENT"
  | "INDEX_CORRUPT"
  | "NOT_READY"
  | "STORAGE_UNAVAILABLE"
  | "LOOKUP_UNSUPPORTED"
  | "MISCONFIGURED";

export interface FailureView {
  state: FailureState;
  title: string;
  message: string;
}

/**
 * A safe description of a failed read: which kind of failure, never the
 * node's message, URL or error code.
 */
export function describeFailure(err: unknown): FailureView {
  if (!(err instanceof RpcError)) {
    return { state: "UNEXPECTED", title: "Unexpected error", message: "The Explorer could not complete this request." };
  }
  switch (err.kind) {
    case "overloaded":
      return {
        state: "BUSY",
        title: "Explorer busy",
        message: "The Explorer is handling too many requests right now. Try again in a moment.",
      };
    case "unavailable":
    case "timeout":
      return {
        state: "NODE_UNAVAILABLE",
        title: "Node unavailable",
        message: "The Explorer could not reach the node, or the node did not answer in time.",
      };
    case "malformed":
      return {
        state: "MALFORMED",
        title: "Malformed response",
        message: "The node returned data the Explorer could not read safely, so nothing is shown.",
      };
    case "rpc-error":
    case "refused":
      return { state: "DATA_UNAVAILABLE", title: "Data unavailable", message: "The node could not serve this data." };
  }
}

/**
 * A failed lookup by hash. The reasons the node can give (RFC 0007 §5.4) each
 * have their own text, and all of them say that the transaction is not thereby
 * unknown. Every other failure reads as anywhere else.
 */
export function describeLookupFailure(err: unknown): FailureView {
  if (err instanceof ExplorerConfigError) {
    return {
      state: "MISCONFIGURED",
      title: "Configuration error",
      message: `The Explorer's ${CONFIG_SETTING[err.variable] ?? "network"} setting is malformed, so the node's network cannot be checked and nothing was looked up.`,
    };
  }
  if (err instanceof RpcError && err.method === "get_transaction_location" && err.kind === "rpc-error") {
    switch (err.reason) {
      case "INDEX_INCONSISTENT":
        return {
          state: "INDEX_INCONSISTENT",
          title: "The node reports inconsistent data",
          message:
            "The node found a contradiction in its own stored records while looking up this transaction, so it gives no location. This does not mean the transaction is unknown. The node's operator has to repair its data.",
        };
      case "INDEX_CORRUPT":
        return {
          state: "INDEX_CORRUPT",
          title: "The node reports damaged data",
          message:
            "The node could not decode one of its own stored records while looking up this transaction, so it gives no location. This does not mean the transaction is unknown. The node's operator has to repair its data.",
        };
      case "STORAGE_UNAVAILABLE":
        return {
          state: "STORAGE_UNAVAILABLE",
          title: "The node could not read its storage",
          message: "The lookup did not complete, so it is not known whether this node holds the transaction. Try again later.",
        };
      case "NOT_READY":
        return {
          state: "NOT_READY",
          title: "Node not ready",
          message: "The node is not attached to a chain yet, so it cannot look up a transaction. Try again later.",
        };
      case undefined:
        if (err.code === -32601) {
          return {
            state: "LOOKUP_UNSUPPORTED",
            title: "Lookup by hash not supported by this node",
            message: "This node does not serve lookup by transaction hash. A transaction can still be opened by its block height and position.",
          };
        }
    }
  }
  return describeFailure(err);
}

/** The text for a lookup that gives no location, though the node answered. */
export function describeLookupOutcome(status: Exclude<TransactionLookup["status"], "INCLUDED">): { title: string; message: string } {
  switch (status) {
    case "UNKNOWN":
      return {
        title: "Transaction not known to this node",
        message:
          "This node has no record of a block that contains this transaction. The transaction may still be pending, may have been refused, may be in a block this node has not received yet, or may never have existed.",
      };
    case "OTHER_NETWORK":
      return {
        title: "The node is on another network",
        message: "The node answered for a different chain from the configured network, so its answer is not shown.",
      };
    case "CONTRADICTED":
      return {
        title: "The node's answers do not agree",
        message:
          "The node gave a location for this transaction, but the block it serves there does not match it, so the location is not shown. This does not mean the transaction is unknown. Try again in a moment.",
      };
    case "NOT_VERIFIED":
      return {
        title: "Location not verified",
        message:
          "The node gave a location for this transaction, but the Explorer could not check it against the block, so the location is not shown. This does not mean the transaction is unknown.",
      };
  }
}

/** Server log line for a failure: the method, kind, code and reason, never a message or URL. */
export function failureLogLine(err: unknown): string {
  return err instanceof RpcError
    ? `explorer: ${err.method} ${err.kind}${err.code === undefined ? "" : ` ${err.code}`}${err.reason === undefined ? "" : ` ${err.reason}`}`
    : "explorer: unexpected failure";
}

// ── /blocks query ────────────────────────────────────────────────────────

export type BlocksQuery =
  | { ok: true; snapshot: bigint | undefined; page: bigint }
  | { ok: false; parameter: "tip" | "page" };

const one = (v: string | string[] | undefined): string | undefined | null =>
  Array.isArray(v) ? (v.length === 1 ? v[0] : null) : v;

/**
 * Reads `/blocks?tip=T&page=N`. Both are optional: no `tip` means the current
 * tip, no `page` means 0. Each must be one decimal `u64`, read exactly; a
 * repeated or malformed parameter is refused, never guessed.
 */
export function parseBlocksQuery(params: Record<string, string | string[] | undefined>): BlocksQuery {
  const tip = one(params.tip);
  const page = one(params.page);
  let snapshot: bigint | undefined;
  if (tip === null) return { ok: false, parameter: "tip" };
  if (tip !== undefined) {
    const parsed = parseHeight(tip);
    if (!parsed.ok) return { ok: false, parameter: "tip" };
    snapshot = parsed.height;
  }
  let pageNumber = 0n;
  if (page === null) return { ok: false, parameter: "page" };
  if (page !== undefined) {
    const parsed = parseHeight(page);
    if (!parsed.ok) return { ok: false, parameter: "page" };
    pageNumber = parsed.height;
  }
  return { ok: true, snapshot, page: pageNumber };
}

/** The `/blocks` link for a page of the snapshot at `snapshot`. */
export function blocksHref(snapshot: bigint, page: bigint): string {
  return `/blocks?tip=${snapshot}&page=${page}`;
}
