# Runbook: first operational private network

How to bring up a private MbongoChain network on separate machines: one producer and its followers. The followers
forward transactions to the producer over authenticated TLS, and compute tasks are executed and anchored with
bound receipts. It uses existing capabilities only, through the scripts in
[`scripts/private-network/`](../../scripts/private-network/).

| | |
|---|---|
| **For** | The **private experimental MVP**: identified operators, no public network, no real financial assets or third-party funds. These restrictions are required (operator guide, section 11) |
| **Not** | A human security audit. Forwarding has had none; one is required before any public or real-financial use |
| **Tested** | The whole sequence below, on **one machine**: three nodes on loopback in a Linux container, with an outsider in its own network namespace (2026-12-14). First run on separate machines: 2026-12-15, **two of three nodes so far** (section 13). S4 is not accepted |
| **Read first** | [`OPERATOR_GUIDE.md`](OPERATOR_GUIDE.md), section 11, and [`AUTHENTICATED_FORWARDING.md`](AUTHENTICATED_FORWARDING.md) |

> Every key here is a **test key**. `network.mjs` makes new ones for each network. Never fund them with anything
> of value.

## 1. Machines

| Machine | Needs |
|---|---|
| **Producer** | Linux. At least 4 vCPU, no CPU quota below 2 cores, at least 4 GiB of memory free for the node. `nft`, `openssl`, `curl`, `nc` |
| **Followers** | Separate machines. Linux, or Windows with the ACL check of the operator guide, section 3.5. `openssl`, `curl`, `nc` |
| **An outsider** | Any machine on the same network that is **not** a follower. It proves the firewall |
| **The operator's machine** | Node 20.19 or later, to make the network and send test transactions |

**At most 64 allowed follower addresses** until more are measured. These are provisional requirements, measured on one
kind of machine, not certified minimums.

## 2. Build once, from one commit

On a Linux machine with Rust 1.94 and Node 20.19 or later, at a `dev` commit:

```bash
cargo build --release --locked -p mbongo-node
cargo test -p mbongo-node --test forward_netns --release --locked --no-run   # the compute flows, step 9
(cd sdk/typescript && npm ci && npm run build)                               # the test transactions, step 8
sha256sum target/release/mbongo-node
```

Copy the same binary to every machine and compare its sha256 there. On each machine, record its configuration:
`bash scripts/private-network/record.sh > host-<name>.txt`.

## 3. Make the network (operator's machine)

```bash
node scripts/private-network/network.mjs sdk/typescript net <network-name>
```

This writes the following into `net/`:
- `genesis.json`: canonical `mbongo-genesis:v1`;
- `chain-id.txt`;
- `authority.key`: the producer's seed;
- `accounts.json`: the funded test accounts.

Copy `genesis.json` to every node and `authority.key` to the producer only, then delete it from the operator's
machine. Keep `accounts.json` with the operator.

## 4. Certificates

```bash
bash scripts/private-network/cert.sh producer producer IP:<producer-address>    # on the producer
bash scripts/private-network/cert.sh follower follower-a                        # on each follower
```

Each prints its certificate's SHA-256.
- Copy each follower's `.pem` to the producer, and the producer's `.pem` to each follower.
- **Check every SHA-256 with the other operator by phone.** The link's security rests on that check.
- A `.key` file never leaves its machine.

## 5. Producer

```bash
sudo bash scripts/private-network/firewall.sh 9955 30333 <follower-a-address> <follower-b-address>
bash scripts/private-network/producer.sh ./mbongo-node <producer-address> 9955 follower-a follower-b \
  -- --producer-start-alone 0
```

- **`--producer-start-alone 0` is for the very first start only.** After that, a producer waits for its followers
  to answer, and starts producing when it has caught up.
- Check that the `Chain id:` it prints equals `net/chain-id.txt`.

## 6. Followers

```bash
bash scripts/private-network/follower.sh ./mbongo-node follower-a https://<producer-address>:9955 \
  /ip4/<producer-address>/tcp/30333
```

