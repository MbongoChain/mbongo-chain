# First external provider

What it takes for someone else's Linux computer to answer requests of the private network.

| | |
|---|---|
| **Status** | **INFORMATIVE** (2026-12-17). **Nobody is admitted.** Admission is a decision of the network's operator, made for one named person at a time |
| **Tested so far** | The provider on Linux, by CI and under WSL2. The TLS link, by CI, between two networks of one machine, and step 7 over TLS on one computer, where a certificate of another authority was refused. **Never between two people's computers: the first admission is that test** |
| **Not here** | Addresses, keys and the network's files. The two sides exchange them directly |

## What both sides agree on first

- **Synthetic, non-sensitive text only.** The provider and the gateway's operator can read every conversation.
- **No payment, reward or token,** now or promised for later.
- Tasks and receipts are recorded on the private chain, with the provider's account and the hashes of inputs and answers. They cannot be erased.
- Either side can stop at any time, without a reason.

## The computer

| Need | Why |
|---|---|
| Ubuntu 24.04 on x86-64, with systemd, as root. A real or rented machine; WSL2 for a trial only | What was tested |
| **A machine for this purpose** | The installation closes every incoming port that is not listed, and creates four accounts |
| 4 cores, 12 GB of memory, 20 GB of disk | The model takes about 4 GB of memory, the node up to 4 GB |
| A fixed public address, and a firewall in front that can filter by source (a router or the host's panel) | The provider's own firewall filters ports, not sources |
| A clock kept by NTP | Signed requests last two minutes |

**Never the machine that produces the network's blocks.**

## Step by step

| # | Provider | Network's operator |
|---|---|---|
| 1 | Reads [what a provider does](COMPUTE_PROVIDER.md#serve-a-model-on-linux) and this page | Decides to admit this person. Sends the genesis file, its SHA-256, the chain id, and the commit to build |
| 2 | [Runs a follower node](NODE_OPERATOR.md#joining-a-private-network-as-a-follower). Sends its certificate, its fingerprint and the computer's outgoing address | Adds this one follower and this one address to the producer. Checks the node's height and hash against its own |
| 3 | Installs the provider, with `MBONGO_INBOUND_ALLOW=22,8443`. Sends `EXECUTOR=0x…`. Backs up its key, which never leaves the computer | Makes the account exist: `mvp_service fund-executor --to 0x…`, with units of the private network. They have no value |
| 4 | Puts [the TLS server in front](../runbooks/PROVIDER_TLS_REFERENCE_LINUX.md), on port 8443, with a certificate authority of its own. Opens 8443 to the gateway's address only, in the firewall in front. Sends the endpoint file and `provider-ca.pem` | Makes a new account for the gateway, for this provider alone. Sends its address |
| 5 | Accepts that account, and nobody else: `mbongo-provider.sh allow 0x… "Mbongo Chat" max_open_tasks=2 max_wall_ms=180000 max_memory_mib=256` | |
| 6 | `start`, then `calibrate`. Checks the console: isolation proven, node level, model serving | |
| 7 | | `node mbongo-chat/admin.mjs <directory> provider add <name> 0x… provider.json <key file>`. This verifies the declaration and runs three real jobs |
| 8 | | Gives this provider to one test person by name: `user add <person> --providers <name>`. Then to others, if step 9 passes |
| 9 | Both run the checks below, together | |

Each side compares fingerprints and addresses over a second channel, such as a call. A changed file in transit is the one thing nothing else here detects.

## Checks before anyone else uses it

| Check | Expected |
|---|---|
| A chat answer through this provider | Verified receipt, in a block both nodes hold with the same hash |
| A request from an account that is not listed | `CONSUMER_NOT_AUTHORIZED` |
| Port 8443 from an address that is not the gateway's, and ports 8760, 8770, 9944 and 8080 from anywhere | No connection |
| The provider stopped during an answer | Another provider answers, or a clear error. No unverified text is shown |
| `revoke`, then a request | Refused at once. `allow` again restores it |
| The provider's computer restarted | Everything comes back, and the isolation is proven again |

**If one fails, the provider is removed, and the cause is written down before another attempt.**

## Leaving

- **The operator:** `admin.mjs … provider remove <name>`, then takes the follower and its address off the producer.
- **The provider:** `mbongo-provider.sh uninstall`. Its key and state stay on its computer, and it deletes them when it wants to.
- If a key may have been seen by someone else, both do this at once. An executor key cannot be replaced: a new one is a new provider.

## Not settled

| Open point | Consequence |
|---|---|
| Producer's limits under hostile traffic ([operator guide](../runbooks/OPERATOR_GUIDE.md)) are not accepted for general use | Followers are added one by one, for known people |
| The provider's model, computer and isolation are its word | Only people the operator trusts. Measurements show speed and valid receipts, not honesty |
| No independent human audit of the isolation | No sensitive text |
