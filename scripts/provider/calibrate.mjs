// Measures the local model server: how fast it reads, and how fast it writes. Run by mbongo-provider.sh calibrate.
// usage: node calibrate.mjs <socket, or URL on this machine> <model id> <SHA-256 of its file> [file holding the server's key]
// Prints a claims file for the provider's declaration.
// The provider measures ITSELF here: for anyone else, the result is a claim (CLAIM in provider-policy-v1).
import fs from "node:fs";
import http from "node:http";

const [server, model, sha256, keyFile] = process.argv.slice(2);
const where = server.startsWith("http://") ? { host: new URL(server).hostname, port: new URL(server).port } : { socketPath: server };
const headers = { "content-type": "application/json", ...(keyFile && { authorization: `Bearer ${fs.readFileSync(keyFile, "utf8").trim()}` }) };
function ask(content, maxTokens) {
  const body = JSON.stringify({ model, messages: [{ role: "user", content }], max_tokens: maxTokens, temperature: 0, seed: 1 });
  const started = performance.now();
  return new Promise((resolve, reject) => {
    const request = http.request({ ...where, path: "/v1/chat/completions", method: "POST", headers }, (res) => {
      let text = "";
      res.on("data", (d) => (text += d));
      res.on("end", () => {
        if (res.statusCode !== 200) return reject(new Error(`the model server answered ${res.statusCode}`));
        const { usage } = JSON.parse(text);
        resolve({ seconds: (performance.now() - started) / 1000, read: usage.prompt_tokens, written: usage.completion_tokens });
      });
    });
    request.on("error", reject);
    request.end(body);
  });
}
const long = Array.from({ length: 120 }, (_, i) => `Item ${i + 1} is in box ${(i * 7) % 50}.`).join(" ");
await ask("Say hello.", 1); // the first request after loading is slower
const read = await ask(`${long} Which box holds item 3?`, 1);
const write = await ask("Count from one to two hundred, in words.", 128);
const milli = (tokens, seconds) => Math.round((tokens / seconds) * 1000);
console.log(JSON.stringify({
  evidence: "CLAIM",
  claims: {
    "x.mbongo.calibrated_model": `${model}@${sha256}`,
    "x.mbongo.calibrated_at": Math.floor(Date.now() / 1000),
    "x.mbongo.reading_millitokens_per_second": milli(read.read, read.seconds),
    "x.mbongo.writing_millitokens_per_second": milli(write.written - 1, write.seconds),
  },
}, null, 2));
