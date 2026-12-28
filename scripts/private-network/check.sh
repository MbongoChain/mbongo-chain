#!/usr/bin/env bash
# Deployment check (operator guide section 11), run from each machine named.
# usage: check.sh outsider <producer-ip> <forward-port>      # on a machine that is NOT a follower: must fail
#        check.sh follower <producer-ip> <forward-port> <follower-rest-url>   # on each follower: must connect
#        check.sh status <rest-url>...                       # height, peers, forwarding of each node
set -uo pipefail
case $1 in
  outsider) if nc -vz -w 3 "$2" "$3"; then echo "CHECK FAIL: an outsider reached the forward port"; exit 1; else echo "CHECK OK: the forward port is closed to this machine"; fi ;;
  follower) nc -vz -w 3 "$2" "$3" || { echo "CHECK FAIL: this follower cannot reach the forward port"; exit 1; }
            curl -fsS "$4/status" | tee /dev/stderr | grep -q '"accepts_transactions":true' && echo "CHECK OK: follower accepts transactions" || { echo "CHECK FAIL: accepts_transactions is not true"; exit 1; } ;;
  status) shift; for u in "$@"; do echo "== $u"; curl -fsS "$u/status" || echo "unreachable"; echo; done ;;
  *) echo "outsider | follower | status"; exit 2 ;;
esac
