/**
 * Wire types for the Mbongo Chain JSON-RPC surface.
 *
 * Derived from `docs/specs/rpc_v0.2.md` (FROZEN), cross-checked against the
 * Rust serde representations in `mbongo-core`.
 *
 * Field names are the wire names. They are deliberately left in snake_case
 * rather than converted to camelCase: these interfaces describe the actual
 * JSON objects sent and received, and a renaming layer would make them
 * describe something else.
 */

/** A `0x`-prefixed lowercase hex string. */
export type HexString = string;

/** Ed25519 public key, 32 bytes: `0x` + 64 hex characters. */
export type Address = HexString;

/** BLAKE3 digest, 32 bytes: `0x` + 64 hex characters. */
export type Hash = HexString;

/** Ed25519 signature, 64 bytes: `0x` + 128 hex characters. */
export type Signature = HexString;

/**
 * Transaction type discriminant, serialised as the variant name.
 *
 * `ComputeTask` commits a task under RFC 0005 and carries a
 * `{ ComputeTask: … }` payload. `Stake` exists in the enum but carries no
 * validated semantics.
 */
export type TransactionType =
  | "Transfer"
  | "ComputeTask"
  | "Stake"
  | "AnchorReceipt";

/**
 * Transaction payload.
 *
 * The unit variant serialises as the bare string `"None"`; the receipt
 * variant serialises as `{ "AnchorReceipt": <receipt> }`; the task variant
 * as `{ "ComputeTask": <task> }` (`rpc_v0.3` §4.1). The union is closed: any
 * other object is not a payload this package will decode.
 *
 * The receipt body is {@link WireReceipt}: the exact JSON shape the node's
 * serde produces, pinned by
 * `test-vectors/transaction/anchor-receipt-v1.json`. The task body is
 * {@link WireComputeTask}, pinned by
 * `test-vectors/rpc/compute-task-rpc-v1.json`.
 */

/**
 * A receipt as it crosses the wire, inside an `AnchorReceipt` payload.
 *
 * Three byte representations coexist here, and that is the runtime's actual
 * serde output rather than a choice this package makes. Hex appears exactly
 * where the Rust type has a custom serializer: `Address` has its own
 * `impl Serialize`, and the 64-byte signature uses `serde_arr64`. The three
 * commitment fields and `metadata` are plain `[u8; 32]` and `Vec<u8>` with no
 * annotation, so they serialise as arrays of numbers.
 *
 * The general byte-encoding sentence in `rpc_v0.2.md` does not describe these
 * four fields; reconciling that wording is tracked separately.
 */
export interface WireReceipt {
  version: number;
  /** Array of 32 byte values, not hex. */
  task_id: number[];
  /** Array of 32 byte values, not hex. */
  input_commitment: number[];
  /** Array of 32 byte values, not hex. */
  output_commitment: number[];
  executor: Address;
  /** Array of byte values, not hex. */
  metadata: number[];
  signature: Signature;
}

/**
 * A compute task as it crosses the wire, inside a `ComputeTask` payload
 * (`rpc_v0.3` §4.4). Exactly the six fields of RFC 0005 §2.1; `task_id` is
 * not among them because it is derived, never transported.
 *
 * The same mixed byte representation as {@link WireReceipt}, for the same
 * reason: `submitter` and `executor` are `Address` on the Rust side and
 * serialise as hex; `salt`, `input_commitment` and `execution_spec` are plain
 * byte arrays and serialise as arrays of numbers. `execution_spec` is opaque:
 * the node never interprets it, and neither does this package.
 */
export interface WireComputeTask {
  version: number;
  submitter: Address;
  executor: Address;
  /** Array of 32 byte values, not hex. */
  salt: number[];
  /** Array of 32 byte values, not hex. Opaque; its derivation is not the chain's business. */
  input_commitment: number[];
  /** Array of 0..=1024 byte values, not hex. Exact bytes; never text. */
  execution_spec: number[];
}

export type TransactionPayload =
  | "None"
  | { AnchorReceipt: WireReceipt }
  | { ComputeTask: WireComputeTask };

/**
 * A transaction as this package returns it.
 *
 * `amount` is a `u128` and `nonce` a `u64` on the Rust side, and
 * `rpc_v0.2.md` §1 specifies both as JSON numbers. A JSON number token is
 * lexically unbounded, so the wire carries them exactly; JavaScript's
 * `number` does not, being integer-exact only to 2^53 − 1. Both are
 * therefore `bigint` here, and the client parses the response without
 * `JSON.parse` so the digits survive.
 *
 * Returned values are always `bigint`, never a union: a type that is
 * sometimes one and sometimes the other cannot be used without a check at
 * every site. For *input*, see {@link TransactionInput}.
 */
export interface Transaction {
  tx_type: TransactionType;
  sender: Address;
  receiver: Address;
  /** `u128` on the wire; see the note on this interface. */
  amount: bigint;
  /** `u64` on the wire. */
  nonce: bigint;
  payload: TransactionPayload;
  signature: Signature;
}

