// What a chat request is, as a `mbongo-job:v1` job. The formats are the existing ones: nothing here is a new contract.
import { canonical } from "./canonical.mjs";

export const RUNTIME = { accelerator_class: "cpu", family: "openai-chat-completions", revision: "experimental-1" };
/** A job that names its environment, so that someone else can compute its answer again: docs/architecture/INDEPENDENT_VERIFICATION.md */
export const REPLAYABLE = { ...RUNTIME, revision: "replayable-1" };
/** What a model server would otherwise choose by itself. A fraction is in thousandths. */
export const SAMPLING = {
  samplers: ["penalties", "dry", "top_k", "typ_p", "top_p", "min_p", "xtc", "temperature"],
  top_k: 40, min_p_milli: 50, typical_p_milli: 1000, repeat_penalty_milli: 1000, repeat_last_n: 64, presence_penalty_milli: 0,
  frequency_penalty_milli: 0, dry_multiplier_milli: 0, xtc_probability_milli: 0, mirostat: 0,
};
export const LIMITS = { inputBytes: 8192, outputBytes: 16384, schemaBytes: 4096, maxTokens: 512, wallMs: 180_000 };

/**
 * The job spec, in canonical bytes. `model` is { id, sha256 }: what the consumer asks for. With an environment, it can be computed
 * again. `blind` is random, and nobody reads it: the chain holds the hash of these bytes, and without it a schema or the settings
 * could be guessed from that hash.
 */
export function chatJob(model, p, environment = null, blind = null) {
  return canonical({
    workload: "mbongo-chat",
    runtime: environment ? REPLAYABLE : RUNTIME,
    artifacts: [], // not the model: the provider would read it into memory and copy it for every job
    input: { type: "canonical-json", max_bytes: LIMITS.inputBytes },
    output: { type: "canonical-json", max_bytes: LIMITS.outputBytes },
    limits: { max_wall_ms: LIMITS.wallMs, max_memory_mib: 256 }, // of the runner, not of the model server
    determinism: environment ? "BIT_EXACT_PINNED" : "NON_DETERMINISTIC",
    confidentiality: ["PUBLIC"],
    params: {
      model: model.id,
      model_sha256: model.sha256,
      max_tokens: p.maxTokens,
      seed: p.seed,
      temperature_milli: p.temperatureMilli,
      top_p_milli: p.topPMilli,
      ...(p.responseSchema && { response_schema: p.responseSchema }),
      ...(environment && { environment, sampling: SAMPLING }),
      ...(blind && { blind }),
    },
  });
}

/** The input. The chain holds only its hash, and the random salt keeps a short prompt from being guessed from that hash. */
export const chatInput = (messages, salt) => canonical({ messages, salt });
