# S4, AC4: "producer stopped", between two machines

**Status: run once between two real machines,** on 2027-01-02, with these files: verdict `PASS`
([account](../../docs/product/S4_AC4_PRODUCER_STOPPED_2027-01-02.md)). The tests here use a false follower, a false producer
and a false firewall. No node runs in them, no rule is made, and CI does not run them.

| File | Where it runs | Does |
|---|---|---|
| `ac4-producer-stopped.mjs` | The follower's machine (A) | The scenario, its evidence and its verdict. It starts and stops no node |
| `ac4-b.ps1` | The producer's machine (B), Windows | `Prepare`: checks and B's certificate. `Run`: the whole run, and always the cleanup. `Cleanup`: if `Run` was cut short |
| `ac4-producer.ps1` | B, called by `ac4-b.ps1` | Starts, stops and reads the producer |
| `ac4-firewall.ps1` | B, called by `ac4-b.ps1` | Opens, reads back and removes one rule: one address, two ports, one program. It asks for elevation itself |
| `ac4-compare.mjs` | A, afterwards | Compares the producer's own blocks with those the follower gave |

Only the built-in dev network is accepted, with its public test key and disposable directories. Any other `chain_id`
stops the run before anything is sent.

## What is sent, and what is concluded

1. **Positive control:** a transfer given to the follower is included, and takes effect.
2. **Stop:** the operator stops the producer. The script waits until both of its ports are closed, the follower has no
   peer, the chain stands still, and no connection is left from the control (35 s, against 30 s in the node).
3. **Refusal:** the exact request is written to disk, then sent. The whole answer is kept.
4. **Restart,** on the same data directory. The script waits until ten new heights have been seen.
5. **Absence:** every block is read, and every transaction hash computed here. The same reading must find the control once.
6. **Record:** `before-resend.json` is written. The script then waits for a file named `RESEND` in its output directory.
7. **Resend** of the same bytes, only now. It must be in exactly one block, after the interval.

| Verdict | When |
|---|---|
| `PASS` | Every check held |
| `FAIL` | A hash, or a refusal other than `not_delivered`; the transfer in a block before the resend; no inclusion, or two |
| `INCONCLUSIVE` | `outcome_unknown` or `bad_response`, which leave a doubt; or the scenario was not the one meant |

**A `PASS` shows that no retransmission was observed** in the interval. `report.json` gives the refusal, the
retransmissions before the resend, the inclusions after it, and the follower's queue as four separate results.

**About "not retained":** the follower looks for a transaction's hash in its own mempool before anything else, and says
`pending` if it is there. The script asks by hash from just before the submission until the blocks are read, and keeps
every answer, with the mempool's size and eviction counters. That is direct evidence about the mempool, as the node
reports it, at each reading. It is not a reading of the process's memory. The follower does keep the *hash* of a
refused transfer and the class of the refusal, by design.

## Commands

On B, in the kit's directory: the three `.ps1` files, `mbongo-node.exe`, A's public `follower.pem`, and a `kit.json` with
`source_commit`, `node_sha256` and `follower_address`. Use an ordinary window. Windows asks for approval twice, to open and
to remove the rule:

```powershell
powershell -ExecutionPolicy Bypass -File .\ac4-b.ps1 Prepare
```

```powershell
powershell -ExecutionPolicy Bypass -File .\ac4-b.ps1 Run
```

`Run` stops the producer by itself four blocks after the control, for three minutes, and ends forty blocks after the
second transfer. Press Q to end early. Closing the window skips the cleanup: then run `Cleanup`.
**Stay at B until `cleanup complete`.** Windows drops an approval request that nobody answers. The script asks three times,
and the rule stays until one is accepted.

On A, the follower, then the scenario in another window. Listening on loopback, the follower only dials out:

```powershell
C:\mbongo-ac4\mbongo-node.exe --dev --no-mdns --bootnodes /ip4/<address of B>/tcp/31333 --p2p-host 127.0.0.1 --p2p-port 31333 --rpc-port 19944 --rest-port 18080 --producer-endpoint C:\mbongo-ac4\forward\endpoint.json --data-dir C:\mbongo-ac4\follower-data
```

```powershell
node scripts/s4/ac4-producer-stopped.mjs --sdk sdk/typescript --out <new directory> --rpc http://127.0.0.1:19944/rpc --rest http://127.0.0.1:18080 --producer-host <address of B> --forward-port 19955 --p2p-port 31333 --node-binary C:\mbongo-ac4\mbongo-node.exe --node-sha256 <sha256> --source-commit <commit> --data-dir C:\mbongo-ac4\follower-data
```

A's certificate and `endpoint.json` are made as [`AUTHENTICATED_FORWARDING.md`](../../docs/runbooks/AUTHENTICATED_FORWARDING.md)
says. Exchange only the `.pem` files, and check each SHA-256 over another channel.

**Not covered:** a network cut while the producer keeps running.

Tests: `node --test scripts/s4/ac4-producer-stopped.test.mjs`, after `npm ci && npm run build` in `sdk/typescript`.
