#!/usr/bin/env bash
# Private network, producer machine. Run in a directory that holds genesis.json, authority.key, producer.pem/.key
# and each follower's <name>.pem. Writes followers.pem and listener.json, then starts the node.
# usage: producer.sh <mbongo-node> <listen-ip> <forward-port> <follower-name>... [-- extra node flags]
set -euo pipefail
bin=$1; ip=$2; port=$3; shift 3; names=(); while [ $# -gt 0 ] && [ "$1" != "--" ]; do names+=("$1"); shift; done; [ "${1:-}" = "--" ] && shift
[ ${#names[@]} -ge 1 ] || { echo "at least one follower"; exit 2; }
: > followers.pem; entries=()
for n in "${names[@]}"; do
  cat "$n.pem" >> followers.pem
  entries+=("    { \"name\": \"$n\", \"certificate_sha256\": \"$(openssl x509 -in "$n.pem" -outform DER | sha256sum | cut -d' ' -f1)\" }")
done
{ printf '{\n  "schema": "mbongo-forward-listener-v1",\n  "listen": "%s:%s",\n  "certificate": "producer.pem",\n  "key": "producer.key",\n  "client_anchors": "followers.pem",\n  "followers": [\n' "$ip" "$port"
  (IFS=$'\n'; echo "${entries[*]}" | sed '$!s/$/,/'); printf '  ]\n}\n'; } > listener.json
chmod 600 authority.key producer.key
echo "listener.json for ${#names[@]} followers; chain_id expected $(cat chain-id.txt 2>/dev/null || echo '?')"
exec "$bin" --genesis genesis.json --producer --producer-key-file authority.key \
  --forward-listener listener.json --block-time 5 --data-dir producer-data --no-mdns "$@"
