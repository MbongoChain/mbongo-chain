/**
 * JSON with exact integers.
 *
 * `JSON.parse` turns every number into a JavaScript `number`, which loses
 * digits past 2^53 - 1. Block heights and timestamps are `u64` on the wire, so
 * this parser returns every integer token as a `bigint` and only a number with
 * a fraction or an exponent as a `number`. `stringifyExact` writes them back
 * as the same digits.
 */

export type ExactJson =
  | null
  | boolean
  | string
  | number
  | bigint
  | ExactJson[]
  | { [key: string]: ExactJson };

export class ExactJsonError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "ExactJsonError";
  }
}

const MAX_DEPTH = 64;
const NUMBER = /-?(?:0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?/y;

/** Parses `text` as one JSON value, with integers as `bigint`. */
export function parseExact(text: string): ExactJson {
  let i = 0;

  const fail = (what: string): never => {
    throw new ExactJsonError(`invalid JSON: ${what} at offset ${i}`);
  };
  const skipSpace = () => {
    while (i < text.length && (text[i] === " " || text[i] === "\t" || text[i] === "\n" || text[i] === "\r")) i++;
  };
  const literal = (word: string, value: ExactJson): ExactJson => {
    if (text.startsWith(word, i)) {
      i += word.length;
      return value;
    }
    return fail("unexpected token");
  };

  const string = (): string => {
    const start = i;
    i++; // opening quote
    while (i < text.length) {
      const c = text[i];
      if (c === "\\") i += 2;
      else if (c === '"') {
        i++;
        // The escapes are JSON's own, so JSON.parse decodes them exactly.
        return JSON.parse(text.slice(start, i)) as string;
      } else i++;
    }
    return fail("unterminated string");
  };

  const value = (depth: number): ExactJson => {
    if (depth > MAX_DEPTH) fail("nesting too deep");
    skipSpace();
    const c = text[i];
    if (c === "{") {
      i++;
      const object: { [key: string]: ExactJson } = {};
      skipSpace();
      if (text[i] === "}") {
        i++;
        return object;
      }
      for (;;) {
        skipSpace();
        if (text[i] !== '"') fail("expected a key");
        const key = string();
        skipSpace();
        if (text[i] !== ":") fail("expected ':'");
        i++;
        // defineProperty, so a "__proto__" key stays an ordinary property.
        Object.defineProperty(object, key, {
          value: value(depth + 1),
          enumerable: true,
          writable: true,
          configurable: true,
        });
        skipSpace();
        if (text[i] === ",") {
          i++;
          continue;
        }
        if (text[i] === "}") {
          i++;
          return object;
        }
        fail("expected ',' or '}'");
      }
    }
    if (c === "[") {
      i++;
      const array: ExactJson[] = [];
      skipSpace();
      if (text[i] === "]") {
        i++;
        return array;
      }
      for (;;) {
        array.push(value(depth + 1));
        skipSpace();
        if (text[i] === ",") {
          i++;
          continue;
        }
        if (text[i] === "]") {
          i++;
          return array;
        }
        fail("expected ',' or ']'");
      }
    }
    if (c === '"') return string();
    if (c === "t") return literal("true", true);
    if (c === "f") return literal("false", false);
    if (c === "n") return literal("null", null);
    NUMBER.lastIndex = i;
    const m = NUMBER.exec(text);
    if (!m) return fail("unexpected token");
    i = NUMBER.lastIndex;
    return m[1] === undefined && m[2] === undefined ? BigInt(m[0]) : Number(m[0]);
  };

  const result = value(0);
  skipSpace();
  if (i !== text.length) fail("trailing characters");
  return result;
}

/**
 * Writes `value` as JSON, a `bigint` as its exact digits. With `indent` 0 the
 * output is compact; otherwise it is laid out as `JSON.stringify(v, null, n)`.
 */
export function stringifyExact(value: unknown, indent = 0): string {
  const pad = " ".repeat(indent);
  const write = (v: unknown, level: number): string => {
    if (typeof v === "bigint") return v.toString();
    if (v === null || typeof v !== "object") return JSON.stringify(v) ?? "null";
    const inner = indent ? "\n" + pad.repeat(level + 1) : "";
    const close = indent ? "\n" + pad.repeat(level) : "";
    const colon = indent ? ": " : ":";
    if (Array.isArray(v)) {
      if (v.length === 0) return "[]";
      return "[" + v.map((e) => inner + write(e, level + 1)).join(",") + close + "]";
    }
    const keys = Object.keys(v);
    if (keys.length === 0) return "{}";
    return (
      "{" +
      keys
        .map((k) => inner + JSON.stringify(k) + colon + write((v as Record<string, unknown>)[k], level + 1))
        .join(",") +
      close +
      "}"
    );
  };
  return write(value, 0);
}
