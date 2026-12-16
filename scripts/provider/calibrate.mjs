// Measures the local model server: how fast it reads, and how fast it writes. Run by mbongo-provider.sh calibrate.
// usage: node calibrate.mjs <socket> <model id>
// The provider measures ITSELF here: for anyone else, the result is a claim (CLAIM in provider-policy-v1).
import http from "node:http";

const [socketPath, model] = process.argv.slice(2);
function ask(content, maxTokens) {
  const body = JSON.stringify({ model, messages: [{ role: "user", content }], max_tokens: maxTokens, temperature: 0, seed: 1 });
  const started = performance.now();
  return new Promise((resolve, reject) => {
    const request = http.request({ socketPath, path: "/v1/chat/completions", method: "POST", headers: { "content-type": "application/json" } }, (res) => {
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
const round = (n) => Math.round(n * 10) / 10;
console.log(JSON.stringify({
  evidence: "CLAIM",
  measured_by: "the provider itself",
  measured_at: new Date().toISOString(),
  model,
  reading_tokens_per_second: round(read.read / read.seconds),
  writing_tokens_per_second: round((write.written - 1) / write.seconds),
}, null, 2));
