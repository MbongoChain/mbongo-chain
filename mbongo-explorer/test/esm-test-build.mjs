// Loaded with `node --import` in every test process: registers the resolve
// hook in esm-resolve-hooks.mjs. Test-only.
//
// It writes nothing. `node --test` runs each test file in its own process, and
// when this preload wrote .test-build/package.json, those concurrent writes
// raced with module loading (ERR_INVALID_PACKAGE_CONFIG). The file is written
// once, before the tests, by mark-test-build.mjs; here it is only checked.
import { readFileSync } from "node:fs";
import { register } from "node:module";

let marked = false;
try {
  marked = JSON.parse(readFileSync(new URL("../.test-build/package.json", import.meta.url), "utf8")).type === "module";
} catch {}
if (!marked) {
  throw new Error(".test-build/package.json is missing or not ESM: run the tests with `npm test`, which writes it once first");
}
register("./esm-resolve-hooks.mjs", import.meta.url);
