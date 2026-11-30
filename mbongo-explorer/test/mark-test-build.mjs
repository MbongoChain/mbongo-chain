// Run once by `npm test`, after tsc and before any test process starts: marks
// .test-build/ as ESM (the compiled lib/ imports the ESM-only @mbongo/sdk).
// Test-only.
//
// This is the only writer of .test-build/package.json. `node --test` runs each
// test file in its own process with the --import preload, so a write in the
// preload raced: writeFileSync truncates before it writes, and a process that
// read the file in that instant got an empty package.json and failed with
// ERR_INVALID_PACKAGE_CONFIG. The file is left read-only, so a write
// reintroduced in a test process fails at once rather than now and then.
import { chmodSync, existsSync, writeFileSync } from "node:fs";

const marker = new URL("../.test-build/package.json", import.meta.url);
if (existsSync(marker)) chmodSync(marker, 0o644);
writeFileSync(marker, '{"type":"module"}\n');
chmodSync(marker, 0o444);
