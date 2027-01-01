# Mbongo Chain

[![CI](https://github.com/MbongoChain/mbongo-chain/actions/workflows/ci.yml/badge.svg)](https://github.com/MbongoChain/mbongo-chain/actions/workflows/ci.yml)

**A deterministic verification layer for off-chain AI inference receipts.**

Mbongo Chain verifies cryptographic receipts from off-chain AI inference. It does not execute AI models on-chain. Validators verify receipts deterministically and settle economic outcomes. Execution is off-chain; the chain provides trust and settlement.

[![License: Apache-2.0](https://img.shields.io/badge/License-Apache%202.0-blue.svg)](https://opensource.org/licenses/Apache-2.0)
[![Rust Version](https://img.shields.io/badge/rust-1.85%2B-blue.svg)](https://www.rust-lang.org)

---

## Current Status

**Protocol:** v0.5 (chain identity and authenticated blocks, RFC 0006, on the v0.4 compute task commitment) — tag `v0.5-devnet-stable` @ `53e5c499`. The published SDK, `@mbongo/sdk` 0.2.0, is for v0.4 only: for v0.5, use the one in this repository ([how](./docs/integration/API_AND_SDK.md))

**Branch:** All development targets `dev`. PRs must target `dev`.

> v0.5 activates on a clean version boundary: a network starts from its own
> genesis file, in empty data directories, on storage schema 5. Nothing is
> migrated: a directory of an earlier schema is refused and left unchanged.
> Nodes of another version or network do not negotiate. See
> [PROTOCOL_LOCK_v0.5.md](./docs/specs/PROTOCOL_LOCK_v0.5.md). This is a
> devnet protocol version, not a product release, and not mainnet-ready.

### Implemented Now

- Block and transaction data structures (SCALE-encoded, BLAKE3 hashing)
- Typed transaction payloads (`TransactionPayload`, explicit codec indexes)
- **Receipt anchoring (RFC 0002):** `AnchorReceipt` transactions validated
  under a normative deterministic rule order and committed atomically with
  block state; global `task_id` uniqueness; canonical receipt bytes in a
  dedicated RocksDB column family (schema v2)
- Account model (balance, nonce)
- Transfer execution and validation (signature, nonce, balance, replay protection)
- Persistent storage (RocksDB, atomic `WriteBatch`, schema versioning + migration)
- Multi-node devnet: 1 producer + N followers over libp2p (`/mbongo-sync/3/<c>`, `<c>` = the first 16 hex characters of the chain id: nodes of different networks do not negotiate)
- Block sync: bootstrap from genesis, height-based request/response, block announcement
- Timed block production (`--producer`, `--block-time`)
- JSON-RPC 2.0 and REST API
- Deterministic replay harness and devnet convergence harness (with receipt traffic)

### Explicitly NOT in Scope for v0.2 / v1

- Proof of Stake, Proof of Useful Work, PoX consensus
- AIDA regulator
- GPU marketplace, compute provider runtime, Docker/WASM execution
- TEE attestation, ZK-ML proofs
- On-chain AI model execution
- Block rewards (no economics in v0.2)
- Smart contracts, gas metering
- REST compute job submission

See [VISION_v2.md](./docs/VISION_v2.md) and [tokenomics.md](./docs/tokenomics.md).

---

## Technology Stack (v0.2-devnet-stable)

Core Language:
- Rust (stable toolchain)

Networking:
- libp2p (gossipsub, request/response)

Storage:
- RocksDB (persistent state)
- Atomic WriteBatch

Serialization:
- SCALE encoding

Cryptography:
- Ed25519 signatures
- BLAKE3 hashing

APIs:
- JSON-RPC 2.0
- REST API

Testing:
- Deterministic replay harness
- Devnet convergence harness

---

## Quick Start (Windows PowerShell)

### Prerequisites

- **Rust** 1.85+ ([install via rustup](https://rustup.rs/)). CI tests on 1.94.0, and checks that 1.85 builds
- **Git**

### Clone, Build, Test

```powershell
git clone https://github.com/MbongoChain/mbongo-chain.git
cd mbongo-chain
git checkout dev

cargo build --workspace
cargo test --workspace
```

### Run Producer + Follower (Two Terminals)

**Terminal 1 — Producer:**

```powershell
cargo run --bin mbongo-node -- --dev --no-mdns --producer --block-time 5 --rpc-port 9944 --rest-port 8080 --p2p-port 30333 --data-dir data_producer
```

**Terminal 2 — Follower:**

```powershell
cargo run --bin mbongo-node -- --dev --no-mdns --bootnodes /ip4/127.0.0.1/tcp/30333 --producer-rpc-url http://127.0.0.1:9944/rpc --rpc-port 9945 --rest-port 8081 --p2p-port 30334 --data-dir data_follower
```

A follower holds no transaction. It sends each one it is given to the producer at
`--producer-rpc-url`, and answers with the hash only once the producer has admitted it.
Without that flag it refuses them. The address must be on the same host (loopback): the
producer's RPC has no authentication. For a producer on another host, both sides need
certificates: see [`docs/runbooks/AUTHENTICATED_FORWARDING.md`](docs/runbooks/AUTHENTICATED_FORWARDING.md).

Every node needs exactly one of `--dev` (the built-in dev genesis, public test
keys) and `--genesis <file>` (a network defined by its genesis file, RFC 0006
§1). A data directory belongs to the genesis it was created with: a node
refuses a directory created with another genesis, or one with no
`MBONGO_GENESIS` marker, such as a directory from an earlier version. Start
from an empty directory.

Every block after genesis is signed by the genesis authority (RFC 0006 §3),
and a node refuses a block from any other producer. With `--dev`, a
`--producer` signs with the public dev authority key. With `--genesis`, it
needs `--producer-key-file <file>`, holding the authority's 32-byte Ed25519
seed as 64 hex characters, and refuses to start if that key is not the
authority. `--dev` with `--producer-key-file` is refused.

The node runs mDNS discovery unless it is given `--no-mdns`, and a node that
runs it accepts DNS packets from any host on its local network
(RUSTSEC-2026-0491). Peers are named with `--bootnodes` instead, as above.
The Docker devnet, the MVP launch and acceptance scripts and the compute
vertical start every node with `--no-mdns` (SEC-MDNS). CI checks this with
`scripts/check-sec-mdns.mjs`, the Docker devnet job and the compute vertical.
`scripts/devnet/start-devnet.ps1`
runs the frozen v0.4 release, which has no such flag: its nodes run mDNS.

### Run Validation Harnesses

```powershell
cargo run -p mbongo-node --bin devnet_harness
cargo run -p mbongo-node --bin replay_harness
```

Or: `.\scripts\devnet_test.ps1` and `.\scripts\replay_test.ps1`

See [DEV_ONBOARDING.md](./docs/DEV_ONBOARDING.md) for full CLI reference.

---

## Dockerised Devnet (3 nodes)

A reproducible 1-producer + 2-follower devnet that boots from a clean
checkout with one command, on any machine that runs Docker. It is the
cross-platform counterpart of the PowerShell devnet under `scripts/devnet/`,
which remains the tool for long-running Windows soaks.

### Prerequisites

- Docker Engine 24+ (Docker Desktop on Windows/macOS)
- Docker Compose v2+ (`docker compose version`)
- GNU Make, only if you want the `make` shortcuts

### Boot it

```bash
make devnet-up
```

Or, without Make (identical behaviour — the target only delegates):

```bash
./scripts/devnet/docker-devnet.sh up
```

That command builds the devnet image, starts the three nodes on a dedicated
Compose network, waits until each one reports healthy, then runs the
`convergence_probe` binary against all three. It exits `0` only if the nodes
agree on the same height and tip hash **and** the chain produced a new block
while the probe was watching. On failure it prints container state, health
status and recent per-node logs, then exits non-zero.

### Tear it down

```bash
make devnet-down            # or ./scripts/devnet/docker-devnet.sh down
```

This removes the containers, the network and any volumes. It is safe to run
when nothing is up, and safe to run twice. Node state lives in the container
writable layer, so every boot starts from a fresh genesis.

### Configuration

Three layers, applied in order:

| File | Versioned | Purpose |
|------|-----------|---------|
| `.env.base` | yes | Deterministic defaults. A fresh checkout boots with this file alone. |
| `.env.local` | **no** (gitignored) | Your personal overrides. Optional — never required. |
| `.env.ci` | yes | Deterministic overrides for automated runs (`DEVNET_ENV=ci`). |

To override something locally, create `.env.local` with only the keys you
want to change — never edit `.env.base`:

```bash
echo "MBONGO_HOST_RPC_PORT=31944" > .env.local
echo "MBONGO_BLOCK_TIME=2"       >> .env.local
```

To use the CI layer instead:

```bash
DEVNET_ENV=ci ./scripts/devnet/docker-devnet.sh up
```

### Exposed host ports

Only one: the producer JSON-RPC, published on **loopback only** at
`127.0.0.1:${MBONGO_HOST_RPC_PORT}` (default `29944`, chosen to avoid the
operational devnet on 9944-9946 and the in-process harness on 19944-19946).
Followers and the REST APIs are reachable only from inside the Compose
network. Set `MBONGO_HOST_RPC_PORT=0` to let Docker pick a free port.

```bash
curl -X POST -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","method":"get_block_height","id":1}' \
  http://127.0.0.1:29944/rpc
```

### About `0.0.0.0`

Inside the containers the node is started with `--rpc-host 0.0.0.0` and
`--rest-host 0.0.0.0` so the services can reach each other across the
Compose network. **This is a devnet-only setting, not a production
default.** The node itself still binds `127.0.0.1` when those flags are not
passed, and the RPC surface has no authentication — never expose it on an
untrusted network.

### One source of truth for convergence

The verdict comes from `convergence_probe`
([crates/mbongo-node/src/bin/convergence_probe.rs](./crates/mbongo-node/src/bin/convergence_probe.rs)),
which shares its height/tip-hash rules with `devnet_harness` through
`mbongo_node::convergence`. Nothing in the Compose file, the healthchecks
or the Makefile re-implements that comparison. The container healthchecks
only answer a narrower question — "does this node serve JSON-RPC yet?" — via
the `ping` method.

### Further reading

- [Devnet Developer Guide](./docs/development/devnet.md) — day-to-day usage:
  environment layers, inspecting the running network, troubleshooting, and
  when to prefer the native harness.
- [Deterministic Devnet Architecture](./docs/architecture/devnet-infrastructure.md)
  — design and boundaries: topology, bootstrapping, readiness versus
  convergence, what determinism does and does not guarantee, and the
  invariants to preserve when changing this infrastructure.

---

## Documentation

| Document | Purpose |
|----------|---------|
| [DEVNET_STABILITY_REPORT.md](./docs/DEVNET_STABILITY_REPORT.md) | Freeze documentation, test matrix |
| [DEV_ONBOARDING.md](./docs/DEV_ONBOARDING.md) | Quick start, CLI reference, devnet commands |
| [ARCHITECTURE_OVERVIEW_FOR_NEW_DEVS.md](./docs/ARCHITECTURE_OVERVIEW_FOR_NEW_DEVS.md) | Layer separation and block flow |
| [architecture/compute-receipts.md](./docs/architecture/compute-receipts.md) | Receipt anchoring: data model, cryptographic domains, validation, storage |
| [development/compute-receipts.md](./docs/development/compute-receipts.md) | Building, signing, anchoring and verifying receipts with the SDK |
| [PROTOCOL_LOCK_v0.5.md](./docs/specs/PROTOCOL_LOCK_v0.5.md) | Current frozen surfaces, and the evidence for the lock |
| [PROTOCOL_LOCK_v0.4.md](./docs/specs/PROTOCOL_LOCK_v0.4.md) | Superseded v0.4 lock (historical) |
| [PROTOCOL_LOCK_v0.3.md](./docs/specs/PROTOCOL_LOCK_v0.3.md) | Superseded v0.3 lock (historical) |
| [PROTOCOL_LOCK_v0.2.md](./docs/specs/PROTOCOL_LOCK_v0.2.md) | Superseded v0.2 lock (historical) |
| [COMPUTE_INTERFACE_v0.1.md](./docs/specs/COMPUTE_INTERFACE_v0.1.md) | Future receipt spec (no implementation in v0.2) |
| [VISION_v2.md](./docs/VISION_v2.md) | Vision and scope: verifiable off-chain compute, anchored on-chain |
| [tokenomics.md](./docs/tokenomics.md) | v1 vs v2+ economics |
| [CONTRIBUTION_TIERS.md](./docs/CONTRIBUTION_TIERS.md) | Tier 0/1/2 change rules |
| [RFC_PROCESS.md](./docs/RFC_PROCESS.md) | How to propose changes to locked surfaces |

For everything else, start at [docs/INDEX.md](./docs/INDEX.md). It carries the
authority map — the one document that decides each subject — and marks which
parts of `docs/` describe the running system. Much of that directory predates
the current protocol; the index says which parts, so read it before trusting
anything not listed above.

---

## Contributing

- **PRs target the `dev` branch.** `main` is reserved for audited milestones.
- **Tier labels:** Changes to locked surfaces (block format, RPC, P2P, storage) require an RFC and version bump. See [CONTRIBUTION_TIERS.md](./docs/CONTRIBUTION_TIERS.md) and [PROTOCOL_LOCK_v0.2.md](./docs/specs/PROTOCOL_LOCK_v0.2.md).
- **Good first issues:** GitHub Issues with labels `tier-2` or `good-first-issue`.

See [CONTRIBUTING.md](./CONTRIBUTING.md).

---

## Roadmap

| Version | Milestone | Scope |
|---------|-----------|-------|
| **v0.2** | Devnet stable | Multi-node devnet, single producer, block sync. **SUPERSEDED by v0.3.** |
| **v0.3** | Receipt anchoring devnet | RFC 0002 implemented: typed transaction payloads, `AnchorReceipt` consensus rules, receipts column family, protocol string bump. Network-incompatible with v0.2; fresh genesis. **SUPERSEDED by v0.4** (see [PROTOCOL_LOCK_v0.3.md](./docs/specs/PROTOCOL_LOCK_v0.3.md)). |
| **v0.4** | Compute task commitment devnet | RFC 0005 implemented: `ComputeTask` payload, `task_id`, rules (k)–(s), tasks column family (schema 3), receipts bound to committed tasks, rpc_v0.3, reference worker and conformance suite off-chain. Fresh genesis. **SUPERSEDED by v0.5** (see [PROTOCOL_LOCK_v0.4.md](./docs/specs/PROTOCOL_LOCK_v0.4.md)). |
| **v0.5** | Chain identity and authenticated blocks devnet | RFC 0006 and RFC 0007 implemented: genesis file and `chain_id`, network-bound transaction signatures, signed blocks, state commitment, strict Ed25519, transaction location index (schema 5), rpc_v0.4. Fresh genesis. **FROZEN** (see [PROTOCOL_LOCK_v0.5.md](./docs/specs/PROTOCOL_LOCK_v0.5.md)). |
| **MVP v0.1** | First product (frozen scope) | One client (Kaayu), one workload (CV text → JSON profile), one Mbongo-operated CPU worker on llama.cpp with a pinned open model, data off-chain on the PUBLIC profile, anchored receipt verified by the client. No protocol change. See [docs/product/MVP_v0.1.md](./docs/product/MVP_v0.1.md). **RELEASED** as `mvp-v0.1.0` (controlled launch; see [MVP_v0.1.0_RELEASE.md](./docs/product/MVP_v0.1.0_RELEASE.md)); **superseded, do not deploy it**: build from a verified `dev` commit as [PRIVATE_NETWORK_DEPLOYMENT.md](./docs/runbooks/PRIVATE_NETWORK_DEPLOYMENT.md) describes, until the next release; next: observation only ([POST_MVP_KAAYU_OBSERVATION.md](./docs/product/POST_MVP_KAAYU_OBSERVATION.md)). |
| **Private alpha** | Compute on a private network | Running since 2026-12-15 on three machines, with a producer run by one operator. Since 2026-12-17: an isolated Linux provider with a real model (Qwen3-4B, CPU), accepted accounts with limits, signed declarations, an operator's console, and [Mbongo Chat](./mbongo-chat/README.md) for invited people, with several providers, fallback and a verified receipt for each answer. Synthetic, non-sensitive text only. Protocol unchanged. **Next: a first external provider** ([what it takes](./docs/integration/FIRST_EXTERNAL_PROVIDER.md)), then GPU and streaming, each with its own decision. No public access, no payment. |
| **After v0.5** | Compute verification expansion | Receipt RPC activation, challenge mechanism, PoS minimal, SDK release. |
| **v1.0** | Verified inference primitive | Receipt verification live. No on-chain AI execution. |
| **v2+** | Optional PoUW | On-chain execution as opt-in extension. PoUW, TEE, ZK-ML are **future** — not current. |

---

## License

Apache License 2.0 — see [LICENSE](./LICENSE).
