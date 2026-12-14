#!/usr/bin/env bash
# Private network, producer: let in, on the forward port, the followers' addresses and nothing else (runbook section 3).
# P2P is let in from the network's nodes only. Other inbound traffic is not touched by this table.
# usage: sudo firewall.sh <forward-port> <p2p-port> <follower-ip>...
set -euo pipefail
fwd=$1; p2p=$2; shift 2; [ $# -ge 1 ] || { echo "at least one follower address"; exit 2; }
ips=$(printf '%s, ' "$@"); ips=${ips%, }
nft -f - <<NFT
table inet mbongo_s4
delete table inet mbongo_s4
table inet mbongo_s4 {
  set followers { type ipv4_addr; elements = { $ips } }
  chain input {
    type filter hook input priority 0; policy accept;
    tcp dport $fwd ip saddr @followers accept
    tcp dport $fwd drop
    tcp dport $p2p ip saddr @followers accept
    tcp dport $p2p iifname "lo" accept
    tcp dport $p2p drop
  }
}
NFT
nft list table inet mbongo_s4
