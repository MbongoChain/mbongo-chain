// The providers this gateway may use, and which one answers a request. The operator adds each one, with admin.mjs: there is
// no discovery. What a provider DECLARES and what this gateway MEASURED are kept, and shown, apart.
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { ComputeError } from "./compute.mjs";
import { serverName } from "./relay.mjs";
import { replace } from "./users.mjs";

export const QUEUE = 4; // per provider: the running request and three behind it
const FRESH_MS = 10_000; // how long an answer about a provider's state is used
const REST_MS = 60_000; // how long a provider that failed is used only if no other can answer
const MEASURE_DAYS = 7;
// Failures that another provider may not repeat. The node is ours, and a bad request stays bad.
const ELSEWHERE = ["provider_unavailable", "provider_refused", "timeout", "inference_failed", "receipt_verification_failed", "busy"];

export const registry = (dir) => {
  const file = path.join(dir, "providers.json");
  return {
    /** Says why a provider gets no new request, or, with null, that it does again. */
    suspend(name, reason) {
      const providers = this.list();
      this.save(providers.map(({ suspended, ...e }) => (e.name !== name ? { ...e, ...(suspended && { suspended }) } : { ...e, ...(reason && { suspended: reason }) })));
    },
    list: () => (existsSync(file) ? JSON.parse(readFileSync(file, "utf8")).providers : []),
    save: (providers) => replace(file, { providers }),
  };
};

/**
 * Three real jobs, timed here: a question with a known answer, a long one, a long answer. What it shows is that the provider
 * holds its key, answers, and how long it takes from here. It cannot show which model ran, or on which hardware.
 */
export async function measure(compute, model, now = Date.now) {
  const items = Array.from({ length: 60 }, (_, i) => `Item ${i + 1} is in box ${(i * 7) % 50}.`).join(" ");
  const cases = [
    { name: "short", content: "What is 12 times 12? Only the number.", maxTokens: 8, expected: /144/ },
    { name: "long question", content: `${items} Which box holds item 3? Only the number.`, maxTokens: 16, expected: /14/ },
    { name: "long answer", content: "Count from one to sixty in words.", maxTokens: 160, expected: /twenty/i },
  ];
  const jobs = [];
  for (const { name, content, maxTokens, expected } of cases) {
    const r = await compute.infer({ model, messages: [{ role: "user", content }], maxTokens, temperatureMilli: 0, topPMilli: 1000, seed: 1 });
    jobs.push({
      name, task_id: r.mbongo.task_id, receipt_height: r.mbongo.receipt.height, duration_ms: r.mbongo.duration_ms,
      expected_answer: expected.test(r.content), answer_bytes: Buffer.byteLength(r.content),
      // The provider's own figure, kept because it must at least fit within ours.
      declared_inference_ms: r.mbongo.inference_ms, declared_time_fits: r.mbongo.inference_ms === null || r.mbongo.inference_ms <= r.mbongo.duration_ms,
    });
  }
  const issued = Math.floor(now() / 1000);
  const durations = jobs.map((j) => j.duration_ms).sort((a, b) => a - b);
  return {
    level: "CONTROL_PLANE_VERIFIED",
    verifier: "this gateway",
    issued_at: issued,
    expires_at: issued + MEASURE_DAYS * 86_400,
    model: `${model.id}@${model.sha256}`,
    "commercial.latency_ms": durations[1],
    receipts_verified: jobs.length,
    expected_answers: jobs.filter((j) => j.expected_answer).length,
    jobs,
  };
}

