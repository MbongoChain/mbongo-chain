// Whether a text is JSON that conforms to a schema, for the tests here and for scripts/provider/acceptance.mjs. It knows the few
// keywords that those schemas use. Any other is an error, so that a schema is never half checked.
const KNOWN = ["type", "properties", "required", "additionalProperties", "items", "minItems", "maxItems", "enum"];
const TYPES = {
  object: (v) => v !== null && typeof v === "object" && !Array.isArray(v),
  array: Array.isArray,
  string: (v) => typeof v === "string",
  integer: Number.isInteger,
  boolean: (v) => typeof v === "boolean",
};

function differences(schema, value, at) {
  const unknown = Object.keys(schema).filter((k) => !KNOWN.includes(k));
  if (unknown.length > 0 || !Object.hasOwn(TYPES, schema.type)) throw new Error(`not checked here: ${unknown.join() || `type ${schema.type}`}`);
  if (!TYPES[schema.type](value)) return [`${at} is not of type ${schema.type}`];
  const found = schema.enum && !schema.enum.includes(value) ? [`${at} is not one of the values`] : [];
  if (schema.type === "object") {
    const { properties = {}, required = [], additionalProperties } = schema;
    for (const name of required) if (!Object.hasOwn(value, name)) found.push(`${at}.${name} is missing`);
    for (const [name, v] of Object.entries(value)) {
      if (Object.hasOwn(properties, name)) found.push(...differences(properties[name], v, `${at}.${name}`));
      else if (additionalProperties === false) found.push(`${at}.${name} is not in the schema`);
    }
  }
  if (schema.type === "array") {
    if (value.length < (schema.minItems ?? 0) || value.length > (schema.maxItems ?? Infinity)) found.push(`${at} has ${value.length} items`);
    if (schema.items) value.forEach((v, i) => found.push(...differences(schema.items, v, `${at}[${i}]`)));
  }
  return found;
}

/** The value, or an error that says whether the text is not JSON, or where it leaves the schema. */
export function conforming(schema, text) {
  let value;
  try { value = JSON.parse(text); } catch { throw new Error(`not JSON: ${JSON.stringify(text.slice(0, 80))}`); }
  const found = differences(schema, value, "answer");
  if (found.length > 0) throw new Error(`not this schema: ${found.join("; ")}`);
  return value;
}
