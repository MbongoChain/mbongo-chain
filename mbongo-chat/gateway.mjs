// The inference gateway: an OpenAI-style API and the Mbongo Chat page, on loopback, in front of Mbongo Compute.
// No dependency, no CORS, one key for everything but the page's own files.
import { createHash, randomInt, randomUUID, timingSafeEqual } from "node:crypto";
import { readFileSync } from "node:fs";
import http from "node:http";
import { ComputeError } from "./compute.mjs";
import { chatInput, LIMITS } from "./job.mjs";

const BODY_BYTES = 32_768;
const MESSAGES = 64;
const QUEUE = 4; // the running request and three behind it
const ROLES = ["system", "user", "assistant"];
const FIELDS = [
  "model", "messages", "stream", "max_tokens", "max_completion_tokens", "temperature", "top_p", "seed", "response_format", "n", "user",
];
const HTTP_STATUS = {
  invalid_request: 400, unauthorized: 401, forbidden: 403, not_found: 404, method_not_allowed: 405, request_too_large: 413,
  busy: 429, inference_failed: 502, receipt_verification_failed: 502, node_unavailable: 503, provider_unavailable: 503, timeout: 504,
};
const PAGE = {
  "/": ["index.html", "text/html; charset=utf-8"],
  "/app.js": ["app.js", "text/javascript; charset=utf-8"],
  "/style.css": ["style.css", "text/css; charset=utf-8"],
};
const SECURITY = {
  "cache-control": "no-store",
  "content-security-policy": "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
  "cross-origin-opener-policy": "same-origin",
  "cross-origin-resource-policy": "same-origin",
  "referrer-policy": "no-referrer",
  "x-content-type-options": "nosniff",
};

const bad = (message) => new ComputeError("invalid_request", message);
const digest = (text) => createHash("sha256").update(text).digest();

/** An OpenAI chat request, checked and bounded. Anything it cannot honour is refused, never ignored. */
export function parseRequest(body, model) {
  if (body === null || typeof body !== "object" || Array.isArray(body)) throw bad("The body must be a JSON object.");
  const unknown = Object.keys(body).find((k) => !FIELDS.includes(k));
  if (unknown) throw bad(`Not supported: ${unknown.slice(0, 40)}.`);
  if (body.model !== model.id) throw new ComputeError("not_found", "This model is not available.");
  if ((body.n ?? 1) !== 1) throw bad("n must be 1.");

  if (!Array.isArray(body.messages) || body.messages.length === 0) throw bad("messages must be a list with at least one message.");
  if (body.messages.length > MESSAGES) throw bad(`At most ${MESSAGES} messages.`);
  const messages = body.messages.map((m) => {
    if (!ROLES.includes(m?.role)) throw bad(`A message's role must be one of: ${ROLES.join(", ")}.`);
    const parts = Array.isArray(m.content) ? m.content : [{ type: "text", text: m.content }];
    if (parts.some((p) => p?.type !== "text" || typeof p.text !== "string")) throw bad("A message's content must be text.");
    return { role: m.role, content: parts.map((p) => p.text).join("").toWellFormed() };
  });
  if (messages.at(-1).role !== "user" || !messages.at(-1).content.trim()) throw bad("The last message must be from the user, and not empty.");
  if (Buffer.byteLength(chatInput(messages, "0".repeat(64))) > LIMITS.inputBytes) {
    throw bad(`The conversation is too long: at most ${LIMITS.inputBytes} bytes. Start a new one.`);
  }

  const number = (name, value, low, high) => {
    if (typeof value !== "number" || !(value >= low && value <= high)) throw bad(`${name} must be between ${low} and ${high}.`);
    return value;
  };
  const integer = (name, value, low, high) => {
    if (!Number.isInteger(number(name, value, low, high))) throw bad(`${name} must be a whole number.`);
    return value;
  };
  const format = body.response_format ?? { type: "text" };
  let responseSchema;
  if (format.type === "json_schema") {
    if (typeof format.json_schema?.schema !== "object" || format.json_schema.schema === null) throw bad("response_format needs a schema.");
    responseSchema = JSON.stringify(format.json_schema.schema);
    if (Buffer.byteLength(responseSchema) > LIMITS.schemaBytes) throw bad(`The schema is too long: at most ${LIMITS.schemaBytes} bytes.`);
  } else if (format.type !== "text") throw bad("response_format must be text or json_schema.");
  if (body.stream !== undefined && typeof body.stream !== "boolean") throw bad("stream must be true or false.");

  return {
    stream: body.stream === true,
    messages,
    maxTokens: integer("max_tokens", body.max_completion_tokens ?? body.max_tokens ?? LIMITS.maxTokens, 1, LIMITS.maxTokens),
    temperatureMilli: Math.round(number("temperature", body.temperature ?? 0.7, 0, 2) * 1000),
    topPMilli: Math.round(number("top_p", body.top_p ?? 0.8, 0.001, 1) * 1000),
    seed: integer("seed", body.seed ?? randomInt(2 ** 32 - 1), 0, 2 ** 32 - 1),
    responseSchema,
  };
}

