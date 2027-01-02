# Operator Guide: Mbongo Chain Node (MVP v0.2, in preparation)

| | |
|---|---|
| **Status** | **DRAFT.** It describes the node of the tag `v0.5-devnet-stable` (`53e5c499`), protocol v0.5. MVP v0.2 has no release. Section 2.1 names an unsigned pre-release of the node, and says how to see whether it is published |
| **For** | Someone who runs nodes of a **private test network**: a producer and followers, operated by people who know each other |
| **Not for** | A public network, real funds, or keys that matter |
| **Related** | [`DEVNET_V0.4_OPERATIONS.md`](DEVNET_V0.4_OPERATIONS.md), the Compute vertical on protocol v0.4 |

> Every key in the examples is a **TEST KEY**, public and worthless. With `--dev`, the authority and the funded
> accounts are printed in the source: anyone can sign as them.

## 1. What a node is

| Role | Flags | Does |
|---|---|---|
| **Producer** | `--producer` | Admits transactions, builds and signs the blocks. There is **one** per network: the genesis authority |
| **Follower** | (none) | Imports and verifies every block. Takes transactions from clients and sends them to the producer, or refuses them. Keeps none |

A follower never produces, and never admits a transaction itself. Every node verifies every block it imports:
the authority's signature, the chain, the state.

## 2. Install, and bring up a clean devnet

Two ways to get the node: the executables of the pre-release (2.1), or a build from source (2.3). Section 2.2 then
starts a devnet of three nodes on one machine, with either.

### 2.1 Download and verify

