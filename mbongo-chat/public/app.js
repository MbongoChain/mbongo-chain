// Mbongo Chat. Everything shown comes from the gateway: no answer, status or receipt is made up here.
const $ = (id) => document.getElementById(id);
const SYSTEM = "You are Mbongo Chat, an assistant that runs on a small open model. Answer in the user's language. Be accurate and concise, and say so when you do not know.";

/** An element from a tag, properties and children. Text is always set as text, never as HTML. */
function el(tag, props = {}, ...children) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children.filter((c) => c !== null && c !== undefined));
  return node;
}

const store = {
  get(name, otherwise) { try { return JSON.parse(sessionStorage.getItem(name)) ?? otherwise; } catch { return otherwise; } },
  set(name, value) { try { sessionStorage.setItem(name, JSON.stringify(value)); } catch { /* the conversation still works */ } },
};
let key = store.get("key", "");
let status = null; // the gateway's last word on this user, the node and the providers
let conversations = store.get("conversations", []);
let current = null; // a conversation
let active = null; // { conversation, entry, controller, started }
for (const c of conversations) for (const m of c.messages) if (m.pending) Object.assign(m, { pending: false, error: "The page was reloaded before the answer came." });

const save = () => store.set("conversations", conversations);
const api = (route, options = {}) => fetch(route, {
  ...options, headers: { authorization: `Bearer ${key}`, ...(options.body && { "content-type": "application/json" }) },
});
const seconds = (ms) => `${(ms / 1000).toFixed(1)} s`;

