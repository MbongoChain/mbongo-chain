// Everything shown was measured or recorded by this provider. What is not known is said to be unknown.
const $ = (id) => document.getElementById(id);
const SVG = "http://www.w3.org/2000/svg";
let key = sessionStorage.getItem("console-key") ?? "";

/** An element. Text is always set as text, never as HTML. */
function el(tag, props = {}, ...children) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children.filter((c) => c !== null && c !== undefined));
  return node;
}
function svg(tag, attributes, ...children) {
  const node = document.createElementNS(SVG, tag);
  for (const [name, value] of Object.entries(attributes)) node.setAttribute(name, value);
  node.append(...children);
  return node;
}
const gib = (bytes) => (bytes === null || bytes === undefined ? "unknown" : bytes < 1024 ** 3 ? `${Math.round(bytes / 1024 ** 2)} MiB` : `${(bytes / 1024 ** 3).toFixed(1)} GiB`);
const time = (seconds) => (seconds ? new Date(seconds * 1000).toLocaleString() : "–");
const took = (ms) => (ms === null || ms === undefined ? "–" : `${(ms / 1000).toFixed(1)} s`);
const short = (id) => el("code", { title: id }, `${id.slice(0, 10)}…${id.slice(-6)}`);
const rows = (list) => list.flatMap(([name, value]) => [el("dt", {}, name), el("dd", {}, value ?? "unknown")]);
function table(target, heads, body, empty) {
  $(target).replaceChildren(
    el("thead", {}, el("tr", {}, ...heads.map((h) => el("th", { scope: "col" }, h)))),
    el("tbody", {}, ...(body.length ? body.map((cells) => el("tr", {}, ...cells.map((c) => el("td", {}, c)))) : [el("tr", {}, el("td", { colSpan: heads.length }, empty))])));
}

/** One measure over the last minutes. The value under the pointer is written in full. */
function chart(target, samples, value, most, write) {
  const box = $(target), W = box.clientWidth || 480, H = 110;
  const points = samples.filter((s) => value(s) !== null);
  if (points.length < 2) { box.replaceChildren(el("p", {}, "Measuring…")); return; }
  const from = points[0].at, to = points.at(-1).at;
  const x = (s) => ((s.at - from) / (to - from)) * W, y = (s) => H - (Math.min(value(s), most) / most) * H;
  const path = points.map((s, i) => `${i ? "L" : "M"}${x(s).toFixed(1)} ${y(s).toFixed(1)}`).join("");
  const guide = svg("line", { class: "guide", y1: 0, y2: H }), dot = svg("circle", { class: "dot", r: 4 }), pointer = svg("g", { visibility: "hidden" }, guide, dot);
  const minutes = Math.max(1, Math.round((to - from) / 60_000));
  const drawing = svg("svg", { viewBox: `0 0 ${W} ${H}`, role: "img", "aria-label": `From ${write(value(points[0]))} to ${write(value(points.at(-1)))} in ${minutes} min` },
    svg("line", { class: "axis", x1: 0, x2: W, y1: H, y2: H }), svg("line", { class: "axis", x1: 0, x2: W, y1: 0, y2: 0 }),
    svg("path", { class: "area", d: `${path}L${W} ${H}L0 ${H}Z` }), svg("path", { class: "line", d: path }), pointer);
  const tip = el("p", { className: "tip" }, `Last ${minutes} min, of ${write(most)}`), said = tip.textContent;
  drawing.addEventListener("pointermove", (event) => {
    const at = ((event.clientX - drawing.getBoundingClientRect().left) / drawing.clientWidth) * W;
    const near = points.reduce((a, b) => (Math.abs(x(b) - at) < Math.abs(x(a) - at) ? b : a));
    for (const end of ["x1", "x2"]) guide.setAttribute(end, x(near));
    dot.setAttribute("cx", x(near)); dot.setAttribute("cy", y(near));
    pointer.setAttribute("visibility", "visible");
    tip.textContent = `${new Date(near.at).toLocaleTimeString()}: ${write(value(near))}`;
  });
  drawing.addEventListener("pointerleave", () => { tip.textContent = said; pointer.setAttribute("visibility", "hidden"); });
  box.replaceChildren(drawing, tip);
}

