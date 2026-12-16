# Node operator

For someone who runs a node of a private network **with the agreement of its operator**. Joining needs values that are
not public: ask the operator for them. There is no public network to join.

> Followers have run on Ubuntu 24.04 (under WSL2) and on native Windows 11. A follower on a plain Linux server has not been
> tried. The producer of the project's private network runs on Ubuntu 24.04.

## On your own

Anyone can run the dev network: [quickstart, step 2](QUICKSTART.md).

## Joining a private network as a follower

| From the operator, by a channel you trust | You send back |
|---|---|
| The genesis file, its SHA-256 and the chain id | Your node's certificate and its fingerprint. Never the key |
| The exact commit to build, or the programs and their SHA-256 | Your outgoing IP address, for the firewall |
| The producer's address and its certificate fingerprint | Your node's `/status` once it runs |

Then follow the [operator guide](../runbooks/OPERATOR_GUIDE.md), in this order:

1. **Build** the stated commit (section 2).
2. **Protect the files** (section 3.5 on Windows): an account of its own, not an administrator's, and only it can read the
   key.
3. **Make your certificate** and the endpoint file ([forwarding](../runbooks/AUTHENTICATED_FORWARDING.md)). Files named in
   `endpoint.json` must sit beside it.
4. **Start:**

   ```bash
   mbongo-node --genesis genesis.json --bootnodes <given by the operator> --producer-endpoint endpoint.json \
     --data-dir data --no-mdns
   ```

5. **Check** that the printed chain id is the expected one, then `http://127.0.0.1:8080/status`: `"ready":true` and
   `"accepts_transactions":true`.

## Rules

- Keep RPC and REST on loopback. Open no inbound port unless the operator asks.
- A computer that sleeps stops its node. It catches up when it wakes, if the node is started again.
- The network's authority key belongs on one machine, the producer's. A follower never needs it.
- Test balances only.

Bringing up a whole network: [deployment runbook](../runbooks/PRIVATE_NETWORK_DEPLOYMENT.md).
