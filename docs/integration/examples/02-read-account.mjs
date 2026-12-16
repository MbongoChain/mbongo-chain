// Balance and nonce of one account, as this node sees them. Optionally, the status of a transaction.
// usage: node 02-read-account.mjs <address> [transaction hash]
import { bytes32, connect, fail, hex, REST_URL } from "./common.mjs";

async function get(path) {
  const response = await fetch(REST_URL + path);
  const text = await response.text();
  if (!response.ok) throw new Error(`GET ${path}: HTTP ${response.status} ${text}`);
  return JSON.parse(text);
}

try {
  const [address, hash] = process.argv.slice(2);
  if (!address) throw new Error("usage: node 02-read-account.mjs <address> [transaction hash]");
  await connect();
  const account = await get(`/accounts/${hex(bytes32(address, "address"))}`);
  // A balance is a whole number of test units, as a decimal string. Keep it exact: no Number().
  console.log(`address ${account.address}\nbalance ${BigInt(account.balance)} test units\nnonce   ${account.nonce}`);
  if (hash) {
    const tx = await get(`/transactions/${hex(bytes32(hash, "transaction hash"))}/status`);
    console.log(`transaction ${tx.hash}: ${tx.status}`);
  }
} catch (error) {
  fail(error);
}
