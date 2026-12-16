// Network identity, tip, one block and its transactions.
// usage: node 01-read-network.mjs [height]
import { transactionHash } from "../../../sdk/typescript/dist/index.js";
import { connect, fail, hex } from "./common.mjs";

try {
  const { client, info } = await connect();
  const tip = await client.getBlockHeight();
  console.log(`chain_id     ${info.chain_id}  (matches your configuration)`);
  console.log(`genesis_hash ${info.genesis_hash}`);
  console.log(`height       ${tip}`);

  const height = process.argv[2] === undefined ? tip : BigInt(process.argv[2]);
  const block = await client.getBlockByHeight(height);
  console.log(`\nblock ${block.header.height}  producer ${block.header.producer}`);
  console.log(`time  ${new Date(Number(block.header.timestamp) * 1000).toISOString()}`);
  console.log(`transactions ${block.body.transactions.length}`);
  for (const tx of block.body.transactions) {
    console.log(`  ${hex(transactionHash(tx))}  ${tx.tx_type}  amount=${tx.amount}  nonce=${tx.nonce}`);
  }
} catch (error) {
  fail(error);
}