/** `compute` makes the connection for a registry entry. */
export function createPool({ entries, compute, models, now = Date.now }) {
  const live = new Map(); // executor and account → its connection, queue and state
  const identity = (e) => `${e.executor} ${e.url ?? e.endpoint_file} ${e.client_key_file}`;

  /** The registered providers now. A provider taken out of the registry gets no new request. */
  function current() {
    const list = entries();
    for (const key of live.keys()) if (!list.some((e) => identity(e) === key)) live.delete(key);
    return list.map((entry) => {
      const key = identity(entry);
      if (!live.has(key)) live.set(key, { compute: compute(entry), waiting: [], running: null, told: null, at: -Infinity, asking: null, failed: -Infinity });
      return Object.assign(live.get(key), { entry });
    });
  }

  // One at a time for each provider: its model server has one slot, and one account signs one task at a time. So each
  // provider needs an account of its own here.
  function next(p) {
    if (p.running || p.waiting.length === 0) return;
    p.running = p.waiting.shift();
    p.running.start().finally(() => { p.running = null; next(p); });
  }
  const depth = (p) => p.waiting.length + (p.running ? 1 : 0);
  /** `gone` is aborted when the caller leaves. Before its turn, the request is dropped. After, it cannot be: see README.md. */
  function enqueue(p, run, gone, onStatus) {
    if (gone.aborted) throw new ComputeError("cancelled", "The request was cancelled.");
    if (depth(p) >= QUEUE) throw new ComputeError("busy", "Too many requests at once. Try again shortly.");
    return new Promise((resolve, reject) => {
      const entry = { start: () => run().then(resolve, reject) };
      p.waiting.push(entry);
      gone.addEventListener("abort", () => {
        const at = p.waiting.indexOf(entry);
        if (at >= 0) p.waiting.splice(at, 1);
        reject(new ComputeError("cancelled", "The request was cancelled."));
      });
      onStatus({ status: "queued", provider: p.entry.name });
      next(p);
    });
  }

  /** The provider's declaration, asked again when it is old. */
  async function state(p) {
    if (now() - p.at > FRESH_MS) {
      p.asking ??= p.compute.declaration(models).then((told) => { p.told = told; p.at = now(); }, () => { p.told = null; p.at = now(); }).finally(() => { p.asking = null; });
      await p.asking;
    }
    return p.told;
  }
  const serves = (told, model) => (told?.declaration?.claims["x.mbongo.models"] ?? []).includes(`${model.id}@${model.sha256}`);
  const measured = (p) => (p.entry.measured?.expires_at * 1000 > now() ? p.entry.measured : null);
  const allowed = (user, p) => !user.providers || user.providers.includes(p.entry.name);
  // A provider that does not even claim isolation is for its own operator, unless a user was given it by name.
  const trusted = (user, p, told) => told?.declaration?.claims["x.mbongo.isolation"] === "ENFORCED" || user.operator === true || user.providers?.includes(p.entry.name) === true;

  /** What this user may use, with the state of each. */
  async function providers(user) {
    return Promise.all(current().filter((p) => allowed(user, p)).map(async (p) => {
      const told = await state(p);
      const claims = told?.declaration?.claims;
      return {
        name: p.entry.name,
        executor: p.entry.executor,
        state: p.entry.suspended ? "SUSPENDED" : told === null ? "UNREACHABLE" : told.refused ? "REFUSED" : !trusted(user, p, told) ? "NOT_ISOLATED" : claims["availability.state"],
        available: !p.entry.suspended && told?.eligible === true && trusted(user, p, told),
        queue: depth(p),
        queue_limit: QUEUE,
        models: models.filter((m) => serves(told, m)).map((m) => m.id),
        declared: claims ? { evidence: "CLAIM", claims } : null,
        measured: measured(p),
      };
    }));
  }

  /** Those that can answer this now. */
  async function candidates(user, request, tried) {
    const list = current().filter((p) => !p.entry.suspended && allowed(user, p) && !tried.includes(p.entry.name) && (request.provider === null || p.entry.name === request.provider));
    const ready = [];
    for (const p of list) {
      const told = await state(p);
      if (told?.eligible && serves(told, request.model) && trusted(user, p, told)) ready.push(p);
    }
    return ready;
  }
  /** One that did not fail lately, then the shortest queue, then the fastest that was measured here. */
  function best(ready) {
    const rank = (p) => [now() - p.failed < REST_MS ? 1 : 0, depth(p), measured(p)?.["commercial.latency_ms"] ?? Infinity];
    return ready.sort((a, b) => { const [x, y] = [rank(a), rank(b)]; const i = x.findIndex((v, n) => v !== y[n]); return i < 0 ? 0 : x[i] < y[i] ? -1 : 1; });
  }

  /**
   * Runs a request on the best provider. If it fails, the next one gets a NEW task, and the answer says so. A provider that
   * the user chose by name is the only one tried: who reads a conversation is the user's choice.
   */
  async function infer(user, request, gone, onStatus) {
    const attempts = [];
    for (;;) {
      const ready = await candidates(user, request, attempts.map((a) => a.provider));
      // Ranked and queued in one step: two requests at once must not both take the same idle provider.
      const [p, ...others] = best(ready);
      if (!p) {
        if (attempts.length === 0) throw new ComputeError("provider_unavailable", request.provider ? "This provider is not available now." : "No provider you may use is available now.");
        const last = attempts.at(-1);
        throw Object.assign(last.error, { attempts: attempts.map(({ error, ...a }) => a), message: attempts.length > 1 ? `${attempts.length} providers failed. The last one: ${last.error.message}` : last.error.message });
      }
      try {
        const r = await enqueue(p, () => p.compute.infer(request, (s) => onStatus({ provider: p.entry.name, ...s }), { elsewhere: others.length > 0 }), gone, onStatus);
        p.failed = -Infinity;
        return { ...r, mbongo: { ...r.mbongo, provider: p.entry.name, attempts: attempts.map(({ error, ...a }) => a) } };
      } catch (error) {
        if (!(error instanceof ComputeError) || !ELSEWHERE.includes(error.code)) throw error;
        if (error.code !== "busy") { p.failed = now(); p.at = -Infinity; }
        attempts.push({ provider: p.entry.name, code: error.code, task_id: error.evidence?.task_id ?? null, error });
        onStatus({ status: "failed_over", provider: p.entry.name, code: error.code });
      }
    }
  }
  /**
   * Where the provider of this name answers a private connection, if this user may use it: the same rules as for a request,
   * and an address that the operator registered for it (`private_url`). Nothing the provider says can change it.
   */
  async function permitted(user, name) {
    const p = current().find(({ entry }) => serverName("provider", entry.executor) === name);
    // The entry as checked here: the registry may change while the provider is asked, and what is returned is what was checked.
    const entry = p?.entry;
    if (!entry?.url || !entry.private_url || entry.suspended || !allowed(user, p)) return null;
    if (!trusted(user, p, await state(p))) return null;
    // And still so after the wait: a suspension or a removal during it wins.
    const now = current().find((q) => q.entry.executor === entry.executor)?.entry;
    return now && !now.suspended && now.private_url === entry.private_url && now.url === entry.url ? { url: entry.url, private_url: entry.private_url } : null;
  }
  return { providers, infer, permitted, names: () => entries().map((e) => e.name) };
}
