# Ask a question that the gateway cannot read

Your own program encrypts the question for the provider, through the gateway. [What this protects, and what it does not](../architecture/GATEWAY_CONFIDENTIAL_COMPUTE.md).

> **Synthetic, non-sensitive text only. The provider and the verifier read your question,** and so does who controls their computers.

## What you need

| | |
|---|---|
| Programs | This repository, **from its own address and never from the gateway,** with Node.js 20.19 or later and Rust |
| Node | Yours, synchronized |
| From the gateway's operator | Its address on your computer (over an SSH tunnel if it is elsewhere), and an access key |
| **From the provider's operator and the verifier's** | **Their two addresses.** Do not take them from the gateway. Compare them over another channel: they are all that your privacy rests on |

```bash
cargo build --release --locked -p mbongo-compute --bin job_client --bin mbongo_verifier
(cd sdk/typescript && npm ci && npm run build)
```

## Set it up, once

Make a directory, with the access key in `gateway.key`, and `private.json`:

```json
{
  "gateway_url": "http://127.0.0.1:8750",
  "gateway_key_file": "gateway.key",
  "executor": "0x…  the provider's address",
  "verifier": "0x…  the verifier's address",
  "chain_id": "0x…",
  "genesis": "genesis.json",
  "rpc_url": "http://127.0.0.1:9944/rpc",
  "rest_url": "http://127.0.0.1:8080",
  "programs": "/path/to/mbongo-chain/target/release"
}
```

`genesis` is `null` for the built-in dev network. Paths are relative to the directory. A missing or unknown line stops the program.

```bash
node mbongo-chat/private.mjs <directory> account      # makes your key, once, and prints your account
```

Give that account to both operators. It must exist on the chain, and they must accept it:

```bash
sudo bash scripts/provider/mbongo-provider.sh allow 0x… "Ada"
sudo bash scripts/verification/mbongo-verifier.sh allow 0x… "Ada"
```

## Ask

```bash
echo "Explain what a receipt is." | node mbongo-chat/private.mjs <directory> ask
```

The answer goes to standard output, and the checks to standard error. `--schema <file>` asks for JSON, and `--json` gives the evidence of the checks too. `--max-tokens`, `--temperature` and `--seed` are as in the API.

| Exit | Meaning |
|---|---|
| 0 | The receipt verifies, and the verifier computed the same answer |
| 4 | **The verifier computed another answer.** The gateway does not know: tell its operator |
| 5 | The receipt verifies, and there is no verdict. The reason is printed |
| 1 | No verified answer |

Each connection to a provider counts as one of your day's requests at the gateway: about two for a question.

## Serve private requests

**A provider or a verifier** installed with the scripts of this version does it already: `private_bind` in its configuration, on loopback (`8762` and `8782`). Run `configure` again after an update. **A gateway** started with `start.mjs` relays to the providers and the verifier that
`admin.mjs` registered, with the same rules as for its page: a user's list of providers, no suspended provider, and one without isolation for its operator only. **Its operator says where each one takes private requests,** and nothing else decides it:

```bash
node mbongo-chat/admin.mjs <directory> provider private <name> http://127.0.0.1:8762
node mbongo-chat/admin.mjs <directory> verifier private http://127.0.0.1:8782
```

## Upgrading

**Both ends must have the same version of the channel.** A consumer of the first version and a service of this one, or the reverse, refuse each other before connecting, with `PRIVATE_IDENTITY_WRONG_PURPOSE`: nothing is sent, and nothing falls back to a weaker key exchange. Upgrade the provider, the verifier and the consumers' programs together. To go back, put the previous `provider_service` and `mbongo_verifier` in place, and restart them: their keys, state and configuration do not change.

## If it does not work

| You see | Do |
|---|---|
| `PRIVATE_GATEWAY_REFUSED` | The access key is wrong, the gateway does not know this address, its operator registered no private address for it, or the service has no `private_bind` |
| `PRIVATE_GATEWAY_UNREACHABLE` | The gateway or your tunnel is down |
| `PRIVATE_IDENTITY_BAD_SIGNATURE`, `PRIVATE_IDENTITY_WRONG_PURPOSE` | **Stop.** Either your `private.json` has a wrong address, or something in between answered in place of the service |
| `PRIVATE_IDENTITY_EXPIRED` | Compare the clocks of the two computers |
| `PRIVATE_IDENTITY_WRONG_PURPOSE`, after an upgrade | The service and your program are not the same version of the channel. Update the one that is behind |
| `The provider cannot be reached`, after that | The channel did not end at the certificate that the provider signed, or the provider is down |
| `does not accept this account` | The provider's operator has not run `allow` for your account |
| `UNAVAILABLE (CALLER_NOT_AUTHORIZED)` | The same, for the verifier |
