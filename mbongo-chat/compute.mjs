// One chat request through Mbongo Compute: the existing `job_client` submits it, and this file checks the outcome again,
// on its own, from the blocks of the consumer's node. This side is a CONSUMER: it knows nothing about the model server.
import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { pathToFileURL } from "node:url";
import {
  MbongoClient, assertReceiptBoundToTask, computeTaskId, computeTasksInBlock, receiptsInBlock, verifyReceiptSignature,
} from "../sdk/typescript/dist/index.js";
import { chatInput, chatJob } from "./job.mjs";

const fromSdk = createRequire(new URL("../sdk/typescript/package.json", import.meta.url));
const { blake3 } = await import(pathToFileURL(fromSdk.resolve("@noble/hashes/blake3.js")));
const hash = (domain, bytes) => Buffer.from(blake3(Buffer.concat([Buffer.from(domain), bytes])));
const hex = (bytes) => "0x" + Buffer.from(bytes).toString("hex");
const same = (a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b)) === 0;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// RFC 0005 section 2.4, and crates/mbongo-compute/src/job/spec.rs
export const inputCommitment = (bytes) => hash("mbongo:compute-input:v1", bytes);
export const outputCommitment = (bytes) => hash("mbongo:compute-output:v1", bytes);
export const executionSpec = (spec) => Buffer.concat([Buffer.from("mbongo-job:v1"), hash("mbongo:job-spec:v1", spec)]);

export class ComputeError extends Error {
  constructor(code, message, evidence) {
    super(message);
    this.code = code;
    this.evidence = evidence;
  }
}

/** Every check between a receipt and the bytes in hand. Returns the names of the checks, or throws. */
export function verifyExecution({ task, receipt, executor, spec, input, output }) {
  const checks = [
    ["The task on the chain is for this request", () => same(task.inputCommitment, inputCommitment(input)) && same(task.executionSpec, executionSpec(spec))],
    ["The task names the expected provider", () => same(task.executor, executor)],
    ["The provider signed the receipt", () => verifyReceiptSignature(receipt)],
    ["The receipt is for this task", () => { assertReceiptBoundToTask(receipt, task); return true; }],
    ["The receipt covers exactly these answer bytes", () => same(receipt.outputCommitment, outputCommitment(output))],
  ];
  for (const [name, passes] of checks) {
    let ok = false;
    try { ok = passes(); } catch { /* a check that cannot be made is not passed */ }
    if (!ok) throw new ComputeError("receipt_verification_failed", `The answer is withheld, because this check did not pass: “${name}”.`);
  }
  return checks.map(([name]) => name);
}

/** The answer inside verified bytes. A provider can sign anything, so its shape is checked too. */
export function readAnswer(output) {
  const count = (n) => Number.isSafeInteger(n) && n >= 0;
  let answer;
  try { answer = JSON.parse(output.toString("utf8")); } catch { /* refused below */ }
  const choice = answer?.choices?.[0];
  if (typeof choice?.message?.content !== "string" || !["stop", "length"].includes(choice.finish_reason)
    || !count(answer.inference_ms) || !count(answer.usage?.prompt_tokens) || !count(answer.usage?.completion_tokens)) {
    throw new ComputeError("inference_failed", "The provider signed something that is not an answer.");
  }
  return { content: choice.message.content, finishReason: choice.finish_reason, usage: { prompt_tokens: answer.usage.prompt_tokens, completion_tokens: answer.usage.completion_tokens }, inferenceMs: answer.inference_ms };
}

/** The tasks and receipts of one block, each with its position. One that cannot be read is nobody's here, and is skipped. */
export function recordsInBlock(block) {
  const tasks = [], receipts = [];
  for (const [index, transaction] of block.body.transactions.entries()) {
    const one = { body: { transactions: [transaction] } };
    try { for (const value of computeTasksInBlock(one)) tasks.push({ index, value }); } catch { /* skipped */ }
    try { for (const value of receiptsInBlock(one)) receipts.push({ index, value }); } catch { /* skipped */ }
  }
  return { tasks, receipts };
}

/** What went wrong, from job_client's one-line error. */
export function classify(line) {
  if (/^verification failed/.test(line)) return new ComputeError("receipt_verification_failed", "The answer is withheld, because it or its receipt did not pass verification.");
  if (/JOB_LIMIT_WALL_TIME|^timed out/.test(line)) return new ComputeError("timeout", "The provider did not finish in time.");
  if (/^provider unavailable|PROVIDER_/.test(line)) return new ComputeError("provider_unavailable", "The provider cannot be reached.");
  if (/^chain/.test(line)) return new ComputeError("node_unavailable", "The node cannot be reached, or did not accept the task.");
  return new ComputeError("inference_failed", "The provider could not run this request.");
}