The follower's RPC (9944) and REST (8080) stay on its loopback. A follower that shares a machine with another
node needs its own `--rpc-port`, `--rest-port` and `--p2p-port`, after `--`.

## 7. Deployment check

```bash
bash scripts/private-network/check.sh outsider <producer-address> 9955                  # on the outsider: must FAIL to connect
bash scripts/private-network/check.sh follower <producer-address> 9955 http://127.0.0.1:8080   # on each follower
```

**Do not go on unless both pass.** A forward port that an outsider can reach means anyone can keep followers
from starting.

## 8. Transactions

On a follower, or on the operator's machine with a path to that follower's RPC:

```bash
node scripts/private-network/tx.mjs sdk/typescript net http://127.0.0.1:9944/rpc 20 http://127.0.0.1:8080
```

It signs transfers between two test accounts for this network's `chain_id`, and submits them to the follower. It
then follows each one until it is `included`.
- Pass the REST URL of every node you can reach, to check inclusion on all of them.
- For a later batch, set `MBONGO_START_NONCE` to the next nonce.
- On each node, `bash scripts/private-network/check.sh status http://127.0.0.1:8080` must show the same `height`
  and `head_hash`.

## 9. Compute

On the producer, with the test binary built in step 2:

```bash
MBONGO_COMPUTE_GENESIS=net/genesis.json MBONGO_COMPUTE_FLOWS=5 MBONGO_COMPUTE_TAG=1 \
  target/release/deps/forward_netns-<hash> --ignored --exact compute_flows --nocapture
```

Each `COMPUTE ok … receipt=bound` line is one complete flow, against the producer's own RPC and REST:
1. a `ComputeTask` is submitted;
2. the reference control plane discovers it;
3. the reference worker executes it;
4. its receipt is anchored and checked against the task's commitments.

It signs with the compute keys that `network.mjs` funded. They are public test keys.

## 10. Restart and recovery

- **A follower:** stop it and run step 6 again. It reconnects and forwards, with no change on the producer.
- **The producer:** stop it and run step 5 again **without** `--producer-start-alone`. It reports `catching_up`
  until a follower answers and 30 s pass without progress, then produces again. No transaction it had admitted
  but not yet included survives the restart. Send those again (operator guide, section 6).
- After either, run step 8 again.

## 11. Operating it

- Watch, on each node's `/status`: `height` that moves, `peers`, `accepts_transactions`, and the forwarding
  counters. Also watch the producer's CPU and memory against section 1.
- **A follower host that may be compromised is an incident:** remove its certificate from the producer's list and
  its address from the firewall (operator guide, section 11).
- Keep every log and `host-*.txt` with the binary's sha256 and the commit.

## 12. What the local test showed, and what it did not

The local test ran on one machine, on 2026-12-14.
- **Shown:**
  - genesis and `chain_id` accepted;
  - certificates and configuration accepted;
  - the firewall check, with a positive control: the outsider connected before the rule and was refused after
    it;
  - 20 transfers through followers, each included on all three nodes;
  - 3 compute flows with bound receipts;
  - a follower restart and a producer restart, each followed by more included transfers;
  - all nodes at the same height and head.
- **Not shown:** anything about separate machines, real network paths, other hardware, or load. Those are S4.

## 13. First run on separate machines, 2026-12-15 (in progress)

**Milestone: 2026-12-15 is the first day MbongoChain ran as an operational private network on separate machines,** with
a producer and one follower on two continents.

The network `mbongo-private-1`, commit `36888ab6`, the same verified genesis and binaries on every node. Addresses and
certificates are in the network's private configuration repository, not here. **This is operational evidence, not
S4 acceptance.**

| Machine | Role | State |
|---|---|---|
| Cloud VPS in Europe, Ubuntu 24.04, 6 vCPU, 12 GB | Producer | Running as a system service |
| Laptop in North America, Ubuntu 24.04 under WSL2 | `mbongo-follower-01` | Connected |
| Second computer, native Windows | `mbongo-follower-02` | **Not connected yet** |

