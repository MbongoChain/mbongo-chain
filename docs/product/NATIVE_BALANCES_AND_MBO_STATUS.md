# Native balances today, and MBO economics tomorrow

| | |
|---|---|
| **Status** | **INFORMATIVE.** It separates what the code does from what is only proposed. It decides nothing and adds no rule |
| **Date** | 2026-12-16, against `dev` `7eedaab3` |
| **Defers to** | [`RFC 0006`](../rfcs/0006-chain-identity-authenticated-blocks.md) §6 for transfers, [`MVP_v0.2_NETWORK_READINESS.md`](MVP_v0.2_NETWORK_READINESS.md) §6.1 for units, [`RFC 0004`](../rfcs/0004-mbo-monetary-decision-framework.md) §12 and §13 for monetary policy. Where this page disagrees with one of them, that document wins |

## 1. Implemented: native balances and transfers

| Capability | What it does | Where |
|---|---|---|
| Balance | One whole number per account (`u128`), in *test units*. No decimals are defined | `crates/mbongo-core/src/account.rs` |
| Creation | Only the genesis file creates balances. No block changes the total | `crates/mbongo-core/src/genesis.rs`, RFC 0006 §6, I1 |
| Transfer | Moves an amount from the signer to another account, which is created if it does not exist | `crates/mbongo-node/src/backend.rs`, RFC 0006 §6 |
| Replay protection | Each transaction carries its sender's next nonce, and is signed for one network only | RFC 0006 §2 and §6 |
| Reading | `GET /accounts/{address}` gives a node's view of the balance and the nonce | `crates/mbongo-api/src/rest.rs` |

On the first private network these are **test balances**, with no value. The same transfer rules apply to every account.

## 2. Not implemented

| Subject | State today |
|---|---|
| Issuance, supply cap, burn | None. No decision is made (RFC 0004 §12) |
| Transaction fees | None. A transaction costs its sender nothing |
| Staking | None. **A `Stake` transaction type exists, but it only moves balance like a transfer.** It records no stake, lock or reward |
| Block or compute rewards | None. The producer and compute providers receive nothing |
| Payment for compute | None. Compute tasks and receipts carry amount 0, and no balance moves for the work |
| Denomination and distribution | Undecided. The allocations of a test genesis are fixtures, not a distribution |
| Wallet, keystore, faucet | Deferred on 2026-12-11, until a post-quantum architecture is approved |

Documents on tokenomics, staking, fees or distribution elsewhere in `docs/` are historical and were never adopted.

## 3. What each would need

Monetary policy goes through the gates of RFC 0004. Any change to what a block does to balances needs an accepted RFC.
Until then, do not describe MBO as a means of payment, a reward or an investment.
