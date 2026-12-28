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

On Unix, a node refuses a key file that others can read. **On Windows it does not check,** and cannot
without a new dependency: Rust's standard library reads no Windows access list. On both, nothing checks
who can **write** `listener.json` or the certificates, and whoever can write them decides who may forward.

### 2.1 Windows: permissions are the operator's

Run the node under its own account, not an administrator's. Keep the `.key` files, the configuration files
and `listener.json` in one directory of their own. Put the files in first: afterwards only an administrator can
write there. Then, in PowerShell, with the node's account in place of `<account>`:

```powershell
icacls C:\mbongo\forward /inheritance:r /grant:r "<account>:(OI)(CI)(R)" "*S-1-5-32-544:(OI)(CI)(F)"
```

This removes what the directory inherited, lets the node's account read, and lets the Administrators group,
named by its SID so that the command works in any language, change the files. Then check, file by file, that
no one else is left:

```powershell
Get-ChildItem C:\mbongo\forward | ForEach-Object { $_.Name; (Get-Acl $_.FullName).Access |
  Format-Table IdentityReference, FileSystemRights, AccessControlType, IsInherited -AutoSize }
```

Expect the node's account with `Read`, administrators, and `SYSTEM` at most. Any other entry, such as
`Users` or `Everyone`, is a key others can read, or a list others can change. Check again after every
copy or restore: a file copied in takes the permissions of where it lands. The node checks none of this.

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

**Network: required.** Let the followers' addresses reach the producer's forward port, and no others.
The node does not check this. Without it, hostile sources can fill the places kept for connections that
have not yet authenticated, and a follower that must connect then is refused (section 8).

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

**It takes effect with no restart.** The producer reads the list every 250 ms, in one task. What follows
counts from the read that sees the change:

| Moment | Effect |
|---|---|
| A new connection | Refused, `not_authorized` |
| A request whose body is still arriving | Refused, `not_authorized`, when it is complete: each request is checked then |
| A request checked, and still waiting for the producer's admission | Stopped, and refused, `not_authorized`. Nothing of it was admitted |
| A request the producer has admitted | Answered as it went. Withdrawing a node does not undo what it sent |
| An open connection | Closed within 250 ms, whatever its answers are doing. An answer it could not finish sending leaves the follower with `outcome_unknown` |

An expired certificate, or a list not read for 1 s, has the same effect, seen within 250 ms by each open
connection.

**Four moments, and what bounds each:**

1. **You replace the file.** Your filesystem decides when the new contents are visible.
2. **The producer reads it,** within 250 ms of that and the time the read takes. If a read stalls, for a
   slow disk for instance, no follower is accepted once 1 s has passed since the last completed read.
3. **Admission.** A withdrawn follower can have a transaction admitted only if its admission ended before
   that read: nothing waiting at that moment is admitted.
4. **Its connections are released,** 250 ms at most after the producer saw the change, plus scheduling.

So with a working disk, a withdrawal is complete about half a second after the file is visible. **The node
does not enforce 1 s from your write in every case:** with a stalled disk, up to 1 s without a read, then
250 ms to see it and 250 ms to close, so about 1.5 s. The operating system's scheduling adds to every figure.
Measured on isolated networks, with and without load, in pull requests #316 and later.

This bound rests on one property of the producer: its admission can only pause while it waits for its
locks, and does the rest at once. Stopping it while it waits therefore admits nothing. A change to admission
that pauses after taking its locks would void it.

Two changes within 250 ms can be seen as one: a follower removed and listed again in that time may never
be refused. No TLS session is ever resumed. While the file cannot be read or is not valid, or is larger
than 1 MiB, no follower is accepted, so write the new one aside and move it.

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

The certificate is judged in full in each handshake, and its dates again at each request, by the
producer's clock. One that expires while a connection is open is refused at its next request.

Clocks matter: a machine whose clock is wrong can refuse a good certificate.

## 8. Limits

| Limit | Value |
|---|---|
| Connections before authorization, in all | 48 |
| Of those, from one source: an IPv4 address, or an IPv6 /64 network | 4 |
| Connections of listed followers, in all | 80 |
| Of those, with one certificate | 8. A follower uses about 4: 2 requests at once, and 2 kept idle |
| In all | 128, the two budgets never lent to each other |
| New connections | 64 per second from one source after a burst of 128; 256 in all after a burst of 512 |
| First byte of the handshake / its end | 1 s / 3 s, from the connection. A refused connection is closed within the same 3 s |
| Request and answer | 15 s. Past that the connection is dropped with no answer: `outcome_unknown` |
| Sending an answer | A write that makes no progress for 5 s, because the follower does not read, ends the connection |
| Idle connection | 60 s (the follower closes its own after 30 s) |
| Connection age | 10 minutes, then the next answer says it ends. In no case more than 10 minutes and 20 s |
| After a withdrawal, an expiry or a stale list | 250 ms |
| The list file | 1 MiB, read every 250 ms; not trusted after 1 s without a read |
| Request size | 64 KiB, about three times the largest transaction |

They are constants, set for a few followers. A connection refused before its handshake is closed unread,
so the follower reports `not_delivered`. **A follower that is already connected does not compete for the
first budget.** One that must connect while it is full is refused: hostile sources that the firewall lets
through can keep a follower from coming back after a restart, or from starting. **Followers behind one
source share its 4 places,** and on IPv6 so do all the machines of one /64 network. The firewall
allow-list is required. Block production and the ordinary RPC are not behind the listener.

The log shows each kind of refusal at most once every 10 seconds, with a count of those not shown.
