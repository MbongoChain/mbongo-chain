#!/usr/bin/env bash
# Private network, follower machine. Run in a directory that holds genesis.json, producer.pem, <name>.pem/.key.
# usage: follower.sh <mbongo-node> <name> <producer-url> <producer-p2p-multiaddr> [-- extra node flags]
#   e.g. follower.sh ./mbongo-node follower-a https://10.0.0.1:9955 /ip4/10.0.0.1/tcp/30333
set -euo pipefail
bin=$1; name=$2; url=$3; boot=$4; shift 4; [ "${1:-}" = "--" ] && shift
printf '{\n  "schema": "mbongo-producer-endpoint-v1",\n  "url": "%s",\n  "trust_anchors": "producer.pem",\n  "certificate": "%s.pem",\n  "key": "%s.key"\n}\n' "$url" "$name" "$name" > endpoint.json
chmod 600 "$name.key"
exec "$bin" --genesis genesis.json --bootnodes "$boot" --producer-endpoint endpoint.json \
  --data-dir "$name-data" --no-mdns "$@"
