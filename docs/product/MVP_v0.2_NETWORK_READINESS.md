# MVP v0.2 — End-to-End Functional Private Network

**Status:** Planning structure approved (2026-11-05). It authorizes no implementation: each stage has its own gate.
**Created:** 2026-11-05
**Authority it holds:** what MVP v0.2 delivers, and its gates.
**Authority it does not hold:** every normative document keeps its authority. Protocol
facts stay in the protocol lock and the RFCs. See [`INDEX.md`](../INDEX.md).
**Progress and decisions:** the master EPIC, #209.
**Scope change:** on 2026-12-11 the wallet, the keystore and the faucet were deferred. AC2 and
AC3 are deferred and **not met**, and AC4 was revised (section 6.0).
**History:** [`DEVELOPMENT_HISTORY.md`](../DEVELOPMENT_HISTORY.md).

"MVP v0.2" is a **product** version. It is not protocol v0.2, nor the
`v0.2-devnet-stable` tag. This MVP needs protocol v0.5.

## 1. Objective

One private network on which a test transaction sent to any node reaches the producer and
is included everywhere, and on which someone other than its authors can run a generic
compute job and verify the result independently.

Until 2026-12-11 the objective also had that person hold and send test MBO from their own
wallet. That part is deferred (section 6.0). Test transactions use the existing development
identities, whose keys are public.

The compute layer is ahead of the chain beneath it. MVP v0.2 closes that gap and
nothing else.

| User | Can do |
|---|---|
| Network operator | Define a genesis, start authenticated nodes, reset and recover |
| Test operator | Send a test transaction from a development identity through any node, verify it and the balances |
| Wallet user | **Deferred** (2026-12-11): create a key, get test MBO, send it, verify a balance |
| Compute client | Pay nothing, submit a generic job, verify a T1 receipt |
| Provider | Run the existing contained service against this network |

## 2. Functional scope

