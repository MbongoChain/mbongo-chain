# Runbook: first operational private network

How to bring up a private MbongoChain network on separate machines: one producer and its followers. The followers
forward transactions to the producer over authenticated TLS, and compute tasks are executed and anchored with
bound receipts. It uses existing capabilities only, through the scripts in
[`scripts/private-network/`](../../scripts/private-network/).

| | |
|---|---|
| **For** | The **private experimental MVP**: identified operators, no public network, no real financial assets or third-party funds. These restrictions are required (operator guide, section 11) |
| **Not** | A human security audit. Forwarding has had none; one is required before any public or real-financial use |
| **Tested** | The whole sequence below, on **one machine**: three nodes on loopback in a Linux container, with an outsider in its own network namespace (2026-12-14). It has **not** yet been run on separate machines. That run is S4 |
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
