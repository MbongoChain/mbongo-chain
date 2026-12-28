#!/usr/bin/env node
// A stand-in for a model server, for tests: HTTP on a Unix socket. No model.
// usage: node mbongo-model-server-fixture.mjs <socket path, or @name for an abstract one> <log file>
// Appends one line to the log for each connection, so that a refusal is judged at the receiving end.
import fs from "node:fs";
import http from "node:http";

const [address, log] = process.argv.slice(2);
const abstract = address.startsWith("@");
process.umask(0o117);
if (!abstract) fs.rmSync(address, { force: true });
const server = http.createServer((_, res) => res.end("model fixture"));
server.on("connection", () => fs.appendFileSync(log, "connection\n"));
server.listen(abstract ? `\0${address.slice(1)}` : address);