| Stage | Delivers | Depends on |
|---|---|---|
| **S0** (#204) | Native balance conservation, with invariant tests. Details stay in private security tracking | Prepared now. Merges under RFC 0006, once accepted |
| **S1** (#205) | RFC 0006 and its implementation: `chain_id`, configurable genesis, signed blocks, state commitment | RFC accepted, S0 merged |
| **S2** (#206) | Test MBO through genesis: delivered by S1. **Wallet CLI, keystore and faucet: deferred** (2026-12-11). SDK transfers: not started, and needed by no criterion in force | The deferred part waits for an approved post-quantum architecture (section 8.1) |
| **S3** (#207) | Transaction forwarding to the producer, mempool and peer limits, sync recovery, release binaries, operator guide | S0 merged. Preparation can start earlier. Blocks signed by S1 for its final tests |
| **S4** (#208) | End-to-end acceptance and release, against the criteria in force | S1, S3 |

```text
RFC 0006 accepted ──> S0 merged ──> S1 implemented ──┐
                         └─────────────> S3 ─────────┴──> S4

S2, wallet, keystore and faucet: deferred, after an approved post-quantum architecture
```

## 3. Reusable components

| Component | State | Use |
|---|---|---|
| Node, storage, sync, block notify | Tested on protocol v0.4 | Extended by S1 |
| `@mbongo/sdk` 0.2.0 | Published | Gains signing and transfers |
| `provider_service`, `job_client`, `mbongo-runner:v1` | Tested, CI | Unchanged in role |
| Containment, network denial, TLS transport | Tested on Linux | Unchanged |
| `compute-conformance-v1` | 38 of 38 on the provider service | Regression |
| Docker devnet | Tested, CI | Base of S4 |
| `mbongo-explorer` | Blocks only, no tests | Optional |

## 4. Dependencies and blockers

- RFC 0006, under review in [PR #211](https://github.com/MbongoChain/mbongo-chain/pull/211), must be accepted before any protected
  protocol work. The process requires a 7-day cooling period and a
  written adversarial review, with no bypass.
- #103: one maintainer, so RFCs follow the sole-maintainer path.
- #146 and PR #147: sync can stall after a failed request. Part of S3.
- S0 changes a protected state transition, so it merges only under an accepted RFC.
  There is no emergency exception.

## 5. Security assumptions

- **Private network:** known operators. No public endpoint and no value at risk.
- **One authority** in this MVP. If it stops, the chain stops.
- **Test keys and test MBO only.** The development identities are public keys: anyone can sign
  for them. This MVP delivers no wallet and no key storage, and claims no custody of MBO.
- **Signature checks are unchanged and mandatory.** Every transaction, receipt and block is
  verified as RFC 0006 requires. Ed25519 serves this controlled test network. It is not
  presented as the final cryptographic architecture (#248).
- **A client trusts its node** about inclusion.
- **Evidence stops at T1.** Provider honesty is not verified.
- **Unchanged limits:** no isolation on Windows, no complete network or IPC isolation,
  no protection from a compromised provider service.

## 6. Acceptance criteria

All from a clean setup, on a multi-node private devnet, with synthetic fixtures.

| # | Criterion |
|---|---|
| AC1 | A network starts from a genesis file, with its own `chain_id` |
| AC2 | **DEFERRED, NOT MET** (2026-12-11). Two wallets are created, with keys encrypted at rest |
| AC3 | **DEFERRED, NOT MET** (2026-12-11). A wallet gets test MBO from the faucet, within its limit |
| AC4 | **Revised** (2026-12-11). A transfer signed with an existing development identity and submitted to a follower reaches the producer and is included. On a follower with no route to the producer, the same submission fails explicitly and is not retained |
| AC5 | Inclusion is in a block signed by the authority, and is verified on every node |
| AC6 | Balances and the transaction are verified independently, and total supply is unchanged |
| AC7 | A forged block, and a transaction signed for another network, are refused |
| AC8 | A generic job runs on the contained provider, paid by nobody, and reaches an independently verified T1 receipt |
| AC9 | Node, provider and follower restarts recover, with state agreeing on all nodes |
| AC10 | A clean devnet comes up from published artifacts, following the guide alone |
| AC11 | All existing conformance, containment, transport and replay checks pass |

### 6.0 Criteria changed on 2026-12-11

**In force for the release:** AC1 and AC4 to AC11, nine criteria. **Deferred:** AC2 and AC3.

| # | Text until 2026-12-11 | Now |
|---|---|---|
| AC2 | Two wallets are created, with keys encrypted at rest | Deferred. Not met, not waived, and not to be reported as passed |
| AC3 | A wallet gets test MBO from the faucet, within its limit | Deferred, on the same terms |
| AC4 | It transfers test MBO to the other wallet, through a follower | Revised: an existing development identity signs, and no wallet is needed. The submission still goes through a follower |

- **What AC4 no longer shows:** that a person can create, protect and use their own key. Nothing
  in this MVP shows that.
- **What is not relaxed:** AC5 to AC7 still require authenticated blocks, independent
  verification, an unchanged total supply, and the refusal of forged blocks and of
  transactions signed for another network.
- A release statement names AC2 and AC3 as deferred, and says that the network has no wallet.

### 6.1 Monetary conventions

MVP v0.2 adopts no monetary policy. RFC 0003 and RFC 0004 stay non-normative research.

- **Exact integer test units.** Every amount is the integer the runtime stores as a
  `u128` balance. The wallet, the SDK, the faucet, RPC and the documentation show and
  accept that integer as it is, with no decimal point and no conversion, implicit or
  explicit. The unit is called a *test unit*.
- **Temporary.** This is a test-network convention. It is not a mainnet denomination, and
  it fixes no number of decimal places: that decision stays open (RFC 0004 §13.6).
- **Test genesis allocations are fixtures,** not a distribution. They do not reuse the
  historical figures (31,536,000, or the 40/20/15/10/10/5 split), so that they cannot be
  read as them.
- **No supply mechanics:** no issuance, burn, treasury, staking, rewards or fees. Under
  RFC 0006, if accepted, only genesis creates balances.

### 6.2 AC6: total-supply conservation

AC6 is proven over the complete chain state, never over a list of known addresses.

**Expected value.** `S_genesis`, the exact integer sum of the allocations in the genesis
file whose `chain_id` the network reports.

**Procedure,** after the last block of the S4 run:

1. Stop each node, or take a consistent copy of its directory. Every node must report the
   same tip height `H` and tip hash.
2. On each copy, a read-only tool iterates the **whole** `accounts` column family, and
   reports the number of accounts `N` and their balance sum `S`. It writes nothing. The
   `Storage` trait has no iteration, so the tool reads the column family directly, and no
   locked surface changes.
3. Separately, rebuild the complete account state from genesis: start from the genesis
   allocations, read every block from 1 to `H` in order, and apply every transaction in it,
   with an implementation other than the node's `apply_block`. Every supported
   transaction type is handled:
   - `Transfer` and `Stake` follow RFC 0006 §6. `Stake` moves balance exactly as a
     transfer does, because there is no staking state;
   - `ComputeTask` and `AnchorReceipt` move no balance;
   - every applied transaction advances its sender's nonce (invariant I2), and a skipped
     stored `Transfer` or `Stake` changes nothing;
   - a transaction type the rebuild does not recognise fails the test.

   Blocks are read through the existing `get_block_by_height`, which returns every
   transaction in full, or from the copy's own block column family: no new RPC method and
   no new consensus rule. State the number of blocks and transactions read before
   comparing.

The account state is the whole of the state that holds balances. Tasks and receipts hold
none: their agreement across nodes is checked by `state_root`, not by this test.

**Pass, only if all of these hold:**

- `S = S_genesis` exactly, on every node.
- Each node's account map equals the re-derived map, key for key: the same addresses,
  balances and nonces.
- `N` equals the size of the re-derived map: the allocation addresses plus every receiver of
  an applied transfer. No other account exists.
- The stated counts hold: `H` blocks after genesis, and every included transaction read.
- Every node agrees on the tip hash and, under RFC 0006, on `state_root`.

A count of zero, a count different from the one stated, or a node not fully iterated is a
failure, not a pass.

**Evidence:** the genesis file digest and `chain_id`, `H` and the tip hash, `N`,
`S_genesis` and each node's `S`, the tool's commit SHA, and the transcript. The tool is
built in S4 (#208). It needs no protocol change and no new RPC method.

## 7. Release evidence

Per [`ENGINEERING_EVIDENCE.md`](../ENGINEERING_EVIDENCE.md): CI bound to the exact SHA, PR
and push CI reported separately, skipped jobs named, committed identity proven from Git
objects, cardinality stated before comparing. Plus a transcript of AC1 and AC4 to AC10 from
a clean machine, artifact hashes, the protocol lock for v0.5, and stated limits. The stated
limits list AC2 and AC3 as deferred.

## 8. Exclusions

Public deployment, token launch, economically valuable MBO, provider settlement, staking,
slashing, validator elections, GPU work, customer workload optimization, a general-purpose
VM, transaction gossip unless S3 proves it necessary, and paid P3-D deployment.
Also excluded, by decision of 2026-11-07: monetary issuance, burn, treasury, rewards and
fees.

### 8.1 Deferred on 2026-12-11

The wallet, the `mbongo-keystore:v1` format
([design](../architecture/WALLET_KEYSTORE_V1.md), still proposed) and the faucet are deferred,
not cancelled. Implementing any of them needs, first, a post-quantum cryptographic
architecture approved by the maintainer. The research is #248, and it approves nothing yet.

This MVP therefore claims no production-ready custody of MBO, no public monetary network and
no post-quantum protection.

### 8.2 Post-MVP workstream, proposed

`POST_QUANTUM_CRYPTOGRAPHIC_ARCHITECTURE`: **proposed, not started.** It prepares the decision that
section 8.1 waits for. It starts after this MVP, when the maintainer says so. It is not a stage of
the MVP, changes none of its criteria, and runs no implementation beside it. Research stays in #248.

Initial scope:

1. Inventory of every cryptographic dependency, of the chain, the transport, compute and the SDK.
2. Quantum threat model, including data recorded now and read later.
3. Architecture for cryptographic agility.
4. NIST post-quantum standards: final, pending, and their transition timeline.
5. Classical, hybrid and post-quantum architectures compared.
6. Maturity of Rust implementations, with their dependencies and advisories.
7. Measured sizes of signatures and public keys.
8. Verification throughput and resource use, measured.
9. Overhead for transactions, blocks and the network.
10. Compatibility with consensus.
11. Migration of wallets and keys.
12. Authentication of compute tasks and receipts.
13. Governance of the protocol upgrade.
14. Requirements for an independent security review.

Its result is a proposal. The final cryptographic architecture needs the maintainer's explicit
approval, and any change to a locked surface needs an accepted RFC.

## 9. Approval gates

| Gate | Decision | Who |
|---|---|---|
| G0 | Approve this specification and the planning structure | Maintainer |
| G1 | RFC 0006: `READY_FOR_REVIEW`, then acceptance after cooling and adversarial review | Maintainer, under the process |
| G2 | S0: the prepared correction, reviewed privately, merged under the accepted RFC | Maintainer |
| G3 | S1 implementation merged | Maintainer |
| G4 | S3 with its own approval (S2 left this gate on 2026-12-11, section 8.1), protocol lock v0.5 and `rpc_v0.4` cut once S3 reconnection and the `submit_transaction` failure rule are in | Maintainer |
| G5 | S4 evidence accepted for every criterion in force, with AC2 and AC3 stated as deferred, MVP v0.2 released | Maintainer |

## 10. Implementation PR requirements

Every implementation PR states: its specification and issue, scope and exclusions, tests
and evidence, protected-surface changes, known limitations, and required approvals.
It uses `Refs #N` unless closing that issue is the intent.

Every architecture proposal from 2026-12-11 on also carries the cryptographic agility statement of
[`RFC_PROCESS.md`](../RFC_PROCESS.md#cryptographic-agility-statement).

## 11. Decision log

Append only. Never rewrite an entry: a change of mind is a new entry.

| Date | Decision | Source |
|---|---|---|
| 2026-11-05 | Development is coordinated around one MVP v0.2 EPIC | Maintainer |
| 2026-11-05 | Order: S0, then S1 through its RFC, then S2 and S3 in parallel, then S4 | Maintainer |
| 2026-11-05 | Paid P3-D deployment is excluded from this MVP. Its plan stays approved in principle | Maintainer |
| 2026-11-05 | The monetary-conservation finding stays in private tracking | Maintainer |
| 2026-11-05 | G0: planning structure approved. RFC 0006 moves to its own PR | Maintainer |
| 2026-11-05 | Private vulnerability tracking approved. No emergency exception is claimed | Maintainer |
| 2026-11-05 | A protected state-transition change merges only after its governing RFC is accepted | Maintainer |
| 2026-11-05 | S3 D1: PR 1 may be implemented before S0 merges if no locked surface changes. Other S3 PRs need separate approval | Maintainer |
| 2026-11-05 | S3 D2: non-additive RPC behaviour goes into `rpc_v0.4`, planned with S1 | Maintainer |
| 2026-11-05 | S3 D3: the producer RPC stays private and firewalled, and `produce_block` is not exposed to ordinary clients | Maintainer |
| 2026-11-05 | S3 D4: a follower with no valid producer route fails explicitly, with no fallback | Maintainer |
| 2026-11-05 | S3 D5: configurable mempool limits accepted provisionally, pending resource and invariant tests | Maintainer |
| 2026-11-05 | The protocol v0.5 lock and `rpc_v0.4` belong at G4, after implementation and verification, not at G3 | Maintainer |
| 2026-11-07 | S2 amounts are exact integer test units, with no decimal conversion: a temporary test-network convention, not a mainnet denomination (§6.1) | Maintainer |
| 2026-11-07 | AC6 is proven by the total-supply conservation test of §6.2, over the complete chain state | Maintainer |
| 2026-11-07 | No monetary issuance, burn, treasury, staking, rewards or fees in MVP v0.2. RFC 0003 and RFC 0004 stay research | Maintainer |
| 2026-12-11 | The wallet, `mbongo-keystore:v1` and the faucet are deferred until a post-quantum cryptographic architecture is formally approved. This replaces the S2 wallet implementation proposed earlier the same day, of which nothing was built | Maintainer |
| 2026-12-11 | AC2 and AC3 are deferred and not met. AC4 is revised to use existing development identities, through a follower. S4 no longer depends on S2, and G4 no longer includes it | Maintainer |
| 2026-12-11 | The Ed25519 protocol stays in use for controlled test networks, with signature verification unchanged. It is not the final cryptographic architecture. No MBO custody and no public monetary network is claimed | Maintainer |
| 2026-12-11 | Every remaining MVP architecture proposal states its cryptographic dependencies and how they could be replaced. The MVP plan does not change, and no post-quantum implementation is authorized | Maintainer |
| 2026-12-11 | `POST_QUANTUM_CRYPTOGRAPHIC_ARCHITECTURE` is proposed as a post-MVP workstream (§8.2). It is not started, and its conclusions need explicit approval | Maintainer |
| 2026-12-11 | Forwarding between hosts uses mutual TLS on a separate listener of the producer, and decision D-2 is revised accordingly. Certificates are exchanged directly, for the private MVP network only ([`S3_AUTHENTICATED_FORWARDING_PROPOSAL.md`](../architecture/S3_AUTHENTICATED_FORWARDING_PROPOSAL.md) §8, §11) | Maintainer |
| 2026-12-11 | #306 and #307 were merged with no independent review. The authenticated forwarding implementation needs an independent, security-focused review before it merges | Maintainer |
| 2026-12-14 | An exception to that independent review is authorized, for the private experimental MVP only (GA-2026-12-14, [record](https://github.com/MbongoChain/mbongo-chain/pull/320#issuecomment-7688626188)). It is not a human security audit, and one stays required before any public or real-financial deployment. Entered here on 2027-01-01 | Maintainer |
| 2027-01-01 | S3 is approved in the scope that G4 needs, on `53e5c499` ([record](https://github.com/MbongoChain/mbongo-chain/issues/207#issuecomment-8275380057)). No exemption from AC4, AC9 or AC10: their evidence is due in S4, and #207 stays open | Maintainer |
| 2027-01-01 | G4: protocol v0.5 and `rpc_v0.4` are frozen, on `53e5c499` ([record](https://github.com/MbongoChain/mbongo-chain/pull/336#issuecomment-8275423434)). They took effect the same day, with the tag `v0.5-devnet-stable` on that commit. No deployment, and no migration of `mbongo-private-1`, is authorized | Maintainer |
