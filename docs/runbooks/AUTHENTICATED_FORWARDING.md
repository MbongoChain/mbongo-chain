# Runbook: Authenticated Forwarding Between Hosts

How a follower on one machine sends the transactions it is given to the producer on another, and
how to create, replace and withdraw the certificates that this needs.

| | |
|---|---|
| **For** | The private MVP network. Exchanging certificates by hand suits a few nodes whose operators know each other. It is not the trust architecture of a future public network |
| **Decided in** | [`S3_AUTHENTICATED_FORWARDING_PROPOSAL.md`](../architecture/S3_AUTHENTICATED_FORWARDING_PROPOSAL.md) |
| **Not tested on separate machines** | The tests run on one machine. Physical multi-host validation is a requirement of S4 |
| **Not quantum-resistant** | See section 10.1 of the proposal |

A node without these flags behaves as before. On one host, `--producer-rpc-url` remains, for
loopback only. **There is no way to forward across hosts without certificates.**

## 1. What each side does

```text
follower (--producer-endpoint) ══ TLS 1.3 ══> producer (--forward-listener)
```

The producer accepts a transaction only if **both** hold:

1. the follower proves, in the TLS handshake, a certificate that the producer trusts;
2. that certificate's SHA-256 is in the producer's list.

The follower sends it only if the producer proves a certificate that the follower trusts, for the
host name in the follower's file, and runs the same chain.

The keys are for this connection only. A key that is also the network's authority or the node's P2P
identity is refused at start. Nothing checks account keys, so **do not use one**.

## 2. Make the certificates

On each machine, once. `openssl` 1.1.1 or later. The private key never leaves the machine where it
was made.

**On the follower,** `follower.cnf`:

```ini
[req]
distinguished_name = name
x509_extensions = use
prompt = no
[name]
CN = follower-a
[use]
basicConstraints = critical,CA:FALSE
extendedKeyUsage = clientAuth
subjectAltName = DNS:follower-a
```

```bash
umask 077
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 365 \
  -config follower.cnf -keyout follower.key -out follower.pem
openssl x509 -in follower.pem -outform DER | sha256sum
```

**On the producer,** the same with `extendedKeyUsage = serverAuth`, and a `subjectAltName` that holds
the name or address the followers will use: `DNS:producer.internal` or `IP:10.0.0.1`.

Then exchange the two `.pem` files, and check the SHA-256 with the other operator **over another
channel**, such as a call. The security of the link rests on that check. A `.pem` file is public; a
`.key` file is not.

On Unix, a node refuses a key file that others can read. **On Windows it does not check:** restrict
the file yourself. On both, nothing checks who can **write** `listener.json`, and whoever can write it
decides who may forward. Keep it writable by the node's operator only.

## 3. Configure

Each file sits in the same directory as the certificates it names.

**Producer,** `listener.json`:

```json
{
  "schema": "mbongo-forward-listener-v1",
  "listen": "10.0.0.1:9955",
  "certificate": "producer.pem",
  "key": "producer.key",
  "client_anchors": "followers.pem",
  "followers": [
    { "name": "follower-a", "certificate_sha256": "<64 hex characters>" }
  ]
}
```

`followers.pem` holds the followers' certificates, one after the other. Start with
`--producer --forward-listener listener.json`.

**Follower,** `endpoint.json`:

```json
{
  "schema": "mbongo-producer-endpoint-v1",
  "url": "https://producer.internal:9955",
  "trust_anchors": "producer.pem",
  "certificate": "follower.pem",
  "key": "follower.key"
}
```

Start with `--producer-endpoint endpoint.json`.

Both nodes print the SHA-256 of their own certificate. Any error in a file stops the node before it
opens its data. Nothing is ignored and nothing falls back.

**Network:** let the followers' addresses reach the producer's forward port, and no others. The
listener has limits for strangers, and a firewall rule is still the better protection: a handshake
costs the producer some CPU before it knows who is there.

**The producer's ordinary RPC stays on loopback.** Outside `--dev`, a producer refuses another
`--rpc-host`.

## 4. What a client of the follower sees

In `error.data.kind`:

