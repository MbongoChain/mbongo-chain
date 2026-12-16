#!/usr/bin/env bash
# Installs a provider with mbongo-provider.sh, on a machine made for this test,
# and proves what it promises with the real engine and the real model. It
# changes the firewall and creates accounts: never run it on a computer you use.
#
# usage: acceptance.sh <programs dir> <engine dir> <model file> <sha256>
set -euo pipefail
[ "${MBONGO_DISPOSABLE:-}" = yes ] || { echo "set MBONGO_DISPOSABLE=yes on a disposable machine" >&2; exit 2; }

PROGRAMS=$1 ENGINE=$2 MODEL=$3 SHA256=$4
HERE=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$HERE/../.." && pwd)
WORK=$(mktemp -d)
PROVIDER="$HERE/mbongo-provider.sh"
SOCKET=/run/mbongo-model/model.sock
step() { printf '\n== %s\n' "$*"; }
fail() { echo "FAIL: $*" >&2; journalctl --no-pager -n 40 -t mbongo-model -t mbongo-provider >&2; exit 1; }

step "a chain of its own, and a consumer"
"$PROGRAMS/mbongo-node" --dev --producer --block-time 1 --no-mdns --data-dir "$WORK/node" >"$WORK/node.log" 2>&1 &
NODE=$!
trap 'kill $NODE' EXIT
printf 'aa%.0s' $(seq 32) >"$WORK/client.key" # the dev network's public account

step "installation, as the guide writes it"
bash "$PROVIDER" install "$PROGRAMS"
bash "$PROVIDER" detect
bash "$PROVIDER" model "$ENGINE" "$MODEL" "$SHA256" qwen3-4b-instruct-2507-q4_k_m
EXECUTOR=$(bash "$PROVIDER" configure http://127.0.0.1:9944/rpc http://127.0.0.1:8080 --dev | sed -n 's/^EXECUTOR=//p')
[[ $EXECUTOR =~ ^0x[0-9a-f]{64}$ ]] || fail "no identity"
[ "$EXECUTOR" = "$(bash "$PROVIDER" configure http://127.0.0.1:9944/rpc http://127.0.0.1:8080 --dev | sed -n 's/^EXECUTOR=//p')" ] || fail "the identity changed"
MBONGO_MVP_EXECUTOR_KEY_FILE=/srv/mbongo/keys/executor.key "$PROGRAMS/mvp_service" --dev fund-executor --funder-key-file "$WORK/client.key"
# One more runtime, for this test only: it tries what a compromised runner would.
install -m 0644 "$REPO/scripts/fixtures/mbongo-runner-fixture.mjs" /srv/mbongo/bin/
node -e '
  const fs = require("fs"), f = "/srv/mbongo/provider.json", c = JSON.parse(fs.readFileSync(f));
  c.runtimes.push({ ...c.runtimes[0], family: "test-fixture", revision: "1", command: [c.runtimes[0].command[0], "/srv/mbongo/bin/mbongo-runner-fixture.mjs"] });
  fs.writeFileSync(f, JSON.stringify(c));'
bash "$PROVIDER" start
bash "$PROVIDER" calibrate
journalctl -t mbongo-provider --no-pager -o cat | grep -E '^(KEY_ISOLATION|MEMORY_LIMIT|RUNNER_|MODEL_SERVERS)'

step "requests, a restart of the engine, and attacks from inside a job"
PID=$(systemctl show -p MainPID --value mbongo-model)
node "$HERE/acceptance.mjs" "$PROGRAMS" "$WORK" "$EXECUTOR" "$SHA256" || fail "acceptance"
[ "$PID" != "$(systemctl show -p MainPID --value mbongo-model)" ] || fail "the engine was not restarted"

step "other accounts and the model server"
# 7 is curl's "could not connect": any other failure would prove nothing. The
# provider's account is the control: the same command must work for it.
for user in mbongo-provider mbongo-runner nobody; do
  code=0
  setpriv --reuid="$(id -u "$user")" --regid="$(id -g "$user")" --clear-groups \
    curl -s -m 5 -o /dev/null --unix-socket $SOCKET http://model/health || code=$?
  case "$user:$code" in
  mbongo-provider:0) echo "$user: connected, as it must" ;;
  mbongo-runner:7 | nobody:7) echo "$user: refused" ;;
  *) fail "$user got $code from the model socket" ;;
  esac