export function createGateway({ compute, model, apiKey, port }) {
  const keyDigest = digest(apiKey);
  const hosts = [`127.0.0.1:${port}`, `localhost:${port}`];
  const files = Object.fromEntries(Object.entries(PAGE).map(([route, [name, type]]) => [route, { type, body: readFileSync(new URL(`public/${name}`, import.meta.url)) }]));
  const waiting = [];
  let running = false;

  // One at a time: the model server has one slot, and the consumer's account signs one task at a time.
  function next() {
    if (running || waiting.length === 0) return;
    running = true;
    const { start } = waiting.shift();
    start().finally(() => { running = false; next(); });
  }
  /** `gone` is aborted when the caller leaves. Before its turn, the request is dropped. After, it cannot be: see README.md. */
  function enqueue(run, gone, onStatus) {
    if (waiting.length + (running ? 1 : 0) >= QUEUE) throw new ComputeError("busy", "Too many requests at once. Try again shortly.");
    return new Promise((resolve, reject) => {
      const entry = { start: () => run().then(resolve, reject) };
      waiting.push(entry);
      gone.addEventListener("abort", () => {
        const at = waiting.indexOf(entry);
        if (at >= 0) waiting.splice(at, 1);
        reject(new ComputeError("cancelled", "The request was cancelled."));
      });
      onStatus({ status: "queued" });
      next();
    });
  }

  const send = (res, status, value) => {
    res.writeHead(status, { ...SECURITY, "content-type": "application/json; charset=utf-8" });
    res.end(JSON.stringify(value));
  };
  const describe = (error) => {
    const known = error instanceof ComputeError;
    if (!known) console.error(`gateway: ${error?.name ?? "error"}`); // a name only: a message could hold a prompt
    return {
      error: {
        message: known ? error.message : "Internal error.",
        type: known && HTTP_STATUS[error.code] < 500 ? "invalid_request_error" : "server_error",
        param: null,
        code: known ? error.code : "internal_error",
      },
      ...(error?.evidence && { mbongo: { status: "not_verified", ...error.evidence } }),
    };
  };

  function body(req) {
    return new Promise((resolve, reject) => {
      const chunks = [];
      let size = 0;
      req.on("data", (chunk) => {
        size += chunk.length;
        if (size > BODY_BYTES) {
          req.removeAllListeners("data").resume();
          reject(new ComputeError("request_too_large", `At most ${BODY_BYTES} bytes.`));
        } else chunks.push(chunk);
      });
      req.on("end", () => {
        try { resolve(JSON.parse(Buffer.concat(chunks).toString("utf8"))); } catch { reject(bad("The body is not JSON.")); }
      });
      req.on("error", reject);
    });
  }

  async function complete(req, res) {
    if (!/^application\/json\b/i.test(req.headers["content-type"] ?? "")) throw bad("The content type must be application/json.");
    const request = parseRequest(await body(req), model);
    const left = new AbortController();
    res.on("close", () => { if (!res.writableEnded) left.abort(); });
    const base = { id: `chatcmpl-${randomUUID()}`, created: Math.floor(Date.now() / 1000), model: model.id };

    if (!request.stream) {
      const r = await enqueue(() => compute.infer(request), left.signal, () => {});
      return send(res, 200, {
        ...base,
        object: "chat.completion",
        choices: [{ index: 0, message: { role: "assistant", content: r.content }, finish_reason: r.finishReason }],
        usage: { ...r.usage, total_tokens: r.usage.prompt_tokens + r.usage.completion_tokens },
        mbongo: r.mbongo,
      });
    }

    // The answer comes in one piece, once its receipt is verified. Before it, empty chunks carry the request's progress.
    const write = (value) => { if (!res.destroyed) res.write(`data: ${JSON.stringify(value)}\n\n`); };
    const chunk = (delta, finish_reason, mbongo) => write({ ...base, object: "chat.completion.chunk", choices: [{ index: 0, delta, finish_reason }], mbongo });
    const onStatus = (status) => {
      if (!res.headersSent) res.writeHead(200, { ...SECURITY, "content-type": "text/event-stream; charset=utf-8" });
      chunk({}, null, status);
    };
    const beat = setInterval(() => { if (res.headersSent && !res.destroyed) res.write(": waiting\n\n"); }, 10_000);
    try {
      const r = await enqueue(() => compute.infer(request, onStatus), left.signal, onStatus);
      chunk({ role: "assistant", content: r.content }, null, { status: "verified" });
      chunk({}, r.finishReason, { ...r.mbongo, usage: r.usage });
    } catch (error) {
      if (!res.headersSent) throw error;
      write(describe(error));
    } finally {
      clearInterval(beat);
    }
    if (!res.destroyed) res.end("data: [DONE]\n\n");
  }

  async function handle(req, res) {
    // Against a web page that resolves its own name to this machine, and against any page of another origin.
    if (!hosts.includes(req.headers.host)) throw new ComputeError("forbidden", "Unexpected host.");
    const { origin } = req.headers;
    if (origin !== undefined && !hosts.some((h) => origin === `http://${h}`)) throw new ComputeError("forbidden", "Unexpected origin.");

    const route = req.url;
    const only = (method) => { if (req.method !== method) throw new ComputeError("method_not_allowed", `Use ${method}.`); };
    if (files[route]) {
      only("GET");
      res.writeHead(200, { ...SECURITY, "content-type": files[route].type });
      return res.end(files[route].body);
    }
    const given = /^Bearer (\S+)$/.exec(req.headers.authorization ?? "")?.[1] ?? "";
    if (!timingSafeEqual(digest(given), keyDigest)) throw new ComputeError("unauthorized", "A valid access key is required.");
    switch (route) {
      case "/v1/models":
        only("GET");
        return send(res, 200, { object: "list", data: [{ id: model.id, object: "model", created: 0, owned_by: "provider", mbongo: { name: model.name, file_sha256: model.sha256, identity: "declared by the provider, not verified" } }] });
      case "/v1/chat/completions":
        only("POST");
        return complete(req, res);
      case "/v1/mbongo/status": {
        only("GET");
        const { node, provider, height } = await compute.available();
        return send(res, 200, { node, provider, height, queue: waiting.length + (running ? 1 : 0), queue_limit: QUEUE });
      }
      default:
        throw new ComputeError("not_found", "No such route.");
    }
  }

  const server = http.createServer((req, res) => {
    handle(req, res).catch((error) => {
      if (res.headersSent || res.destroyed) return res.destroy();
      if (error.code === "request_too_large") res.setHeader("connection", "close");
      if (error.code === "busy") res.setHeader("retry-after", "30");
      if (error.code === "unauthorized") res.setHeader("www-authenticate", "Bearer");
      send(res, HTTP_STATUS[error.code] ?? 500, describe(error));
    });
  });
  server.maxConnections = 32;
  server.requestTimeout = 15_000; // to receive a request, not to answer it
  server.headersTimeout = 10_000;
  return server;
}
