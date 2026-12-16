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
const PROGRESS = {
  sending: () => "Sending the request",
  queued: () => "Waiting for its turn",
  submitting: () => "Submitting the task to the chain",
  running: (e) => `Task in block ${e.task.height}. The model is answering`,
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
      ...row("Provider", m.evidence.executor, true),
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
      body: JSON.stringify({ model: $("model").value, stream: true, messages: [{ role: "system", content: SYSTEM }, ...history.map(({ role, content }) => ({ role, content }))] }),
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
    save();
    render();
    refresh();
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
async function refresh() {
  const label = $("network");
  let text = "The gateway cannot be reached", up = false;
  try {
    const status = await (await api("/v1/mbongo/status")).json();
    up = status.node && status.provider;
    text = !status.node ? "The node is not ready" : !status.provider ? "The provider is unavailable" : `Ready · block ${status.height}`;
  } catch { /* said above */ }
  label.classList.toggle("down", !up);
  if (label.textContent !== text) label.textContent = text;
}
setInterval(() => { if (!$("app").hidden && !document.hidden) refresh(); }, 15_000);

async function enter() {
  if (!key) { $("sign-in").hidden = false; return $("key").focus(); }
  let response;
  try { response = await api("/v1/models"); } catch { response = null; }
  if (!response?.ok) {
    $("app").hidden = true;
    $("sign-in").hidden = false;
    if (key) $("key-error").textContent = response ? "This key is not valid." : "The gateway cannot be reached.";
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
