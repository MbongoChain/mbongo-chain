// Finds a task and its receipt in a range of blocks, and checks both without trusting the node's word.
// usage: node 03-verify-receipt.mjs <task id> <from height> [number of blocks, 100 by default, 2000 at most]
// The chain has no lookup by task id: record the height when you submit.
import {
  assertReceiptBoundToTask, computeTaskId, computeTasksInBlock, receiptsInBlock, verifyReceiptSignature,
} from "../../../sdk/typescript/dist/index.js";
import { bytes32, connect, fail, hex } from "./common.mjs";

try {
  const [id, from, count = "100"] = process.argv.slice(2);
  if (!id || !from) throw new Error("usage: node 03-verify-receipt.mjs <task id> <from height> [number of blocks]");
  const taskId = hex(bytes32(id, "task id"));
  const { client } = await connect();
  const first = BigInt(from);
  const tip = await client.getBlockHeight();
  const wanted = first + BigInt(Math.min(Number(count), 2000)) - 1n;
  const last = wanted < tip ? wanted : tip;

  let task, receipt;
  for (let height = first; height <= last && !receipt; height++) {
    const block = await client.getBlockByHeight(height);
    for (const found of computeTasksInBlock(block)) {
      if (hex(computeTaskId(found)) === taskId) task = { value: found, height };
    }
    for (const found of receiptsInBlock(block)) {
      if (hex(found.taskId) === taskId) receipt = { value: found, height };
    }
  }
  if (!task) throw new Error(`no such task in blocks ${first} to ${last}`);
  console.log(`task     block ${task.height}   Explorer: /block/${task.height}`);
  console.log(`executor ${hex(task.value.executor)}`);
  if (!receipt) throw new Error(`the task has no receipt up to block ${last}`);
  console.log(`receipt  block ${receipt.height}   Explorer: /block/${receipt.height}`);

  if (!verifyReceiptSignature(receipt.value)) throw new Error("the receipt's signature is not valid");
  assertReceiptBoundToTask(receipt.value, task.value); // task id, input and executor
  console.log("signature          valid, by the executor the task names");
  console.log("bound to the task  yes");
  console.log(`output commitment  ${hex(receipt.value.outputCommitment)}`);
  console.log("\nThis proves who signed, and for which task. It does not prove that the result is right.");
} catch (error) {
  fail(error);
}