// ---- a small, safe subset of Markdown: paragraphs, headings, lists, code, bold and emphasis
function inline(text) {
  const out = document.createDocumentFragment();
  const pattern = /`([^`\n]+)`|\*\*([^*\n]+)\*\*|\*([^*\s][^*\n]*)\*/g;
  let last = 0;
  for (const m of text.matchAll(pattern)) {
    out.append(text.slice(last, m.index), m[1] ? el("code", {}, m[1]) : m[2] ? el("strong", {}, m[2]) : el("em", {}, m[3]));
    last = m.index + m[0].length;
  }
  out.append(text.slice(last));
  return out;
}
function markdown(text) {
  const root = el("div", { className: "text" });
  const blocks = text.split(/^```[^\n]*\n([\s\S]*?)(?:^```[ \t]*$|$(?![\s\S]))/m);
  blocks.forEach((block, i) => {
    if (i % 2) return root.append(el("pre", {}, el("code", {}, block.replace(/\n$/, ""))));
    let list = null, paragraph = [];
    const flush = () => { if (paragraph.length) root.append(el("p", {}, inline(paragraph.join("\n")))); paragraph = []; };
    for (const line of block.split("\n")) {
      const item = /^\s*(?:([-*•])|(\d+)[.)])\s+(.*)$/.exec(line);
      const heading = /^#{1,6}\s+(.*)$/.exec(line);
      if (item) {
        flush();
        const tag = item[1] ? "UL" : "OL";
        if (list?.tagName !== tag) { list = el(tag, item[2] ? { start: Number(item[2]) } : {}); root.append(list); }
        list.append(el("li", {}, inline(item[3])));
      } else if (heading) { flush(); list = null; root.append(el("h3", {}, inline(heading[1]))); }
      else if (!line.trim()) flush(); // a list goes on after an empty line
      else { list = null; paragraph.push(line); }
    }
    flush();
  });
  return root;
}

// ---- one answer
const on = (e) => (e.provider ? ` on ${e.provider}` : "");
const PROGRESS = {
  sending: () => "Sending the request",
  queued: (e) => `Waiting for its turn${on(e)}`,
  failed_over: (e) => `${e.provider} did not answer. Trying another provider`,
  submitting: () => "Submitting the task to the chain",
  running: (e) => `Task in block ${e.task.height}. The model is answering${on(e)}`,
  verifying: () => "Checking the receipt",
};
const progress = (entry) => `${(PROGRESS[entry.status] ?? PROGRESS.sending)(entry)}… ${Math.round((Date.now() - entry.started) / 1000)} s`;

const block = (place) => (place ? el("span", {}, `Block ${place.height}`, place.explorer_url ? " — " : null,
  place.explorer_url ? el("a", { href: place.explorer_url, target: "_blank", rel: "noopener noreferrer" }, "open in Mbongo Explorer") : null) : "Not on the chain");

function receipt(m) {
  const verified = m.evidence.status === "verified";
  const row = (name, value, mono) => [el("dt", {}, name), el("dd", { className: mono ? "mono" : "" }, value)];
  const box = el("details", { className: "receipt" },
    el("summary", {}, el("span", { className: verified ? "ok" : "error" }, verified ? "✓ Receipt verified" : "Receipt not verified"),
      verified ? ` · ${seconds(m.evidence.duration_ms)} in total, ${seconds(m.evidence.inference_ms)} for the model` : ""),
    el("dl", {},
      ...row("Task", m.evidence.task_id ?? "None", true),
      ...row("Task recorded", block(m.evidence.task)),
      ...row("Receipt recorded", block(m.evidence.receipt)),
      ...(m.evidence.provider ? row("Provider", m.evidence.provider) : []),
      ...row("Its account", m.evidence.executor, true),
      ...(m.evidence.attempts?.length ? row("Tried before", m.evidence.attempts.map((a) => `${a.provider}: ${a.code.replaceAll("_", " ")}`).join("; ")) : []),
      ...(verified ? [
        ...row("Checked", el("ul", {}, ...m.evidence.checks.map((c) => el("li", {}, c)))),
        ...row("Not proven", "That the answer is right, or which model wrote it: the provider declares its model and its time."),
        ...row("Tokens", `${m.evidence.usage.prompt_tokens} read, ${m.evidence.usage.completion_tokens} written`),
      ] : [])));
  box.open = m.open ?? false;
  box.addEventListener("toggle", () => { m.open = box.open; });
  const href = m.evidence.receipt?.explorer_url;
  return el("div", {}, box, verified && href ? el("p", { className: "receipt" }, el("a", { href, target: "_blank", rel: "noopener noreferrer" }, "View the receipt in Mbongo Explorer")) : null);
}

function render() {
  const list = $("messages");
  const scroll = list.scrollHeight - list.scrollTop - list.clientHeight < 80;
  list.replaceChildren(...(current.messages.length ? current.messages.map((m) => {
    if (m.role === "user") return el("div", { className: "user" }, el("div", {}, m.content));
    if (m.pending) return el("p", { className: "progress", id: "progress" }, progress(m));
    if (m.error) {
      const retry = m === current.messages.at(-1) && !active ? el("button", { type: "button", onclick: () => { current.messages.pop(); ask(); } }, "Try again") : null;
      return el("div", { className: "failure" }, el("p", {}, m.error), m.evidence?.task_id ? receipt(m) : null, retry);
    }
    return el("div", {}, markdown(m.content), m.finish === "length" ? el("p", { className: "progress" }, "The answer reached its length limit.") : null, receipt(m));
  }) : [el("div", { className: "empty" }, el("h2", {}, "Ask something"),
    el("p", {}, "A compute provider runs the model and signs a receipt for its answer. The receipt is recorded on MbongoChain, and checked here before you see the answer."))]));
  if (scroll) list.scrollTop = list.scrollHeight;

  $("conversations").replaceChildren(...conversations.map((c) => {
    const button = el("button", { type: "button", onclick: () => open(c) }, c.title || "New conversation");
    if (c === current) button.setAttribute("aria-current", "true");
    return el("li", {}, button);
  }));
  $("send").hidden = Boolean(active);
  $("cancel").hidden = !active;
}
function menu(show) { $("app").classList.toggle("open", show); $("menu").setAttribute("aria-expanded", String(show)); }
function open(conversation) { current = conversation; menu(false); render(); $("messages").scrollTop = $("messages").scrollHeight; $("prompt").focus(); }
function start() {
  const empty = conversations.find((c) => c.messages.length === 0);
  if (!empty) conversations.unshift({ title: "", messages: [] });
  open(empty ?? conversations[0]);
}

// ---- a request
async function* events(response) {
  const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
  let buffer = "";
  for (;;) {
    const { value, done } = await reader.read();
    if (done) return;
    buffer += value;
    for (let end; (end = buffer.indexOf("\n\n")) >= 0; buffer = buffer.slice(end + 2)) {
      const data = buffer.slice(0, end);
      if (data.startsWith("data: {")) yield JSON.parse(data.slice(6));
    }
  }
}

async function ask() {
  const conversation = current;
  // A failed exchange is not part of what the model is told.
  const history = conversation.messages.filter((m, i, all) => !m.error && !all[i + 1]?.error);
  const entry = { role: "assistant", pending: true, status: "sending", started: Date.now() };
  conversation.messages.push(entry);
  active = { conversation, entry, controller: new AbortController() };
  save();
  render();
  try {
    const response = await api("/v1/chat/completions", {
      method: "POST",
      signal: active.controller.signal,
      body: JSON.stringify({ model: $("model").value, provider: $("provider").value, stream: true, messages: [{ role: "system", content: SYSTEM }, ...history.map(({ role, content }) => ({ role, content }))] }),
    });
    if (!response.ok) {
      const { error } = await response.json();
      throw Object.assign(new Error(error.message), { known: true });
    }
    let content = "";
    for await (const event of events(response)) {
      if (event.error) throw Object.assign(new Error(event.error.message), { known: true, evidence: event.mbongo });
      const { delta, finish_reason: finish } = event.choices[0];
      content += delta.content ?? "";
      if (finish) Object.assign(entry, { pending: false, content, finish, evidence: event.mbongo });
      else if (PROGRESS[event.mbongo?.status]) Object.assign(entry, event.mbongo);
      if (conversation === current) render();
    }
    if (entry.pending) throw new Error();
    $("announce").textContent = "The answer is ready. Its receipt is verified.";
  } catch (error) {
    const stopped = error.name === "AbortError";
    Object.assign(entry, {
      pending: false,
      evidence: error.evidence,
      error: stopped ? "You stopped waiting. A task already recorded on the chain still runs to its end." : error.known ? error.message : "The gateway cannot be reached.",
    });
    $("announce").textContent = entry.error;
  } finally {
    active = null;
    if (key) { // not after signing out
      save();
      render();
      refresh();
    }
  }
}

$("composer").addEventListener("submit", (event) => {
  event.preventDefault();
  const text = $("prompt").value.trim();
  if (!text || active) return;
  if (current.messages.length === 0) current.title = text.slice(0, 60);
  current.messages.push({ role: "user", content: text });
  $("prompt").value = "";
  $("prompt").style.height = "";
  $("messages").scrollTop = $("messages").scrollHeight;
  ask();
});
$("prompt").addEventListener("keydown", (event) => {
  if (event.key === "Enter" && !event.shiftKey && !event.isComposing) { event.preventDefault(); $("composer").requestSubmit(); }
});
$("prompt").addEventListener("input", (event) => { const t = event.target; t.style.height = "auto"; t.style.height = `${t.scrollHeight + 2}px`; });
$("cancel").addEventListener("click", () => active?.controller.abort());
$("new").addEventListener("click", start);
$("menu").addEventListener("click", () => menu(!$("app").classList.contains("open")));
setInterval(() => { const p = $("progress"); if (p && active?.conversation === current) p.textContent = progress(active.entry); }, 1000);

// ---- the state of the network, and the access key
const STATES = {
  READY: "Available", BUSY: "Available, busy now", MODEL_UNAVAILABLE: "Its model is not ready", CHAIN_UNAVAILABLE: "Its node does not answer",
  REFUSED: "Refuses this gateway", NOT_ISOLATED: "Not isolated: for its operator only", UNREACHABLE: "Cannot be reached",
};
const gib = (bytes) => `${(bytes / 1024 ** 3).toFixed(0)} GiB`;
/** What a provider says, and what the gateway saw for itself: never mixed. */
function providerCard(p) {
  const c = p.declared?.claims, m = p.measured;
  const row = (name, value) => [el("dt", {}, name), el("dd", {}, value)];
  return el("article", {},
    el("h3", {}, el("span", { className: p.available ? "ok" : "error" }, p.available ? "● " : "▲ "), p.name),
    el("p", {}, `${STATES[p.state] ?? p.state}${p.queue ? `. ${p.queue} of ${p.queue_limit} places in its queue are taken` : ""}`),
    el("h4", {}, "Measured by this gateway"),
    m ? el("dl", {}, ...row("Answer", `${seconds(m["commercial.latency_ms"])} for a test question, from here`), ...row("Receipts", `${m.receipts_verified} of ${m.jobs.length} verified`),
      ...row("Answers", `${m.expected_answers} of ${m.jobs.length} as expected`), ...row("Measured on", new Date(m.issued_at * 1000).toLocaleString()))
      : el("p", {}, "Not measured yet, or too long ago."),
    el("h4", {}, "Declared by the provider, not verified"),
    c ? el("dl", {}, ...row("Isolation", c["x.mbongo.isolation"] === "ENFORCED" ? "Says jobs are isolated" : "NONE: for tests by its own operator only"),
      ...(c["x.mbongo.cpu"] ? row("Processor", c["x.mbongo.cpu"]) : []), ...(c["hardware.memory_bytes"] ? row("Memory", gib(c["hardware.memory_bytes"])) : []),
      ...(c["x.mbongo.gpu"] ? row("GPU", c["x.mbongo.gpu"] === "none" ? "None" : `${c["x.mbongo.gpu"]}, ${gib(c["x.mbongo.gpu_memory_bytes"])}, not used`) : []),
      ...(c["x.mbongo.writing_millitokens_per_second"] ? row("Speed", `${(c["x.mbongo.writing_millitokens_per_second"] / 1000).toFixed(1)} tokens per second`) : []))
      : el("p", {}, "Nothing: it does not answer."));
}
async function refresh() {
  const label = $("network");
  let text = "The gateway cannot be reached", up = false;
  try {
    const response = await api("/v1/mbongo/status");
    if (response.status === 401) return signOut("This key is no longer valid.");
    status = await response.json();
    const ready = status.providers.filter((p) => p.available).length;
    up = status.node && ready > 0;
    text = !status.node ? "The node is not ready" : `${ready} of ${status.providers.length} ${status.providers.length === 1 ? "provider" : "providers"} available · block ${status.height}`;
    $("user").textContent = status.user;
    $("quota").textContent = `${status.requests_today} of ${status.requests_per_day} requests today`;
    $("providers").replaceChildren(...status.providers.map(providerCard));
    const options = [["auto", "Automatic"], ...status.providers.map((p) => [p.name, p.available ? p.name : `${p.name} (unavailable)`])];
    const select = $("provider"), chosen = select.value || "auto";
    if ([...select.options].map((o) => o.text).join() !== options.map((o) => o[1]).join()) {
      select.replaceChildren(...options.map(([value, name]) => el("option", { value }, name)));
      select.value = options.some((o) => o[0] === chosen) ? chosen : "auto";
    }
  } catch { /* said above */ }
  label.classList.toggle("down", !up);
  if (label.textContent !== text) label.textContent = text;
}
$("network").addEventListener("click", () => {
  const show = $("providers").hidden;
  $("providers").hidden = !show;
  $("network").setAttribute("aria-expanded", String(show));
});
/** The next person at this tab starts with nothing of this one's. */
function signOut(message = "") {
  active?.controller.abort();
  try { sessionStorage.clear(); } catch { /* nothing was kept */ }
  key = "";
  conversations = [];
  current = null;
  $("messages").replaceChildren();
  $("conversations").replaceChildren();
  $("prompt").value = "";
  $("key-error").textContent = message;
  enter();
}
$("sign-out").addEventListener("click", () => signOut());
setInterval(() => { if (!$("app").hidden && !document.hidden) refresh(); }, 15_000);

async function enter() {
  if (!key) { $("app").hidden = true; $("sign-in").hidden = false; return $("key").focus(); }
  let response;
  try { response = await api("/v1/models"); } catch { response = null; }
  if (response?.status === 401) return signOut("This key is not valid.");
  if (!response?.ok) {
    $("app").hidden = true;
    $("sign-in").hidden = false;
    $("key-error").textContent = "The gateway cannot be reached.";
    $("key").focus();
    return;
  }
  store.set("key", key);
  $("model").replaceChildren(...(await response.json()).data.map((m) => el("option", { value: m.id }, m.mbongo?.name ?? m.id)));
  $("sign-in").hidden = true;
  $("app").hidden = false;
  if (conversations.length) open(conversations[0]); else start();
  refresh();
}
$("key-form").addEventListener("submit", (event) => {
  event.preventDefault();
  key = $("key").value.trim();
  $("key").value = "";
  if (!/^[\x21-\x7e]+$/.test(key)) { $("key-error").textContent = "This key is not valid."; return; }
  enter();
});
enter();