const STATES = {
  READY: ["ok", "Ready"], BUSY: ["ok", "Running a task"],
  MODEL_UNAVAILABLE: ["bad", "The model server is not ready"], CHAIN_UNAVAILABLE: ["bad", "The node does not answer"],
};
function show(s) {
  const p = s.provider;
  const [tone, words] = !s.running ? ["bad", "The provider is not running"] : STATES[p.state] ?? ["bad", p.state];
  $("state").className = tone;
  $("state").textContent = `${tone === "ok" ? "●" : "▲"} ${words}`;
  $("updated").textContent = p ? `Provider’s last word: ${time(p.written_at)}` : "The provider has written nothing yet";
  document.title = `${words} · Mbongo provider`;

  const c = s.computer;
  if (c) {
    const last = s.samples.at(-1);
    $("cpu-now").textContent = last?.cpu_percent === null || !last ? "" : `${last.cpu_percent} %`;
    $("memory-now").textContent = last ? gib(last.memory_used_bytes) : "";
    // Not redrawn under the pointer.
    if (!$("cpu").matches(":hover")) chart("cpu", s.samples, (v) => v.cpu_percent, 100, (v) => `${v} %`);
    if (!$("memory").matches(":hover")) chart("memory", s.samples, (v) => v.memory_used_bytes, c.memory_bytes, gib);
    $("computer").replaceChildren(...rows([
      ["Processor", `${c.cpu}, ${c.physical_cores ? `${c.physical_cores} cores, ` : ""}${c.logical_cores} threads`],
      ["Memory", `${gib(c.available_memory_bytes)} free of ${gib(c.memory_bytes)}`],
      ["Storage", `${gib(c.storage_available_bytes)} free of ${gib(c.storage_bytes)}`],
      ["GPU", c.gpus.length ? c.gpus.map((g) => `${g.name}, ${gib(g.available_memory_bytes)} free of ${gib(g.memory_bytes)}`).join("; ") + ". Not used by this version" : "None found"],
      ["System", c.system],
    ]));
    const names = { model: "Model server", provider: "Provider and its jobs" };
    const parts = Object.entries(s.parts);
    $("parts").hidden = parts.length === 0;
    table("parts", ["Service", "Processor", "Memory", "Memory limit"], parts.map(([name, m]) => [names[name] ?? name,
      m ? (m.cores === null ? "–" : `${m.cores} cores`) : "stopped", m ? gib(m.memory_bytes) : "–", m ? (m.memory_limit_bytes ? gib(m.memory_limit_bytes) : "none") : "–"]), "");
  }
  if (!p) return;

  const claims = p.claims, isolated = p.capabilities.key_isolation_enforced;
  $("identity").replaceChildren(...rows([
    ["Executor", el("code", {}, `0x${p.capabilities.executor}`)],
    ["Network", el("code", {}, `0x${p.chain_id}`)],
    ["Node", p.node_answers ? `Answers, at block ${p.height}` : "Does not answer"],
    ["Isolation", isolated ? `Proven at start: no key${p.capabilities.runner_network_denied ? ", no network" : ""}, and a memory limit for jobs` : "NONE: a job can read this provider’s keys. For a test on your own computer only"],
  ]));
  const loaded = new Set(claims["x.mbongo.models"] ?? []);
  table("models", ["Model", "SHA-256 of its file", "State"], [...loaded].map((m) => { const at = m.lastIndexOf("@"); return [m.slice(0, at), short(m.slice(at + 1)), "Serving"]; }), "No model is being served now");
  const k = s.calibration;
  $("calibration").textContent = k ? `Calibrated ${time(k["x.mbongo.calibrated_at"])}: ${(k["x.mbongo.reading_millitokens_per_second"] / 1000).toFixed(1)} tokens per second read, ${(k["x.mbongo.writing_millitokens_per_second"] / 1000).toFixed(1)} written. Measured by this computer itself.` : "Not calibrated yet.";

  const accounts = new Map((p.consumers ?? []).map((a) => [a.account.replace(/^0x/, ""), a.name]));
  const of = (state) => p.tasks.filter((t) => t.state === state).length;
  $("counts").textContent = `${of("running")} running, ${of("waiting") + of("anchoring")} waiting, ${of("completed")} completed, ${of("failed")} failed. Outcomes are kept for a day, and at most 100 are listed.`;
  const block = (height) => (height === null ? "–" : s.explorer_url ? el("a", { href: `${s.explorer_url}/block/${height}`, target: "_blank", rel: "noopener noreferrer" }, `Block ${height}`) : `Block ${height}`);
  table("tasks", ["Task", "From", "State", "Registered", "Run", "Receipt"], p.tasks.map((t) => [short(t.task_id),
    accounts.get(t.submitter) ?? (t.submitter ? short(t.submitter) : "unknown"),
    t.failure_code ? `${t.state}: ${t.failure_code}` : t.state, time(t.registered_at), took(t.run_ms), block(t.receipt_height)]), "No task yet");
  table("consumers", ["Name", "Account", "Open tasks", "Longest job", "Memory per job"], (p.consumers ?? []).map((a) => [a.name, short(a.account.replace(/^0x/, "")), `${a.open_tasks} of ${a.max_open_tasks}`,
    a.max_wall_ms ? took(a.max_wall_ms) : "provider’s limit", a.max_memory_mib ? `${a.max_memory_mib} MiB` : "provider’s limit"]), p.consumers ? "Nobody: every request is refused" : "The list cannot be read: every request is refused");
  $("claims").replaceChildren(...rows(Object.entries(claims).map(([name, value]) => [el("code", {}, name), Array.isArray(value) ? value.join(", ") || "none" : String(value)])));
}

async function refresh() {
  if (!key) { $("app").hidden = true; $("sign-in").hidden = false; return false; }
  try {
    const response = await fetch("/state", { headers: { authorization: `Bearer ${key}` } });
    if (response.status === 401) {
      key = "";
      sessionStorage.removeItem("console-key");
      $("key-error").textContent = "This key is not valid.";
      return refresh();
    }
    show(await response.json());
    $("sign-in").hidden = true;
    $("app").hidden = false;
    return true;
  } catch {
    $("state").className = "bad";
    $("state").textContent = "▲ The console does not answer";
    return false;
  }
}
$("key-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  key = $("key").value.trim();
  $("key").value = "";
  $("key-error").textContent = "";
  if (!/^[\x21-\x7e]+$/.test(key)) key = "";
  if (await refresh()) sessionStorage.setItem("console-key", key);
});
setInterval(() => { if (key && !document.hidden) refresh(); }, 3000);
refresh();