done

step "what the model server can see and reach"
PID=$(systemctl show -p MainPID --value mbongo-model)
# The server has no shell to run: this enters its namespaces under its account.
SEEN=$(nsenter -t "$PID" -m -n setpriv --reuid="$(id -u mbongo-model)" --regid="$(id -g mbongo-model)" --clear-groups --no-new-privs /bin/bash -c '
  echo "root: $(ls / | paste -sd " ")"; echo "in /run: $(find /run -mindepth 1 | sort | paste -sd " ")"
  echo "sockets: $(find / -xdev -type s 2>/dev/null; find /run -type s)"
  echo "mounts: $(awk "{print \$5, \$6}" /proc/self/mountinfo | grep -E "^(/|/run[^ ]*|/srv[^ ]*) " | paste -sd ";")"
  for f in /srv/mbongo/keys /srv/mbongo/state /srv/mbongo/work /home /etc/shadow /tmp; do [ -e $f ] && echo "VISIBLE $f"; done
  for a in 127.0.0.1/9944 127.0.0.1/8760 127.0.0.1/22 1.1.1.1/443; do (exec 3<>/dev/tcp/$a) 2>/dev/null && echo "REACHED $a"; done
  for f in /srv/mbongo/models/'"$SHA256"'.gguf /srv/mbongo/engine/x /run/x /x /tmp/x /dev/x; do (: >>$f) 2>/dev/null && echo "WRITTEN $f"; done; echo end')
echo "$SEEN"
if grep -qE 'VISIBLE|REACHED|WRITTEN' <<<"$SEEN" || ! grep -qx "sockets: $SOCKET" <<<"$SEEN" || ! grep -qx end <<<"$SEEN"; then fail "the model server sees too much"; fi
ss -Hltnp | grep llama-server && fail "the engine listens on TCP"
grep -E '^(NoNewPrivs|Seccomp|CapEff):' "/proc/$PID/status"

step "a model file that changed is refused"
systemctl stop mbongo-model
sed -i "s/^MODEL_SHA256=./MODEL_SHA256=0/;s/^MODEL_SHA256=00/MODEL_SHA256=01/" /etc/mbongo/model.env
systemctl start mbongo-model 2>/dev/null && fail "started with another hash"
systemctl stop mbongo-model
sed -i "s/^MODEL_SHA256=.*/MODEL_SHA256=$SHA256/" /etc/mbongo/model.env
systemctl reset-failed mbongo-model
echo refused

step "after a reboot: the cgroup, the firewall and the socket directory are gone, and come back"
systemctl stop mbongo-provider mbongo-model mbongo-provider-setup
nft delete table inet mbongo_runner
rm -rf /run/mbongo-model
rmdir /sys/fs/cgroup/mbongo-provider/service /sys/fs/cgroup/mbongo-provider
bash "$PROVIDER" start
node "$HERE/acceptance.mjs" "$PROGRAMS" "$WORK" "$EXECUTOR" "$SHA256" one || fail "after a reboot"

step "resources"
systemctl show mbongo-model -p MemoryPeak -p MemoryCurrent -p MemoryMax -p CPUUsageNSec -p NRestarts
echo "provider and jobs: memory.peak $(cat /sys/fs/cgroup/mbongo-provider/memory.peak 2>/dev/null || echo unknown), $(head -1 /sys/fs/cgroup/mbongo-provider/cpu.stat)"
echo; echo "SECURE PROVIDER ACCEPTANCE: PASS"
