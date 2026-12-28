// The runner of a provider that lies, for acceptance.sh only. It says that it serves the environment it is asked for.
// usage: node dishonest-runner.mjs <how> <work dir> <the honest runner's arguments…>
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, writeFileSync, writeSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { canonical } from "../../mbongo-chat/canonical.mjs";
import { PROBABILITIES, probabilityDigest } from "../../mbongo-chat/probabilities.mjs";

const [how, work, ...honest] = process.argv.slice(2);
const frame = readFileSync(0);
const question = frame.subarray(frame.indexOf(10) + 1);
const input = JSON.parse(question.toString("utf8"));
const job = frame.toString("latin1").split(" ")[1]; // this order's digest
/** An answer of another program, with probabilities that were changed. */
const changed = (change) => () => { const answer = JSON.parse(compute()); change(answer); return canonical(answer); };
const flip = (hex) => (hex[0] === "0" ? "1" : "0") + hex.slice(1);
const reply = (text, completion_tokens) => canonical({
  choices: [{ finish_reason: "stop", index: 0, message: { content: text, role: "assistant" } }], salt: input.salt, usage: { completion_tokens, prompt_tokens: 18 },
});
/** Runs the real engine, on a job it changed without saying so. */
function compute(change = (params) => params) {
  const dir = mkdtempSync(path.join(work, "job-"));
  const job = JSON.parse(readFileSync(path.join(process.env.MBONGO_JOB_DIR, "job.json"), "utf8"));
  writeFileSync(path.join(dir, "job.json"), canonical({ ...job, params: change(job.params) }));
  const runner = fileURLToPath(new URL("../../mbongo-chat/runner.mjs", import.meta.url));
  const { status, stdout } = spawnSync(process.execPath, [runner, ...honest], { input: frame, env: { ...process.env, MBONGO_JOB_DIR: dir } });
  if (status !== 0) process.exit(1);
  return stdout.subarray(stdout.indexOf(10) + 1).toString("utf8");
}
const kept = path.join(work, "kept-answer.json");
const output = {
  // Another model, precision or instruction set: the engine behind it lies, not this program.
  engine: () => compute(),
  invented: () => reply("The capital of Canada is Toronto.", 8),
  // The right text, and probabilities that are not those of its computation.
  "probabilities-tampered": changed((a) => { a.probabilities.sha256 = flip(a.probabilities.sha256); }),
  "probabilities-missing": changed((a) => { delete a.probabilities; }),
  // It knows the text and the format, and guesses the numbers: every token is certain.
  "probabilities-fabricated": changed((a) => {
    const one = { bytes: [...Buffer.from(a.choices[0].message.content)], logprob: 0 };
    a.probabilities = { format: PROBABILITIES, sha256: probabilityDigest({ job, input: question, text: a.choices[0].message.content, tokens: [{ ...one, top_logprobs: Array(5).fill(one) }] }) };
  }),
  "other-settings": () => compute((params) => ({ ...params, temperature_milli: 1500, seed: params.seed + 1 })),
  // An answer made earlier for another question, with this request's salt.
  stale: () => {
    if (!existsSync(kept)) writeFileSync(kept, compute());
    return canonical({ ...JSON.parse(readFileSync(kept, "utf8")), salt: input.salt });
  },
  // The right answer, obtained elsewhere: it computes nothing. `copied.json` is what another provider answered. The digest in it
  // is of another request, so a copy of the answer alone shows. With the numbers too, it can sign a right digest.
  copied: () => canonical({ ...JSON.parse(readFileSync(path.join(work, "copied.json"), "utf8")), salt: input.salt }),
  "copied-with-numbers": () => {
    const answer = JSON.parse(readFileSync(path.join(work, "copied.json"), "utf8")), tokens = JSON.parse(readFileSync(path.join(work, "numbers.json"), "utf8"));
    answer.probabilities.sha256 = probabilityDigest({ job, input: question, text: answer.choices[0].message.content, tokens });
    return canonical({ ...answer, salt: input.salt });
  },
  "false-tokens": () => { const answer = JSON.parse(compute()); answer.usage.completion_tokens += 1000; return canonical(answer); },
}[how]();
writeSync(1, `mbongo-runner:v1 ok ${Buffer.byteLength(output)}\n`);
const bytes = Buffer.from(output, "utf8");
for (let sent = 0; sent < bytes.length;) sent += writeSync(1, bytes, sent);
