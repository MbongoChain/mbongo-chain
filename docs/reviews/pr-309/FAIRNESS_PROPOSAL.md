# Proposal: Keep Room for Known Followers on the Forward Listener

| | |
|---|---|
| **Status** | **SUPERSEDED** on 2026-12-11 by `docs/architecture/S3_FORWARD_LISTENER_ADMISSION_PROPOSAL.md`, after research on how other systems do it. Kept as it was |
| **Answers** | SEC-01 of the review of PR #309 |
| **Changes** | How the listener shares its limits. Not their totals, not TLS, not authorization, no file format |

## 1. The problem

The listener has 128 connections, and allows 48 to each source. Three hostile sources can hold them all with
idle connections. Four can spend the common rate of new connections. Measured: with three, 8 of 42
transactions passed; with six, none. Blocks were not affected.

Today's answer is the firewall: let in the followers only. It is enough as long as no allowed machine is
hostile.

## 2. Options

| | What | For | Against |
|---|---|---|---|
| A | Keep it as it is, with the firewall | Nothing to build. Fits a private network of a few known nodes | Three compromised allowed machines stop forwarding |
| B | Raise the limits | Trivial | **Refused by the maintainer, rightly:** the attacker adds sources, and the producer holds more |
| C | **A reserve for known sources** | Same totals. A follower that has worked before keeps working, whatever the number of hostile sources | A follower's *first* connection, and each after a producer restart, still competes with strangers |
| D | When full, close the oldest unauthenticated connection of the source that has the most | Helps the first connection too | Does nothing for the rate of new connections. A patient attacker with many sources wins |
| E | Addresses of the followers in `listener.json` | Strangers cost almost nothing | Changes a file format. Repeats the firewall, and breaks when an address changes |

## 3. Recommendation: C

- The 128 connections become **64 for anyone and 64 for known sources.** So does the rate: 128 per second each.
- A source becomes known when a **listed** certificate completes a request from it, and stays so for 10
  minutes after the last one. At most 64 are remembered, the oldest out first.
- A known source uses the reserve first, then the common part. A stranger never uses the reserve.
- Limits per source and per follower stay as they are. Withdrawing a follower does not end its source's place
  in the reserve, but does end everything the place is good for, since the list still decides.

**What stays bounded:** 128 connections, the memory for them, and the CPU for handshakes. No limit is raised.

**What it does not solve,** and the runbook would say:

1. a first connection during an attack, for example after the producer restarts;
2. a hostile machine behind the same address as a follower, or in its IPv6 /64 network;
3. a hostile **listed** follower, which its own limit of 40 already holds.

**Size:** about 80 lines in `forward_listener.rs`, with no new dependency.

**Tests it would need:** a known follower forwards 20 of 20 with six hostile sources; a stranger cannot become
known; the table stays at its bound; totals are never exceeded; the isolated test of SEC-01 turns from a
measurement into a requirement.

## 4. Decision needed

| Choice | Consequence |
|---|---|
| **C before #309 merges** | The candidate changes, and the review package with it |
| **C in a pull request of its own, before S4** (recommended) | #309 is reviewed as it is, with a limit that is known and measured. Until then the firewall is the protection |
| A | The limit stays, and the release notes say so |
