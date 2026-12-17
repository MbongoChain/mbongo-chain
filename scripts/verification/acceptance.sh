#!/usr/bin/env bash
# The whole of independent verification, on a machine made for this test: an
# isolated provider, a verifier with another account, engine and identity, and
# providers that lie. Never run it on a computer you use.
#
# usage: acceptance.sh <programs dir> <engine dir> <model file> <sha256>
# HONEST (10) is how many honest answers are verified. OTHER_MODELS names more
# model files, separated by spaces, that a provider serves in place of the one
# it says.
set -euo pipefail
[ "${MBONGO_DISPOSABLE:-}" = yes ] || { echo "set MBONGO_DISPOSABLE=yes on a disposable machine" >&2; exit 2; }

PROGRAMS=$(realpath "$1") ENGINE=$(realpath "$2") MODEL=$(realpath "$3") SHA256=$4
HERE=$(cd "$(dirname "$0")" && pwd)
PROVIDER=$HERE/../provider/mbongo-provider.sh
VERIFIER=$HERE/mbongo-verifier.sh
WORK=$(mktemp -d)
CLIENT=0xe734ea6c2b6257de72355e472aa05a4c487e6b463c029ed306df2f01b5636b58
step() { printf '\n== %s\n' "$*"; }
fail() {
  echo "FAIL: $*" >&2
  journalctl --no-pager -n 40 -t mbongo-model -t mbongo-provider -t mbongo-verifier >&2
  tail -n 20 "$WORK"/*.log >&2
  exit 1
}

step "a chain, a provider, and a verifier that shares nothing with it but the chain"
"$PROGRAMS/mbongo-node" --dev --producer --block-time 1 --no-mdns --data-dir "$WORK/node" >"$WORK/node.log" 2>&1 &
NODE=$!
trap 'kill $NODE' EXIT
printf 'aa%.0s' $(seq 32) >"$WORK/client.key" # the dev network's public account
(umask 077; od -An -N32 -tx1 /dev/urandom | tr -d ' \n' >"$WORK/stranger.key")
bash "$PROVIDER" install "$PROGRAMS"
bash "$PROVIDER" model "$ENGINE" "$MODEL" "$SHA256" qwen3-4b-instruct-2507-q4_k_m | tee "$WORK/model.txt"
grep -q "can be computed again" "$WORK/model.txt" || fail "this provider's answers cannot be computed again"
# An update replaces the runner, which the environment names: it is measured again.
bash "$PROVIDER" install "$PROGRAMS" >"$WORK/update.txt"
grep -q "can be computed again" "$WORK/update.txt" || fail "an update lost the environment"
EXECUTOR=$(bash "$PROVIDER" configure http://127.0.0.1:9944/rpc http://127.0.0.1:8080 --dev | sed -n 's/^EXECUTOR=//p')
MBONGO_MVP_EXECUTOR_KEY_FILE=/srv/mbongo/keys/executor.key "$PROGRAMS/mvp_service" --dev fund-executor --funder-key-file "$WORK/client.key"
bash "$PROVIDER" start
bash "$PROVIDER" allow "$CLIENT" acceptance max_open_tasks=2 max_wall_ms=180000
bash "$VERIFIER" install "$PROGRAMS" "$ENGINE" "$MODEL"
IDENTITY=$(bash "$VERIFIER" configure http://127.0.0.1:9944/rpc http://127.0.0.1:8080 --dev | sed -n 's/^VERIFIER=//p')
[[ $IDENTITY =~ ^0x[0-9a-f]{64}$ && $IDENTITY != "$EXECUTOR" ]] || fail "the verifier has no identity of its own"
bash "$VERIFIER" start || fail "verifier"
bash "$VERIFIER" allow "$CLIENT" acceptance
journalctl -t mbongo-verifier --no-pager -o cat | grep -E '^(ENVIRONMENT|VERIFIER|CALLERS)'
[ "$(pgrep -c llama-server)" = 2 ] || fail "two engines were expected"
ss -Hltnp | grep -E 'mbongo_verifier|llama-server' | grep -v '127.0.0.1:' && fail "something of the verifier listens outside this computer"
for f in keys/verifier.key verifier.json; do
  setpriv --reuid=mbongo-provider --regid=mbongo-provider --clear-groups cat "/srv/mbongo-verifier/$f" >/dev/null 2>&1 && [ "$f" != verifier.json ] && fail "the provider's account reads $f"
done
setpriv --reuid=mbongo-verifier --regid=mbongo-verifier --clear-groups cat /srv/mbongo/keys/executor.key >/dev/null 2>&1 && fail "the verifier's account reads the provider's key"

node "$HERE/acceptance.mjs" "$PROGRAMS" "$WORK" "$ENGINE" "$MODEL" "$EXECUTOR" "$IDENTITY" || fail "acceptance"

step "what verification costs"
systemctl show mbongo-verifier -p MemoryPeak -p CPUUsageNSec

echo; echo "INDEPENDENT VERIFICATION ACCEPTANCE: PASS"
