// Shared by the examples. Configuration comes from the environment, never from the node.
import { MbongoClient } from "../../../sdk/typescript/dist/index.js";

export const RPC_URL = process.env.MBONGO_RPC_URL ?? "http://127.0.0.1:9944/rpc";
export const REST_URL = process.env.MBONGO_REST_URL ?? "http://127.0.0.1:8080";
// The built-in dev network (`mbongo-node --dev`). Set MBONGO_CHAIN_ID for any other.
const DEV_CHAIN_ID = "0x2fd700acc09b3d1752ca6fe21e7d6f4844917c5a9fcd41a34fe1d13d7deed1a4";

export const hex = (bytes) => "0x" + Buffer.from(bytes).toString("hex");

export function bytes32(value, what) {
  const body = String(value).replace(/^0x/, "");
  if (!/^[0-9a-f]{64}$/.test(body)) throw new Error(`${what}: expected 64 lowercase hex characters`);
  return new Uint8Array(Buffer.from(body, "hex"));
}

/** A client, once the node has proven to be on the network you configured. */
export async function connect() {
  const client = new MbongoClient(RPC_URL);
  const info = await client.verifyChain(bytes32(process.env.MBONGO_CHAIN_ID ?? DEV_CHAIN_ID, "MBONGO_CHAIN_ID"));
  return { client, info };
}

export function fail(error) {
  console.error(`${error?.name ?? "Error"}: ${error?.message ?? error}`);
  process.exitCode = 1; // not process.exit(): open connections close first
}