### 13.1 Multi-host blockchain operation

- **Synchronization:** the producer and follower-01 reported the same `height` and `head_hash` at each comparison
  (heights 11, 52, 172 and 247).
- **Transactions:** 20 of 20 transfers sent through follower-01 were included, and read as `included` on both nodes.
- **Producer restart:** the service was restarted without `--producer-start-alone`. It reported `catching_up`, then
  produced again on the existing chain. A restart of the whole machine was not tested.
- **Firewall, from outside:** a cloud runner that is not a listed follower reached port 22 (the positive control), and
  could not connect to 9955, 30333, 9944 or 8080. From follower-01's listed address, 9955 and 30333 were open. The
  check covered IPv4 only; the node listens on no IPv6 address.

### 13.2 Compute, on the VPS

5 of 5 flows gave a bound receipt (tasks and receipts between heights 158 and 172). Client, control plane and worker all
ran on the producer's machine, as in section 9.

### 13.3 Compute, away from the VPS

3 of 3 flows gave a bound receipt (heights 239 to 247). The same test binary ran on follower-01's machine, against
follower-01's own RPC and REST. The tasks and the receipts reached the producer through authenticated forwarding: its
counter of accepted forwards went from 20 to 26. The six blocks that hold them were read from both nodes and were
identical.

**What this does not show.** Client, control plane, data plane and worker ran in **one process**, on one machine. The
reference data plane is in memory, so the private input did not travel between machines. The workload was the reference
`reverse-bytes` profile, not a useful one. A client on one machine using a provider on another was not run: the
provider service listens on loopback only and leaves remote exposure and TLS to its operator.

### 13.4 Deviations from this runbook

- **Order.** Section 7 says not to go on before the outsider check passes. The 20 transfers were sent first. The check
  passed afterwards: first from an unlisted source inside the VPS, then from outside. The firewall rule itself was in
  place, and read back, before the producer started.
- **Authority key backup.** The encrypted recovery copy was not complete when the key was put on the producer and the
  network started. **Still open.** The original was kept.
- **Follower-01's host.** WSL stops an idle distribution, so the follower depends on a session being kept open. It does
  not come back by itself after a restart of that computer.

### 13.5 Status

| Item | Status |
|---|---|
| Producer and one follower on separate machines, transfers, producer service restart | Done |
| Firewall check from outside, ports 9955 and 30333 | Done |
| Compute with bound receipts, on the VPS and on another machine | Done, within the limits of 13.3 |
| Compute with a client on one machine and a provider on another | **Not shown** |
| Encrypted authority key backup, recoverability verified | **Open** |
| Producer certificate and endpoints published in the private configuration repository, after review | Done |
| follower-02 connected; three nodes at one height and hash; transfers through it, included on all three | **Open** |

**S4 (#208) still requires,** among others: evidence for each criterion in force, AC1 and AC4 to AC11
([specification](../product/MVP_v0.2_NETWORK_READINESS.md), section 6). In particular, none of these was run here:
- the explicit failure of a follower with no route to the producer (AC4);
- total-supply conservation over the complete state (AC6);
- the refusal of a forged block and of a transaction for another network (AC7);
- a generic job on the contained provider (AC8);
- recovery of every role, with state agreeing on all nodes (AC9);
- a clean setup from published artifacts, following the guide alone (AC10).

AC2 and AC3 stay deferred, not met.

**Security residuals, unchanged by this run:**
- The two risks the owner accepted for the private experimental MVP (operator guide, section 11): allowed hosts that
  turn hostile can keep followers from starting, and the producer's CPU criterion A6 is **not met**, risk accepted.
- On the deployed commit, the forwarding acceptance job failed its latency criterion A1 in 2 of 3 runs, by
  milliseconds (p99 0.004 s; push CI run 49343845033). It is **unresolved** and kept for S4.
- Forwarding has had no human security audit.
