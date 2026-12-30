// A conceptual integration: an external application asks for one document extraction, and keeps
// its own record of the answer. Everything specific to the application stays here, off the chain.
//
// usage: node 04-document-extraction.mjs <document id> <text file>
// env:   MBONGO_MVP_BIN   path to the mbongo-mvp program
//        MBONGO_GENESIS   the network's genesis file; unset means the built-in dev network
//        and what mbongo-mvp reads itself: MBONGO_MVP_KEY_FILE, MBONGO_MVP_EXECUTOR, MBONGO_MVP_FRONT,
//        MBONGO_MVP_RPC_URL, MBONGO_MVP_REST_URL
//
// SYNTHETIC DATA ONLY. The provider reads the document in clear.
import { spawn } from "node:child_process";

/** What each exit code of mbongo-mvp means for an application. */
const OUTCOMES = {
  0: "verified",
  4: "try-again-later", // the service or the node cannot be reached
  6: "try-again-later", // no answer within the wait
  7: "failed",
  10: "rejected", // the receipt or the result does not verify
  11: "rejected", // verified, but not the expected shape
  12: "rejected", // the result looks as if it followed instructions hidden in the document
};

function run(program, args) {
  return new Promise((resolve, reject) => {
    const child = spawn(program, args, { stdio: ["ignore", "pipe", "ignore"] }); // no shell
    const out = [];
    child.stdout.on("data", (chunk) => out.push(chunk));
    child.on("error", reject);
    child.on("close", (code) => resolve({ code, stdout: Buffer.concat(out).toString("utf8") }));
  });
}

const [documentId, file] = process.argv.slice(2);
if (!documentId || !file || !process.env.MBONGO_MVP_BIN) {
  console.error("usage: MBONGO_MVP_BIN=<path> node 04-document-extraction.mjs <document id> <text file>");
  process.exitCode = 2;
} else {
  const network = process.env.MBONGO_GENESIS ? ["--genesis", process.env.MBONGO_GENESIS] : ["--dev"];
  const { code, stdout } = await run(process.env.MBONGO_MVP_BIN, [
    ...network, "submit", file, "--wait", "--timeout", "300", "--json", "--show-result",
  ]);
  const outcome = OUTCOMES[code] ?? "misconfigured";
  const report = stdout.trim() ? JSON.parse(stdout) : {};
  // Use the content only when every check passed. Even then, a person decides.
  const usable = outcome === "verified";
  const record = {
    documentId,
    outcome,
    needsHumanReview: true,
    profile: usable ? JSON.parse(report.result_canonical) : null,
    evidence: report.task_id ? { taskId: report.task_id, taskHeight: report.task_height, receiptHeight: report.receipt_height } : null,
  };
  console.log(JSON.stringify(record, null, 2));
  if (!usable) process.exitCode = 1;
}
