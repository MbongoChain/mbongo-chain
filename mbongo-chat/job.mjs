// What a chat request is, as a `mbongo-job:v1` job. The formats are the existing ones: nothing here is a new contract.
import { canonical } from "./canonical.mjs";

export const RUNTIME = { accelerator_class: "cpu", family: "openai-chat-completions", revision: "experimental-1" };
export const LIMITS = { inputBytes: 8192, outputBytes: 16384, schemaBytes: 4096, maxTokens: 512, wallMs: 180_000 };

/** The job spec, in canonical bytes. `model` is { id, sha256 }: what the consumer asks for. */
export function chatJob(model, p) {
  return canonical({
    workload: "mbongo-chat",
    runtime: RUNTIME,
    artifacts: [], // not the model: the provider would read it into memory and copy it for every job
    input: { type: "canonical-json", max_bytes: LIMITS.inputBytes },
    output: { type: "canonical-json", max_bytes: LIMITS.outputBytes },
    limits: { max_wall_ms: LIMITS.wallMs, max_memory_mib: 256 }, // of the runner, not of the model server
    determinism: "NON_DETERMINISTIC",
    confidentiality: ["PUBLIC"],
    params: {
      model: model.id,
      model_sha256: model.sha256,
      max_tokens: p.maxTokens,
      seed: p.seed,
      temperature_milli: p.temperatureMilli,
      top_p_milli: p.topPMilli,
      ...(p.responseSchema && { response_schema: p.responseSchema }),
    },
  });
}

/** The input. The chain holds only its hash, and the random salt keeps a short prompt from being guessed from that hash. */
export const chatInput = (messages, salt) => canonical({ messages, salt });