**The pre-release is a page of this repository:
[`v0.5-devnet-stable`](https://github.com/MbongoChain/mbongo-chain/releases/tag/v0.5-devnet-stable).** If that page does not
exist, or a download below answers 404, it is not published yet: build from source (2.3).

| File | For | SHA-256 |
|---|---|---|
| `mbongo-node` | Linux, x86-64 | `0a7b6e30eedcfe7b892eab028ccb5bc89e3f00f935b61135d9379361150e1c32` |
| `mbongo-node.exe` | Windows, x86-64 | `a653f53de43a0ae9b85c8516f152fd519a96ac17cea0dee4b31e4add34753bc2` |

Beside them: `SHA256SUMS`, `PROVENANCE.json` (commit, build run, toolchain, needs), `LICENSE` and
`THIRD-PARTY-NOTICES.txt`.

- **The executables are not signed.** A matching SHA-256 shows that the file is the one this guide describes. It does
  not prove who published it. Windows may warn about an unknown publisher.
- **Linux needs,** from the system: glibc 2.34 or later, libstdc++ of GCC 12 or later, and OpenSSL 3 (`libssl.so.3`,
  `libcrypto.so.3`). Ubuntu 24.04 has them. The commands also use `curl` and `ss`.
- **Windows needs** nothing more. The commands are for PowerShell 5.1 or later.
- The compute provider is not part of the pre-release.

Run the commands of 2.1 and 2.2 **in one terminal, in this order**: later ones use the directory and the variables of
earlier ones.

**Linux, Bash:**

```bash
mkdir mbongo-devnet && cd mbongo-devnet
BASE=https://github.com/MbongoChain/mbongo-chain/releases/download/v0.5-devnet-stable
for f in mbongo-node SHA256SUMS PROVENANCE.json LICENSE THIRD-PARTY-NOTICES.txt; do curl -fsSLO "$BASE/$f"; done
```

```bash
echo "0a7b6e30eedcfe7b892eab028ccb5bc89e3f00f935b61135d9379361150e1c32  mbongo-node" | sha256sum -c -
sha256sum -c --ignore-missing SHA256SUMS
ldd ./mbongo-node | grep "not found"
chmod +x mbongo-node
```

**Windows, PowerShell:**

```powershell
New-Item -ItemType Directory mbongo-devnet | Out-Null; Set-Location mbongo-devnet
$ProgressPreference = 'SilentlyContinue'
$base = 'https://github.com/MbongoChain/mbongo-chain/releases/download/v0.5-devnet-stable'
foreach ($f in 'mbongo-node.exe', 'SHA256SUMS', 'PROVENANCE.json', 'LICENSE', 'THIRD-PARTY-NOTICES.txt') {
  Invoke-WebRequest -UseBasicParsing "$base/$f" -OutFile $f
}
```

```powershell
(Get-FileHash mbongo-node.exe).Hash -eq 'a653f53de43a0ae9b85c8516f152fd519a96ac17cea0dee4b31e4add34753bc2'
foreach ($line in Get-Content SHA256SUMS) {
  $hash, $name = $line -split '  '
  if (Test-Path $name) { "${name}: $((Get-FileHash $name).Hash -eq $hash)" }
}
```

**Expected:** on Linux, `mbongo-node: OK`, then four files `OK`, and nothing from `ldd`. On Windows, `True`, then four files
`True`. **With anything else, stop:** do not run the file.

### 2.2 A producer and two followers on one machine

This devnet uses `--dev`, the built-in test network, whose keys are public. Every node listens on `127.0.0.1` only.

| Node | RPC | REST | P2P |
|---|---|---|---|
| Producer | 9944 | 8080 | 30333 |
| Follower A | 9945 | 8081 | 30334 |
| Follower B | 9946 | 8082 | 30335 |

**1. Check that the nine ports are free.** Expected: nothing printed. If a port is listed, stop the program that uses it
first.

```bash
ss -ltn | grep -E ':(8080|8081|8082|9944|9945|9946|30333|30334|30335) '
```

```powershell
Get-NetTCPConnection -State Listen -LocalPort 8080, 8081, 8082, 9944, 9945, 9946, 30333, 30334, 30335 -ErrorAction SilentlyContinue
```

**2. Start the three nodes.** They run in the background, and each writes its own log. Bash prints a job number and a process
id for each.

```bash
./mbongo-node --dev --no-mdns --p2p-host 127.0.0.1 --producer --block-time 1 \
  --data-dir producer > producer.log 2>&1 &
PRODUCER=$!
./mbongo-node --dev --no-mdns --p2p-host 127.0.0.1 --bootnodes /ip4/127.0.0.1/tcp/30333 \
  --producer-rpc-url http://127.0.0.1:9944/rpc --rpc-port 9945 --rest-port 8081 --p2p-port 30334 \
  --data-dir follower-a > follower-a.log 2>&1 &
FOLLOWER_A=$!
./mbongo-node --dev --no-mdns --p2p-host 127.0.0.1 --bootnodes /ip4/127.0.0.1/tcp/30333 \
  --producer-rpc-url http://127.0.0.1:9944/rpc --rpc-port 9946 --rest-port 8082 --p2p-port 30335 \
  --data-dir follower-b > follower-b.log 2>&1 &
FOLLOWER_B=$!
```

```powershell
$start = @{ FilePath = '.\mbongo-node.exe'; PassThru = $true; NoNewWindow = $true }
$producer = Start-Process @start -RedirectStandardOutput producer.log -RedirectStandardError producer.err.log -ArgumentList `
  '--dev --no-mdns --p2p-host 127.0.0.1 --producer --block-time 1 --data-dir producer'
$followerA = Start-Process @start -RedirectStandardOutput follower-a.log -RedirectStandardError follower-a.err.log -ArgumentList `
  '--dev --no-mdns --p2p-host 127.0.0.1 --bootnodes /ip4/127.0.0.1/tcp/30333 --producer-rpc-url http://127.0.0.1:9944/rpc --rpc-port 9945 --rest-port 8081 --p2p-port 30334 --data-dir follower-a'
$followerB = Start-Process @start -RedirectStandardOutput follower-b.log -RedirectStandardError follower-b.err.log -ArgumentList `
  '--dev --no-mdns --p2p-host 127.0.0.1 --bootnodes /ip4/127.0.0.1/tcp/30333 --producer-rpc-url http://127.0.0.1:9944/rpc --rpc-port 9946 --rest-port 8082 --p2p-port 30335 --data-dir follower-b'
```

**3. Wait until all three are ready,** at most a minute for each. Expected: `{"not_ready":[],"ready":true}`, three times. A
follower is ready when it has a peer. Until a node answers, `curl` may print `Failed to connect`: it tries again by itself.

```bash
for port in 8080 8081 8082; do
  curl -fsS --retry 30 --retry-delay 2 --retry-connrefused "http://127.0.0.1:$port/ready"; echo
done
```

```powershell
foreach ($port in 8080, 8081, 8082) {
  foreach ($try in 1..30) {
    try { (Invoke-WebRequest -UseBasicParsing "http://127.0.0.1:$port/ready").Content; break } catch { Start-Sleep 2 }
  }
}
```

**4. Check that they run the same network.** Expected: three lines, each with the chain id
`2fd700acc09b3d1752ca6fe21e7d6f4844917c5a9fcd41a34fe1d13d7deed1a4`.

```bash
grep "Chain id:" producer.log follower-a.log follower-b.log
```

```powershell
Select-String 'Chain id:' producer.log, follower-a.log, follower-b.log | ForEach-Object { $_.Line }
```

**5. Check that blocks are made and followed.** Expected: three heights, then, 30 seconds later, three heights that are each
at least 20 higher.

```bash
heights() { for port in 8080 8081 8082; do curl -fsS "http://127.0.0.1:$port/status" | grep -o '"height":[0-9]*'; done; }
heights; sleep 30; heights
```

```powershell
function Get-Heights { foreach ($port in 8080, 8081, 8082) { (Invoke-RestMethod "http://127.0.0.1:$port/status").height } }
Get-Heights; Start-Sleep 30; Get-Heights
```

**6. Check that all three hold the same block.** This takes the producer's last block, then asks each node for the block with
that hash. Expected: three identical lines, with the same `hash` and `height`.

```bash
HASH=$(curl -fsS http://127.0.0.1:8080/status | sed 's/.*"head_hash":"\([^"]*\)".*/\1/'); sleep 2
for port in 8080 8081 8082; do curl -fsS "http://127.0.0.1:$port/blocks/$HASH"; echo; done
```

```powershell
$hash = (Invoke-RestMethod http://127.0.0.1:8080/status).head_hash; Start-Sleep 2
foreach ($port in 8080, 8081, 8082) { (Invoke-WebRequest -UseBasicParsing "http://127.0.0.1:$port/blocks/$hash").Content }
```

**7. Stop.** Expected after the stop: no process and no port printed. Bash may print that its three jobs are done.

```bash
kill "$PRODUCER" "$FOLLOWER_A" "$FOLLOWER_B"; wait "$PRODUCER" "$FOLLOWER_A" "$FOLLOWER_B"
ps -o pid=,comm= -p "$PRODUCER,$FOLLOWER_A,$FOLLOWER_B"
ss -ltn | grep -E ':(8080|8081|8082|9944|9945|9946|30333|30334|30335) '
```

```powershell
$nodes = $producer, $followerA, $followerB
$nodes | Stop-Process; $nodes | Wait-Process -ErrorAction SilentlyContinue
Get-Process -Id $nodes.Id -ErrorAction SilentlyContinue
Get-NetTCPConnection -State Listen -LocalPort 8080, 8081, 8082, 9944, 9945, 9946, 30333, 30334, 30335 -ErrorAction SilentlyContinue
```

On Windows this ends the processes at once. That is safe for the data: see section 4.

**8. Clean up.** This deletes the directory, with the chain, the logs and the executable.

```bash
cd .. && rm -r mbongo-devnet
```

```powershell
Set-Location ..; Remove-Item -Recurse mbongo-devnet
```

If a step prints something else, read the three logs: section 9 lists the usual causes.

### 2.3 Build from source

```bash
git clone https://github.com/MbongoChain/mbongo-chain && cd mbongo-chain
git checkout v0.5-devnet-stable
cargo build --release -p mbongo-node      # Rust 1.85 or later
./target/release/mbongo-node --version
```

RocksDB also needs a C++ compiler and `libclang`. To run 2.2 with this build, copy the executable into a new directory
`mbongo-devnet` and start from that directory.

CI tests the node on Linux. It builds and runs on Windows, where CI tests only the compute crate. The node needs no
other service: storage is RocksDB, in its data directory. `--version` prints `0.1.0` for every build so far: identify an
executable by its SHA-256, and the protocol by the `Protocol:` line at start.

## 3. Configure

There is no configuration file: everything is a flag. `mbongo-node --help` lists them.

### 3.1 The network

Exactly one of:

- `--dev`: the built-in test network. Public keys, for experiments only.
- `--genesis <file>`: a network of your own, defined by a `mbongo-genesis:v1` file (RFC 0006 §1). Its
  `chain_id` is printed at start; every node of the network must print the same one.

A data directory belongs to the network it was created with. A node refuses a directory of another network,
or one from an older version, **without changing it.** There is no migration: start a new directory.

### 3.2 Producer

```bash
mbongo-node --genesis network.json --producer --producer-key-file authority.key \
  --block-time 5 --data-dir producer-data
```

- `authority.key` holds the authority's 32-byte Ed25519 seed as 64 hex characters. On Unix the node refuses
  it if its group or others have any permission on it, write included: use `chmod 600`. **On Windows nothing checks:** see section 3.5.
- The node refuses to start if that key is not the genesis authority.
- **At start it waits** until peers have answered and it has caught up (RFC 0006 §3). A producer with no peer, the
  first node of a new network or one restarted alone, starts with `--producer-start-alone <height>`, where the
  height is its local one, 0 for a new directory. The flag is for that one start: never put it in a script that
  runs again.

### 3.3 Follower

```bash
mbongo-node --genesis network.json --no-mdns --bootnodes /ip4/127.0.0.1/tcp/30333 \
  --rpc-port 9945 --rest-port 8081 --p2p-port 30334 \
  --producer-rpc-url http://127.0.0.1:9944/rpc --data-dir follower-data
```

On `dev` a forwarding follower shares the producer's machine, so it needs ports of its own: `--rpc-port`,
`--rest-port` and `--p2p-port`. The addresses they bind are `--rpc-host`, `--rest-host` and `--p2p-host`. The
start banner prints `P2P: 0.0.0.0:<port>` whatever `--p2p-host` says.

- `--bootnodes`: the producer's P2P address, or any other node's. They are dialled again whenever not connected.
- `--node-key-file`: a stable P2P identity, needed if others pin it with `/p2p/<id>` in their bootnodes.
- `--producer-rpc-url`: where submitted transactions go. **Loopback only:** the follower must be on the
  producer's machine. A follower on another machine uses `--producer-endpoint` instead (section 11). Without the flag, a follower refuses every well-formed submission, as `no_route`. A malformed or badly signed one
  is `invalid`, and one already in a block returns its hash.

### 3.4 Ports

| Port | Default bind | Serves | Who may reach it |
|---|---|---|---|
| P2P, 30333 | `0.0.0.0` | Blocks and sync between nodes | Other nodes of the network |
| JSON-RPC, 9944 | `127.0.0.1` | Submissions and reads. **On a producer, `produce_block` too** | **This machine only** |
| REST, 8080 | `127.0.0.1` | Reads and status | This machine, or a monitoring host you trust |

**Keep a producer's RPC on loopback.** It has no authentication, and anyone who reaches it can make the node
produce a block or submit transactions. **Loopback is not enough on a machine with a browser:** the RPC accepts
requests from any web origin, so a page open in a browser on that machine can call it. Run a producer on a machine
where nobody browses. Outside `--dev`, a producer refuses an `--rpc-host` that is not a loopback address; with
`--dev`, nothing stops you.

- mDNS discovery is on by default and advertises the node on every interface. **Pass `--no-mdns` to every node** and use
  `--bootnodes`: the mDNS library has known vulnerabilities, open to any host of the local network
  ([register](../development/rust-advisories.md)).
- A firewall should let in, on the P2P port, the other nodes of the network and nothing else.

### 3.5 Windows: file permissions are required, and yours to check

The node checks no permission on Windows: Rust's standard library reads no Windows access list, and checking
would need a new dependency. **Before the first start, and after every copy or restore,** verify that only
the node's account can read, and only administrators can change:

- the producer key file (`--producer-key-file`);
- with forwarding (section 11), the TLS `.key` files, the listener and endpoint files, and the
  list of followers, whose writer decides who may forward;
- the data directory, and any directory that holds these files.

Run the node under an account of its own, not an administrator's. Put the files in one directory first, then,
in PowerShell, with that account in place of `<account>`:

```powershell
icacls C:\mbongo\keys /inheritance:r /grant:r "<account>:(OI)(CI)(R)" "*S-1-5-32-544:(OI)(CI)(F)"
```

`*S-1-5-32-544` is the Administrators group, named so that the command works in any language. Then check
each file:

```powershell
Get-ChildItem C:\mbongo\keys | ForEach-Object { $_.Name; (Get-Acl $_.FullName).Access |
  Format-Table IdentityReference, FileSystemRights, AccessControlType, IsInherited -AutoSize }
```

Expect the node's account with `Read`, administrators, and `SYSTEM` at most. `Users`, `Everyone` or any other
account means a key others can read, or a file others can change. The data directory needs the node's account
to write; give it `(M)` there instead of `(R)`. These commands were tried on test files only.

## 4. Start and stop

- **Start:** the node prints its protocol, genesis, `chain_id`, ports and `PeerId`, then `Node started.` An error in
  its genesis, its data directory or most flags stops it **before** it opens the network. Two do not: **an invalid
  `--bootnodes` address is printed and skipped,** and **an RPC or REST port that cannot be bound** is reported
  after `Node started.`, and the process then exits with status 0. Check the log, not only the exit status.
- **Stop:** `Ctrl+C`, or `SIGTERM`. A block is written in one atomic batch: a crash leaves the old height or the
  new one. On a producer each block is synced to disk before it is announced. **A follower's last blocks are
  not:** after a power cut it may be a few blocks behind, and catches up from its peers.
- **Restart:** with the same flags, minus `--producer-start-alone`. Peers reconnect by themselves. **A producer that
  restarts with no peer answering waits with no time limit.** If it is alone, it needs `--producer-start-alone`
  with its current local height again, for that start only.
- **Reset:** stop the node and start it on a new, empty data directory. Pending transactions are never kept
  across a restart.

## 5. Health and status

On the REST port. All four are read-only, and describe **this node only**. The contract is
[`NODE_STATUS_ENDPOINTS.md`](../architecture/NODE_STATUS_ENDPOINTS.md).

| Endpoint | Use it for | Note |
|---|---|---|
| `GET /health` | Restart the process if it does not answer | Checks nothing else |
| `GET /ready` | On a producer, send traffic or not. **On a follower it only says a peer is connected,** of any network, and nothing about forwarding: watch `accepts_transactions` and `forwards` in `/status` | `503` with a reason: `catching_up`, `production_stopped`, `operator_needed`, `no_peers`, `storage` |
| `GET /status` | Dashboards | Height, head, peers, mempool, counters |
| `GET /transactions/{hash}/status` | Follow a submission | Section 6 |

- **Do not restart on `/ready` alone.** A producer catching up, or a follower whose producer is away, gains nothing
  from a restart. `operator_needed` asks for a person: read the log first.
- **Readiness does not mean "at the tip".** A node cannot know it. Compare `height` and `head_hash` with another node.
- A producer that cannot write blocks, for example with a full disk, can still be "ready". Watch `height`.

## 6. Transactions

**A hash returned by `submit_transaction` means admitted by the producer,** or already in a block. It does not mean
included.

| `error.data.kind` | Nothing was admitted | What to do |
|---|---|---|
| `invalid` | Yes | Fix the transaction |
| `rejected` | Yes | Depends: a wrong nonce or balance means fix it; a full mempool, or 64 pending from one sender, means send it again later. On the producer a bad signature is `rejected` too. The nonce expected is given for nonce errors only. The message is text, not a contract |
| `no_route`, `misrouted` | Yes | Fix the node's configuration |
| `not_delivered`, `producer_error` | Yes | Send it again later |
| `already_included` | It is in a block | Nothing: it succeeded |
| **`outcome_unknown`, `bad_response`** | **Unknown** | **Ask its status, then send the same transaction again** |

**After an unknown outcome, never sign a second transaction in its place.** Send the same one again, as often as
needed: one nonce means one inclusion. A second one with the next nonce could be included as well.

`GET /transactions/{hash}/status` answers `included`, `pending`, `forwarded`, `outcome_unknown`,
`forward_failed`, `evicted` or `unknown`. **Only `included` means in a block**, and the protocol defines no
finality. `unknown` means that this node knows nothing of it, which is not proof that it does not exist. What a
node remembers of transactions it does not hold is lost when it restarts.

## 7. Resource protection

The mempool and forwarding limits are flags, named below. The others are constants: changing them means building the
node.

| Where | Limit |
|---|---|
| Mempool | `--mempool-max-pending`, 8192 by default, and 64 per sender. Pending transactions expire after `--mempool-ttl-secs`, 3600 by default |
| P2P connections | 64 inbound and 16 outbound established; 32 inbound and 16 outbound pending; 8 inbound per IP address, **loopback included,** so peers on one host share them; 2 per peer |
| P2P traffic | Rates of new connections and of requests per peer and in all. Frames of at most 16 MiB |
| Forwarding | 32 transactions in flight per follower, a time limit per transaction (`--forward-timeout-ms`, 5000 by default), no retry |
| RPC and REST | **No limit on requests, and no authentication.** Keep them on loopback, or behind something that has both |

## 8. Logs and monitoring

- `RUST_LOG` chooses what is written, as `env_logger` reads it: `RUST_LOG=info` for operations,
  `RUST_LOG=info,mbongo_network=debug` to look at P2P. With nothing set, only errors are written.
- At `info`, a P2P summary line gives connections and refusals once a minute, when they changed. With nothing set it
  never appears.
- **Debug levels write a lot.** Do not leave them on.
- Logs hold addresses, peer ids, hashes and heights. They must not hold a key. If you find one, report it privately
  (section 12).
- Monitor `/health` for liveness, `/ready` for service, and in `/status`: `height` that moves, `peers` above 0,
  `mempool.pending` against `max_pending`, `evictions`, and `forwards` other than `accepted`.

## 9. Recovery

| Situation | What to do |
|---|---|
| A node does not start | Read its last lines: it names the flag, the file or the directory |
| "belongs to chain …" | The data directory is of another network. Use a new one |
| Producer: `catching_up` that lasts | No peer answers. Check the network. A producer alone needs `--producer-start-alone` with its current height, for that start |
| Producer: `operator_needed` | A block signed by the authority cannot be applied. Find its source, stop it, and restart the producer (RFC 0006 §3, Recovery) |
| Follower: `no_peers` | Check `--bootnodes` and the firewall |
| Follower behind | It catches up by itself, with backoff. Compare `height` with the producer |
| A submission `outcome_unknown` | Section 6 |
| Disk full | Stop the node, free space, restart. A producer that cannot write stops producing |

The restart matrix of `DEVNET_V0.4_OPERATIONS.md` predates the producer's start gate: it does not test the
restarts described here.

## 10. Known limits of the MVP

- **One producer,** the genesis authority. No fork choice and no finality rule.
- **No wallet, keystore or faucet:** deferred (AC2 and AC3 are not met). Transactions are signed with development
  identities.
- **No authentication on RPC or REST,** and no limit on their requests.
- **Operation on separate machines** has been accepted in two scopes only, on two Windows machines: a transfer with the
  producer stopped ([AC4](https://github.com/MbongoChain/mbongo-chain/issues/208#issuecomment-8299051243)) and four
  restarts ([AC9](https://github.com/MbongoChain/mbongo-chain/issues/208#issuecomment-8300703364)). A restart of a machine,
  a power cut and a network cut were not tested. The rest of S4 is open.
- Pending transactions, and what a node remembers of others, are lost on restart.
- No fees: the mempool's limits are the only defence against a flood of valid transactions.
- **Nothing here is quantum-resistant.** See section 10.1 of `S3_AUTHENTICATED_FORWARDING_PROPOSAL.md`.

## 11. Forwarding between machines (private experimental MVP)

> **For a private experimental network only.** It has been measured on isolated networks on one machine. On separate
> machines it has run in the scopes that section 10 names, and under no hostile traffic. It has had an independent AI technical review
> and **no human security audit**. The owner allowed it for the private experimental MVP under the restrictions
> below; a human audit remains required before any public or real-financial use.

**What it adds:** a producer opens a separate listener, `--forward-listener <file>`, that takes transactions from
followers on other machines over **TLS 1.3, with a certificate on each side, and an explicit list of
certificates.** A follower uses `--producer-endpoint <file>` instead of `--producer-rpc-url`. Its full runbook is
[`AUTHENTICATED_FORWARDING.md`](AUTHENTICATED_FORWARDING.md).

**Restrictions, all required:**

- No public network. No real financial assets, and no third party's funds.
- Operators identified and authorized by the network's owner.
- The firewall rule and authenticated forwarding, as below.
- The resource limits of section 7 and the requirements below.

**Certificates.** Each node makes its own key and certificate with `openssl`, and the key never leaves the
machine. Operators exchange the certificates, and check each SHA-256 by another channel, such as a call.

**Rotation.** Adding or replacing a follower's certificate needs a restart of the producer, except behind a
private authority, and of that follower. Replacing the producer's certificate needs a restart of every follower. A producer's certificate is replaced in steps: followers trust the new one beside the old, then the
producer switches, then followers drop the old one.

**Revocation.** Remove the follower from the list and replace the file in one step. A connection that is open is
refused at its next request, with no restart. There is no revocation list and no OCSP.

**Firewall: required,** not advised. Let in, on the forward port, the followers' addresses and nothing else. The node
does not check it.

**Admission (SEC-01).** The design is
[`S3_FORWARD_LISTENER_ADMISSION_PROPOSAL.md`](../architecture/S3_FORWARD_LISTENER_ADMISSION_PROPOSAL.md), section 5.1.

| | |
|---|---|
| Connections of a follower | **Up to 4, kept and reused.** A connected follower does not compete for handshakes |
| Before authentication | **48 places, 4 for one source address,** and 1 s to begin a handshake, 3 s to end it, both counted from the connection |
| After authentication | **80 places of their own, 8 for one follower** |
| A follower withdrawn | The list is read every 250 ms. Then its new requests are refused, one still waiting for admission is stopped with nothing admitted, and its connections are closed, then dropped 250 ms later whatever they were still sending. A list not read for 1 s accepts no one. These times run from the node's read of the file: a disk that stalls delays the read, and the node does not bound that |
| A connection's life | Idle at most 60 s, renewed after 10 minutes, and ended after 10 min 20 s in any case. A follower that does not read its answers for 5 s loses the connection. A certificate's dates are checked at each request and every 250 ms on an open connection, so an expired certificate's connections close |

**Even then,** a follower that has to connect while the handshake stage is full is refused, and knows that nothing
was sent. **Followers behind one address share its 4 places,** so two that connect at the same moment can be refused
once.

**Measured on the merged code, three runs, isolated networks on one machine (not separate hosts):**

| Situation | Result |
|---|---|
| A connected follower, 1 to 24 hostile sources, and 64 that the rule lets in | Forwarding goes on: every transaction admitted |
| A follower that restarts, firewall rule in place, 64 hostile sources outside it | Back in 5.9 ms to 6.5 ms |
| A follower that starts, the same | First forward in 6.2 ms to 10.1 ms |
| **No firewall rule, 6 hostile sources:** a follower that restarts | Back in 0.22 s to 0.44 s |
| **No firewall rule, 24 hostile sources** (measured before the last correction, on #318) | A follower that restarts: back after 0.55 s to 9.3 s. One that starts: 1.2 s to 5.9 s; on earlier candidates, **never within 30 s** in one run of each |
| **Hostile hosts that the rule lets in:** a follower that starts | 1 host: 6 ms. 6: up to 0.54 s. 12: up to 1.17 s. **64: never within 30 s,** in each of the three runs |

**So the firewall decides whether a follower can come back.** Without the rule, or with a rule that lets the wrong
addresses in, anyone who reaches the forward port can keep followers from starting or reconnecting, for as long as
they keep at it. Followers already connected keep forwarding. Blocks go on either way. A host that the rule lets in
and that turns hostile holds at most 4 places before authentication; the listener has 48. **Enough such hosts
keep followers from starting:** 64 did, in every run. So let in only the followers' own addresses, and treat a
follower host that may be compromised as an incident: remove its certificate from the list and its address from
the rule.

**Accepted risks, private experimental MVP only.** The owner accepted two measured risks. Neither is a guarantee
for any other kind of network.

1. **Allowed hosts that turn hostile can keep followers from starting or reconnecting,** as the table shows.
   Followers already connected, and blocks, are not affected.
2. **The producer's CPU at 64 allowed sources.** The acceptance criterion is under 1 core above the producer's
   normal use. With 64 hostile sources that the rule lets in, it used **1.02 to 1.06 cores above** on a 4-vCPU
   cloud machine, and 1.05 to 1.14 on another cloud runner. Blocks were not slowed, and memory grew by about 5 MiB. The criterion
   is recorded as **not met, risk accepted**; it was not relaxed.

**Provisional requirements for a producer that forwards.** These are measured on one kind of machine. They are
not certified minimums, and a machine that meets them is not proven to meet the criterion; separate machines will
test them in S4.

- At least 4 vCPU, and no CPU quota below 2 cores for the node.
- At least 4 GiB of memory available to the node.
- The firewall rule, and authenticated forwarding: required.
- **At most 64 allowed source addresses,** until more are measured.
- Monitoring of CPU, memory, block height and the forwarding counters of `/status`.
- On Windows, the file permissions of section 3.5, checked.

**Deployment check, before relying on it:**

1. On the producer, the rule is there: `nft list ruleset` on Linux, or the Windows firewall rule for the forward
   port. It lets in the followers' addresses only.
2. From a machine that is not a follower, a connection to the forward port fails: `nc -vz -w 3 <producer> <port>`
   must time out or be refused.
3. From each follower, the same command connects, and `GET /status` on the follower shows `accepts_transactions`
   true and forwards counted as `accepted` after a test transaction.
4. On Windows, section 3.5's check of the key, configuration and list files.

**Recovery:** a follower that cannot reconnect while the producer runs: check the rule first, then the list, then
restart the follower. Transactions it reported as `not_delivered` were not admitted and can be sent again;
`outcome_unknown` ones follow section 6.

## 12. Reporting a security problem

Privately, through the repository's **Security** tab, as `.github/SECURITY.md` says. Never in a public issue.
