/**
 * A block as the node serves it. `u64` fields are `bigint`, read exactly by
 * `lib/exact-json.ts`: a JavaScript `number` would lose digits past 2^53 - 1.
 */
export interface BlockHeader {
  parent_hash: string;
  state_root: string;
  transactions_root: string;
  timestamp: bigint;
  height: bigint;
}

export interface Block {
  header: BlockHeader;
  body: {
    transactions: unknown[];
  };
}
