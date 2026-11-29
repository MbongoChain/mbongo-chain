// Loaded with `node --import` before the tests: marks .test-build/ as ESM (the
// compiled lib/ imports the ESM-only @mbongo/sdk) and registers the resolve
// hook in esm-resolve-hooks.mjs. Test-only.
import { writeFileSync } from "node:fs";
import { register } from "node:module";

writeFileSync(new URL("../.test-build/package.json", import.meta.url), '{"type":"module"}\n');
register("./esm-resolve-hooks.mjs", import.meta.url);
