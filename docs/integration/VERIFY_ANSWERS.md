# Verify answers by computing them again

A receipt says who signed an answer. This says whether the answer is what the order really gives: you compute it again. What that proves, and what it does not, is in
[Independent verification](../architecture/INDEPENDENT_VERIFICATION.md).

> **Synthetic, non-sensitive text only. A verifier reads the questions it computes again.**

## What you need

| | |
|---|---|
| Computer | Linux with systemd, a processor with AVX2 (since about 2013), 8 GB of free memory, 3 GB of disk. WSL2 works. Not the block producer |
| Node | Yours, synchronized, on the same computer |
| Programs | Node.js 20.19 or later, `curl`, `libgomp1`, and Rust to build |

**For the verification to mean something to others, you must not be the provider.** On one computer, you only test the mechanism.

## Run a verifier

```bash
cargo build --release -p mbongo-compute --bin mbongo_verifier
scripts/setup-mvp-inference-runtime.sh                       # the pinned engine and model, checked
V=scripts/verification/mbongo-verifier.sh
CACHE=~/.cache/mbongo/inference

sudo env "PATH=$PATH" bash $V install target/release $CACHE/runtime/b11669-ubuntu-x64/llama-b11669 $CACHE/models/Qwen3-4B-Instruct-2507-Q4_K_M.gguf
sudo bash $V configure http://127.0.0.1:9944/rpc http://127.0.0.1:8080 --dev      # or --genesis <file>
sudo bash $V allow 0x… "Mbongo Chat"                         # an account that may ask
sudo bash $V start
```

`configure` prints `VERIFIER=0x…`: give it to those who will rely on your reports. **Back up `/srv/mbongo-verifier/keys/verifier.key`.** The service measures its engine, its model and its runner each time it starts, and does not start if one byte differs.

It listens on `127.0.0.1:8780` only. From another computer, use an SSH tunnel.

## Use it from Mbongo Chat

```bash
node mbongo-chat/admin.mjs <directory> verifier set "My verifier" 0x… http://127.0.0.1:8780 <key file> --automatic
node mbongo-chat/admin.mjs <directory> verifier set "Theirs" 0x… http://127.0.0.1:8780 <key file> --operator "Their name"
```

`<key file>` holds 64 hex characters: the key the gateway signs its requests with, whose account the verifier allowed. `mbongo_verifier identity --key-file <key file>` prints that account.

| | |
|---|---|
| `--automatic` | Every answer is computed again, after it is shown |
| Without it | A person asks, answer by answer |
| `--operator` | Someone else runs the verifier. The page says that they read the conversation, and it is never automatic |

| The page says | Meaning |
|---|---|
| ✓ Receipt verified | The provider signed these bytes for this request. Nothing more |
| Independent verification pending | The verifier is computing |
| ✓ Independently reproduced | Same bytes |
| ▲ Verification mismatch | Other bytes, twice. The provider is suspended: `admin.mjs <directory> provider resume <name>` ends that |
| Verification unavailable | Nothing was shown, for or against, with the reason |

**The provider must give answers that can be computed again.** One installed with `mbongo-provider.sh` on an AVX2 processor does. An older one needs its `install`, `model` and `configure` steps again.

## Check someone's evidence

Under `Signed report`, the page gives a file. It holds **the question and the answer**, with the report. Anyone with a node of the same network and a verifier can check it again:

```bash
jq .evidence mbongo-evidence-….json | mbongo_verifier request --verifier-url http://127.0.0.1:8780 --verifier 0x… --key-file my.key --dev
```

It prints the report and exits 0, **whatever the outcome**: read `outcome`. It exits 3 when there is no report, with the reason. That is never a verification.

## If it does not work

| You see | Do |
|---|---|
| `ENVIRONMENT_DIFFERS` at start | The engine, the model or the runner changed. Run `install` again from the official files. On a provider: `install`, `model` and `configure` |
| `CALLER_NOT_AUTHORIZED` | The verifier's operator must `allow` the account |
| `EVIDENCE_REFUSED: TASK_NOT_ON_CHAIN` | Your node is on another network, or behind |
| `DIFFERENT:engine.files_sha256` | The provider used another engine. Nothing is wrong with the answer, and you cannot check it |
| `PROBABILITIES_DIFFER` | The text is the same, and not the numbers behind it: the answer was not made as the order says, or its probabilities were made up |
| `PROBABILITIES_MISSING`, `PROBABILITIES_MALFORMED` | The order asks for them, and the signed answer has none that can be read |
| `DIFFERENT:probabilities` | One side declares token probabilities and the other does not. Nothing is wrong with the answer. Bring both to the same version |
| `DIFFERENT:runner.files_sha256`, `DIFFERENT:request` | The provider and the verifier have different versions of Mbongo Chat's runner. Nothing is wrong with the answer. Bring both to the same version |
| `VERIFIER_NOT_REPRODUCIBLE` | The verifier's two answers differ. Look at its computer, not at the provider |