| Kind | Here it means | What to do |
|---|---|---|
| `not_authorized` | The producer knows the certificate and does not accept the node. **Not admitted** | The operators act, on the list or on the file that holds it: the producer also says this while it cannot read its list |
| `not_delivered` | No transaction was sent: no route, a refused or expired certificate, a wrong producer, a limit | Retry later. The follower's log names the TLS reason |
| `outcome_unknown` | Sent, and no answer. **It may be in the mempool or in a block** | Look for the transaction before anything else. Sending the same one again is safe: it has one hash and one nonce |

The other kinds are in section 3 of
[`S3_TRANSACTION_SERVICE_DESIGN.md`](../architecture/S3_TRANSACTION_SERVICE_DESIGN.md).

If a certificate expires, or the producer stops trusting it, while a follower runs, one transaction can
be reported as `outcome_unknown`, though it was not admitted. The next is `not_delivered`.

## 5. Withdraw a follower

Remove its line from `followers`, and replace the file in one step:

```bash
mv listener.json.new listener.json
```

**It takes effect at once, with no restart:**

| Moment | Effect |
|---|---|
| A new connection after the change | Refused, `not_authorized` |
| A connection that was open, whose request is not complete yet | Refused, `not_authorized`. The list is read again when the request is complete |
| A request that had passed that last check | Goes on to admission. This is a matter of milliseconds |
| A transaction the producer had admitted | Stays. Withdrawing a node does not undo what it sent |

A connection carries one request, and no TLS session is ever resumed, so nothing else of an earlier
authorization is left. While the file cannot be read or is not valid, no follower is accepted, so write
the new one aside and move it.

Then remove its certificate from `followers.pem`, at the next restart. Until then its handshake still
succeeds, and it is refused at the second step.

The last follower cannot be removed this way, because an empty list is an error. The effect is the
same until the next start, which then fails: remove `--forward-listener` instead.

**There is no revocation list (CRL) and no OCSP.** The list is the only mechanism.

## 6. Add or replace a certificate

**What needs a restart:** everything but `followers`. The node reads certificates, keys, anchors, the
address and the follower's whole file at start only.

**A follower's certificate:**

1. the follower makes a new certificate, with a new key;
2. the producer adds it to `followers.pem` and to the list under another name, and **restarts**;
3. the follower changes its file, and restarts;
4. the producer removes the old line.

**The producer's certificate:**

1. the producer makes a new certificate, and does not use it yet;
2. each follower adds it to the file that `trust_anchors` names, beside the old one, and restarts;
3. the producer changes its file, and restarts;
4. each follower removes the old one.

**A private authority avoids step 2's restart for followers.** Put its certificate in `client_anchors`,
and have it issue the followers' certificates. A new follower then needs only a line in the list. The
authority's key needs its own protection: whoever holds it can pass the handshake, though not the
list.

**A stolen key:** for a follower, section 5, at once. For the producer, replace its certificate and
remove the old one from every follower. Until that is done, whoever holds the key can pose as the
producer to them. It cannot forge a transaction or a block with it. **Expiry does not end this:** a
follower trusts whatever `trust_anchors` names, so the holder of that key can issue itself a new
certificate with a later date. Only removing the old certificate from each follower does.

## 7. Expiry

An expired certificate is refused by the other side, and by its own node at start. The node prints a
notice if its certificate ends within 30 days. **It does so at start only,** so put the date in a
calendar:

```bash
openssl x509 -in follower.pem -noout -enddate
```

The certificate is judged once for each connection, in the handshake. One that expires while a connection
is open can still carry that connection's one request, for 20 seconds at most.

Clocks matter: a machine whose clock is wrong can refuse a good certificate.

## 8. Limits

| Limit | Value |
|---|---|
| Connections to the listener, in all | 128 |
| From one source: an IPv4 address, or an IPv6 /64 network | 48 open, and 64 new per second after a burst of 128 |
| Of one follower | 40 |
| New connections in all | 256 per second after a burst of 512 |
| Handshake | 5 s |
| Request and answer | 15 s |
| Request size | 64 KiB, about three times the largest transaction |

They are constants, set for a few followers. A refused connection is closed before the handshake, so
the follower reports `not_delivered`. **Followers behind one source share its limits,** and on IPv6 so do
all the machines of one /64 network. Someone who controls three sources that the firewall lets through
can fill the listener, and stop forwarding for as long as they keep at it. Block production and the
ordinary RPC are not behind it.

The log shows each kind of refusal at most once every 10 seconds, with a count of those not shown.