/**
 * A transaction as this package accepts it.
 *
 * `amount` and `nonce` may be a `bigint` or a safe non-negative `number`. A
 * safe number converts to `bigint` exactly, so accepting one rejects nothing
 * that was valid and keeps existing callers — `amount: 100, nonce: 0` —
 * working unchanged. A number that is *not* a safe integer is refused rather
 * than converted: JavaScript rounded it before this package saw it, and
 * widening it afterwards would only disguise that.
 *
 * {@link Transaction} is assignable to this type, so a value read back from
 * the chain can be resubmitted without conversion.
 */
export interface TransactionInput {
  tx_type: TransactionType;
  sender: Address;
  receiver: Address;
  /** `u128` on the wire, currently capped at `u64::MAX` by this SDK. */
  amount: number | bigint;
  /** `u64` on the wire. */
  nonce: number | bigint;
  payload: TransactionPayload;
  signature: Signature;
}

/**
 * Block header.
 *
 * `timestamp` and `height` are `u64` on the wire and `bigint` here.
 * `timestamp` carries the full type domain rather than a plausible range
 * because it is set by the block producer and no consensus rule bounds it,
 * so a reader must be able to represent any header a node will accept.
 */
export interface BlockHeader {
  parent_hash: Hash;
  state_root: Hash;
  transactions_root: Hash;
  timestamp: bigint;
  height: bigint;
  /**
   * The authority that produced and signed the block (RFC 0006 §3), the
   * last header field. Zero in the genesis block. The node checks it; this
   * decoder does not.
   */
  producer: Address;
}

/** Block body: the transactions included in the block, in order. */
export interface BlockBody {
  transactions: Transaction[];
}

/**
 * A block as returned by `get_block_by_height`: nested `{header, body}`,
 * not a flattened object.
 */
export interface Block {
  header: BlockHeader;
  body: BlockBody;
  /**
   * Ed25519 signature by `header.producer` over
   * BLAKE3("mbongo-block:v1" || chain_id || SCALE(header)) (RFC 0006 §3), the
   * last block field. Zero in the genesis block. The node verifies it; this
   * decoder does not.
   */
  producer_signature: Signature;
}

/**
 * Parameters for `get_block_by_height`, as sent.
 *
 * `height` is serialised as an exact JSON integer token, so the full `u64`
 * domain reaches the node unrounded.
 */
export interface GetBlockByHeightParams {
  height: bigint;
}

/**
 * The network a node says it runs: the `get_chain_info` result
 * (RFC 0006 section 7), exactly three keys.
 *
 * Only ever compared with the network the caller configured itself, through
 * {@link MbongoClient.verifyChain}. It is never the network to sign for: an
 * endpoint must not choose that.
 */
export interface ChainInfo {
  /** The full 32-byte chain identifier: `0x` + 64 lowercase hex characters. */
  chain_id: Hash;
  /** The hash of block 0: `0x` + 64 lowercase hex characters. */
  genesis_hash: Hash;
  /** The block producers of the genesis: exactly one in `mbongo-genesis:v1`. */
  authorities: [Address];
}

/**
 * Where a node says a transaction is: the `get_transaction_location` result
 * (RFC 0007 section 5.3), told apart by `status`.
 *
 * It is one node's statement, not a proof. Before acting on an `INCLUDED`
 * answer, a caller reads the block at `block_height`, establishes its hash,
 * and checks that the transaction at `position` has this hash (RFC 0007
 * section 4.1). The answer is not finality, not success, and not agreement
 * between nodes. `UNKNOWN` says only that this node holds no location for the
 * hash.
 */
export type TransactionLocation =
  | {
      status: "INCLUDED";
      /** The hash asked for. */
      transaction_hash: Hash;
      /**
       * The chain the node is bound to. Compare it with your own
       * configuration; never adopt it.
       */
      chain_id: Hash;
      /** The height of the block, the full `u64` exactly. */
      block_height: bigint;
      /** The hash of that block. */
      block_hash: Hash;
      /** The transaction's place in the block body, from 0: a `u32`. */
      position: number;
    }
  | {
      status: "UNKNOWN";
      /** The hash asked for. */
      transaction_hash: Hash;
      /** As for `INCLUDED`. */
      chain_id: Hash;
    };

/**
 * Why a node could not answer a location lookup: `data.reason` of its
 * `-32603` error, a closed set for this method (RFC 0007 section 5.4). None of
 * them means that the transaction is unknown.
 *
 * - `NOT_READY`: the node is bound to no chain.
 * - `STORAGE_UNAVAILABLE`: a read of its store failed.
 * - `INDEX_CORRUPT`: a stored value does not decode.
 * - `INDEX_INCONSISTENT`: the stored values decode, and contradict each other.
 */
export type TransactionLocationFailure =
  | "NOT_READY"
  | "STORAGE_UNAVAILABLE"
  | "INDEX_CORRUPT"
  | "INDEX_INCONSISTENT";

/** JSON-RPC 2.0 request envelope. `params` is omitted for methods that take none. */
export interface JSONRPCRequest {
  jsonrpc: "2.0";
  id: number;
  method: string;
  params?: unknown;
}

/** JSON-RPC 2.0 error object. */
export interface JSONRPCErrorObject {
  code: number;
  message: string;
  data?: unknown;
}

/** JSON-RPC 2.0 response, success or error. */
export type JSONRPCResponse<T> =
  | { jsonrpc: "2.0"; id: number | string | null; result: T }
  | { jsonrpc: "2.0"; id: number | string | null; error: JSONRPCErrorObject };