export function createCompute(config) {
  const client = new MbongoClient(config.rpc_url);
  const chainId = Buffer.from(config.chain_id.replace(/^0x/, ""), "hex");
  const executor = Buffer.from(config.executor.replace(/^0x/, ""), "hex");
  const network = config.genesis ? ["--genesis", config.genesis] : ["--dev"];

  /** Nothing is submitted unless the node and the provider both answer. */
  async function available() {
    let node = false, provider = false, height = null;
    try {
      await client.verifyChain(chainId);
      const status = await (await fetch(`${config.rest_url}/status`, { signal: AbortSignal.timeout(3000) })).json();
      node = status.ready && status.accepts_transactions;
      height = status.height;
    } catch { /* reported as not available */ }
    try {
      await fetch(`${config.provider_url}/v1/capabilities`, { signal: AbortSignal.timeout(3000) });
      provider = true; // any answer: the request is not signed
    } catch { /* reported as not available */ }
    return { node, provider, height };
  }

  /** Reads new blocks until `found` holds this request's task, then its receipt. */
  async function scan(found, commitment) {
    const tip = await client.getBlockHeight();
    for (; found.next <= tip; found.next++) {
      const { tasks, receipts } = recordsInBlock(await client.getBlockByHeight(found.next));
      const height = Number(found.next);
      const task = tasks.find((t) => same(t.value.inputCommitment, commitment));
      if (!found.task && task) found.task = { height, ...task, id: computeTaskId(task.value) };
      const receipt = found.task && receipts.find((t) => same(t.value.taskId, found.task.id));
      if (!found.receipt && receipt) found.receipt = { height, ...receipt };
    }
  }

  const link = ({ height, index }) => ({
    height, index, explorer_url: config.explorer_url ? `${config.explorer_url}/block/${height}/tx/${index}` : null,
  });
  const evidence = (found) => ({
    executor: hex(executor),
    task_id: found.task ? hex(found.task.id) : null,
    task: found.task ? link(found.task) : null,
    receipt: found.receipt ? link(found.receipt) : null,
  });

  async function infer(request, onStatus = () => {}) {
    const started = performance.now();
    const ready = await available();
    if (!ready.node) throw new ComputeError("node_unavailable", "The node is not ready.");
    if (!ready.provider) throw new ComputeError("provider_unavailable", "The provider cannot be reached.");

    const spec = Buffer.from(chatJob(config.model, request));
    const input = Buffer.from(chatInput(request.messages, randomBytes(32).toString("hex")));
    const commitment = inputCommitment(input);
    const found = { next: (await client.getBlockHeight()) + 1n };
    const dir = mkdtempSync(path.join(config.work_dir, "request-"));
    try {
      writeFileSync(path.join(dir, "job.json"), spec, { mode: 0o600 });
      writeFileSync(path.join(dir, "input.json"), input, { mode: 0o600 });
      onStatus({ status: "submitting" });
      const child = spawn(config.job_client, [
        ...network, "--provider", config.provider_url, "--executor", config.executor.replace(/^0x/, ""),
        "--rpc-url", config.rpc_url, "--rest-url", config.rest_url, "--key-file", config.client_key_file,
        "--job-spec", path.join(dir, "job.json"), "--input", path.join(dir, "input.json"),
        "--timeout-secs", String(config.timeout_secs),
      ], { stdio: ["ignore", "pipe", "pipe"], windowsHide: true });
      let stdout = "", stderr = "", exit;
      child.stdout.on("data", (d) => { stdout += d; });
      child.stderr.on("data", (d) => { stderr += d; });
      child.on("error", () => { exit ??= -1; });
      child.on("close", (code) => { exit ??= code; });

      let told = false;
      while (exit === undefined) {
        await sleep(300);
        try { await scan(found, commitment); } catch { /* job_client reports a node that stays away */ }
        if (found.task && !told) {
          told = true;
          onStatus({ status: "running", ...evidence(found) });
        }
      }
      if (exit !== 0) {
        const line = stderr.split("\n").filter((l) => l.startsWith("error: ")).pop()?.slice(7).trim() ?? "";
        const error = classify(line);
        error.evidence = evidence(found);
        throw error;
      }

      onStatus({ status: "verifying", ...evidence(found) });
      const output = Buffer.from(JSON.parse(stdout).output, "hex");
      try { await scan(found, commitment); } catch { throw new ComputeError("node_unavailable", "The node cannot be reached: the receipt was not verified.", evidence(found)); }
      if (!found.task || !found.receipt) {
        throw new ComputeError("receipt_verification_failed", "The answer is withheld, because its task or its receipt is not on the chain.", evidence(found));
      }
      let checks, answer;
      try {
        checks = verifyExecution({ task: found.task.value, receipt: found.receipt.value, executor, spec, input, output });
        answer = readAnswer(output);
      } catch (error) {
        error.evidence = evidence(found);
        throw error;
      }
      return {
        content: answer.content,
        finishReason: answer.finishReason,
        usage: answer.usage,
        mbongo: {
          status: "verified",
          ...evidence(found),
          checks,
          duration_ms: Math.round(performance.now() - started),
          inference_ms: answer.inferenceMs,
          model_identity: "declared by the provider, not verified",
        },
      };
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }
  return { available, infer };
}

export const readKey = (file) => readFileSync(file, "utf8").trim();
