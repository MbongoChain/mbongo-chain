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
  if (/CONSUMER_/.test(line)) return new ComputeError("provider_refused", "The provider does not accept this gateway’s account, or its limits are reached.");
  if (/^provider unavailable|PROVIDER_/.test(line)) return new ComputeError("provider_unavailable", "The provider cannot be reached.");
  if (/^chain/.test(line)) return new ComputeError("node_unavailable", "The node cannot be reached, or did not accept the task.");
  return new ComputeError("inference_failed", "The provider could not run this request.");
}

/** What the consumer's own node says. Nothing is submitted unless it is ready. */
export function createNode(config) {
  const client = new MbongoClient(config.rpc_url);
  const chainId = Buffer.from(config.chain_id.replace(/^0x/, ""), "hex");
  return {
    client,
    async status() {
      try {
        await client.verifyChain(chainId);
        const status = await (await fetch(`${config.rest_url}/status`, { signal: AbortSignal.timeout(3000) })).json();
        return { ready: status.ready && status.accepts_transactions, height: status.height };
      } catch { return { ready: false, height: null }; }
    },
  };
}

/** Runs job_client. Resolves with its exit code and what it printed, and never rejects. */
function jobClient(config, args) {
  const provider = config.endpoint_file ? ["--provider-endpoint", config.endpoint_file] : ["--provider", config.provider_url, "--executor", config.executor.replace(/^0x/, "")];
  const child = spawn(config.job_client, [...(config.genesis ? ["--genesis", config.genesis] : ["--dev"]), ...provider, "--key-file", config.client_key_file, ...args], { stdio: ["ignore", "pipe", "pipe"], windowsHide: true });
  let stdout = "", stderr = "";
  child.stdout.on("data", (d) => { stdout += d; });
  child.stderr.on("data", (d) => { stderr += d; });
  const ended = new Promise((resolve) => {
    child.on("error", () => resolve({ exit: -1, stdout, line: "" }));
    child.on("close", (exit) => resolve({ exit, stdout, line: stderr.split("\n").filter((l) => l.startsWith("error: ")).pop()?.slice(7).trim() ?? "" }));
  });
  return { ended, kill: () => child.kill() };
}

const PROBE_MS = 5000;
const PROBES = 3; // failures in a row, before a request is taken elsewhere

/** One provider, through one account of this gateway. */
export function createCompute(config) {
  const node = createNode(config);
  const { client } = node;
  const executor = Buffer.from(config.executor.replace(/^0x/, ""), "hex");

  /** What the provider declares, signed and current, and whether it can serve one of these models now. Null: it does not answer. */
  async function declaration(models = [config.model]) {
    const wanted = models.flatMap((m) => ["--model", `${m.id}@${m.sha256}`]);
    const { exit, stdout, line } = await jobClient(config, ["--declaration", ...wanted, "--timeout-secs", "5"]).ended;
    if (exit === 0) return JSON.parse(stdout);
    return /CONSUMER_/.test(line) ? { refused: line } : null;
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

  /** `elsewhere`: another provider could answer, so this one is left if it stops answering. Otherwise it is waited for. */
  async function infer(request, onStatus = () => {}, { elsewhere = false } = {}) {
    const started = performance.now();
    const model = request.model ?? config.model;
    if (!(await node.status()).ready) throw new ComputeError("node_unavailable", "The node is not ready.");
    const told = await declaration([model]);
    if (told?.refused) throw classify(told.refused);
    if (!told?.eligible) throw new ComputeError("provider_unavailable", told ? "The provider cannot serve this model now." : "The provider cannot be reached.");

    const spec = Buffer.from(chatJob(model, request));
    const input = Buffer.from(chatInput(request.messages, randomBytes(32).toString("hex")));
    const commitment = inputCommitment(input);
    const found = { next: (await client.getBlockHeight()) + 1n };
    const dir = mkdtempSync(path.join(config.work_dir, "request-"));
    try {
      writeFileSync(path.join(dir, "job.json"), spec, { mode: 0o600 });
      writeFileSync(path.join(dir, "input.json"), input, { mode: 0o600 });
      onStatus({ status: "submitting" });
      const job = jobClient(config, [
        "--rpc-url", config.rpc_url, "--rest-url", config.rest_url,
        "--job-spec", path.join(dir, "job.json"), "--input", path.join(dir, "input.json"),
        "--timeout-secs", String(config.timeout_secs),
      ]);
      let result, gone = 0, left = false, running = false;
      job.ended.then((r) => { result = r; });
      const watch = elsewhere ? setInterval(async () => {
        gone = (await declaration([model]))?.eligible ? 0 : gone + 1;
        if (gone >= PROBES && !result) { left = true; job.kill(); }
      }, PROBE_MS) : null;
      try {
        while (!result) {
          await sleep(300);
          try { await scan(found, commitment); } catch { /* job_client reports a node that stays away */ }
          if (found.task && !running) {
            running = true;
            onStatus({ status: "running", ...evidence(found) });
          }
        }
      } finally { clearInterval(watch); }
      if (left) throw new ComputeError("provider_unavailable", "The provider stopped answering.", evidence(found));
      if (result.exit !== 0) {
        const error = classify(result.line);
        error.evidence = evidence(found);
        throw error;
      }
      const { stdout } = result;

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
  return { node, declaration, infer };
}

export const readKey = (file) => readFileSync(file, "utf8").trim();
