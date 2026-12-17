// The canonical JSON of `mbongo-job:v1`: sorted keys, no whitespace, strings, non-negative integers, lists and objects.
// It has no true, false, null, negative number or fraction. Rules: crates/mbongo-compute/src/inference/canonical.rs
export function canonical(value) {
  if (typeof value === "string") {
    const escaped = value.toWellFormed().replace(/["\\\u0000-\u001f]/g, (c) =>
      c === '"' || c === "\\" ? `\\${c}` : `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`);
    return `"${escaped}"`;
  }
  if (Number.isSafeInteger(value) && value >= 0) return String(value);
  if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`;
  if (value !== null && typeof value === "object") {
    const keys = Object.keys(value).sort((a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b)));
    return `{${keys.map((k) => `${canonical(k)}:${canonical(value[k])}`).join(",")}}`;
  }
  throw new Error(`canonical JSON cannot hold ${value === null ? "null" : `this ${typeof value}`}`);
}
