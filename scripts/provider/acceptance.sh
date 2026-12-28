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
CLIENT=0xe734ea6c2b6257de72355e472aa05a4c487e6b463c029ed306df2f01b5636b58
declaration() {
  "$PROGRAMS/job_client" --declaration --model "qwen3-4b-instruct-2507-q4_k_m@$SHA256" --dev \
    --provider http://127.0.0.1:8760 --executor "${EXECUTOR#0x}" --key-file "$WORK/client.key" 2>&1
}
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

step "nobody is accepted until the operator says so, and no longer than that"
[[ $(declaration || true) == *CONSUMER_NOT_AUTHORIZED* ]] || fail "an account that was never accepted"
bash "$PROVIDER" allow "$CLIENT" acceptance max_open_tasks=2 max_wall_ms=180000
declaration >"$WORK/declaration.json" || fail "an accepted account"
bash "$PROVIDER" revoke "$CLIENT"
[[ $(declaration || true) == *CONSUMER_NOT_AUTHORIZED* ]] || fail "a revoked account"
bash "$PROVIDER" allow "$CLIENT" acceptance max_open_tasks=2 max_wall_ms=180000
bash "$PROVIDER" consumers
# One program serves requests here. No other can take a task for this executor.
[ "$(find /srv/mbongo/bin -maxdepth 1 -type f -perm -u+x | xargs -n1 basename | sort | paste -sd ' ')" = "node provider-containment-linux.sh provider_service" ] || fail "programs: $(ls /srv/mbongo/bin)"

step "what the provider declares, under its signature"
node -e '
  const { declaration: d, eligible } = JSON.parse(require("fs").readFileSync(process.argv[1]));
  console.log(JSON.stringify(d, null, 1));
  const c = d.claims, must = (ok, what) => { if (!ok) { console.error("FAIL: " + what); process.exit(1); } };
  must(eligible && d.evidence === "CLAIM", "not eligible");
  must(c["x.mbongo.isolation"] === "ENFORCED" && c["egress.mode"] === "NONE", "isolation");
  for (const k of ["hardware.memory_bytes", "hardware.available_memory_bytes", "x.mbongo.storage_available_bytes", "x.mbongo.physical_cores",
    "x.mbongo.reading_millitokens_per_second", "x.mbongo.writing_millitokens_per_second"]) must(c[k] > 0, k);' "$WORK/declaration.json" || fail "declaration"
journalctl -t mbongo-provider --no-pager -o cat | grep -E '^(KEY_ISOLATION|MEMORY_LIMIT|RUNNER_|MODEL_SERVERS)'

step "requests, a restart of the engine, and attacks from inside a job"
PID=$(systemctl show -p MainPID --value mbongo-model)
node "$HERE/acceptance.mjs" "$PROGRAMS" "$WORK" "$EXECUTOR" "$SHA256" || fail "acceptance"
[ "$PID" != "$(systemctl show -p MainPID --value mbongo-model)" ] || fail "the engine was not restarted"

step "resources: the model server since it restarted, and the provider since it started"
systemctl show mbongo-model -p MemoryPeak -p MemoryMax -p CPUUsageNSec -p NRestarts
echo "provider and its jobs: memory.peak $(cat /sys/fs/cgroup/mbongo-provider/memory.peak 2>/dev/null || echo unknown), $(head -1 /sys/fs/cgroup/mbongo-provider/cpu.stat)"

step "the operator's console: real figures, and a key"
[ "$(curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:8770/state)" = 401 ] || fail "the console answers without a key"
sleep 12
curl -sf -H "Authorization: Bearer $(cat /etc/mbongo/console.key)" http://127.0.0.1:8770/state >"$WORK/console.json" || fail "console"
node -e '
  const s = JSON.parse(require("fs").readFileSync(process.argv[1])), must = (ok, what) => { if (!ok) { console.error("FAIL: " + what); process.exit(1); } };
  must(s.running && s.provider.state === "READY", "state " + s.provider?.state);
  must(s.parts.model.memory_bytes > 2 ** 30 && s.parts.provider.memory_bytes > 2 ** 20, "memory " + JSON.stringify(s.parts));
  must(s.samples.length >= 2 && s.samples.at(-1).cpu_percent !== null, "samples");
  const done = s.provider.tasks.filter((t) => t.state === "completed" && t.receipt_height > 0 && t.run_ms > 0);
  must(done.length >= 8, "completed tasks: " + done.length);
  must(s.calibration?.["x.mbongo.writing_millitokens_per_second"] > 0, "calibration");
  must(!JSON.stringify(s).includes("Ottawa"), "content in the console");
  console.log(JSON.stringify({ state: s.provider.state, height: s.provider.height, parts: s.parts, cpu_percent: s.samples.at(-1).cpu_percent, completed: done.length, last: s.provider.tasks[0] }, null, 1));' "$WORK/console.json" || fail "console figures"
for f in keys/executor.key keys/state.key state/provider-state.journal; do
  [ -s "/srv/mbongo/$f" ] || fail "no $f"
  setpriv --reuid=mbongo-console --regid=mbongo-console --clear-groups cat "/srv/mbongo/$f" >/dev/null 2>&1 && fail "the console's account reads $f"
done
echo "the console's account reads no key and no state"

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
systemctl stop mbongo-provider-console mbongo-provider mbongo-model mbongo-provider-setup
nft delete table inet mbongo_runner
rm -rf /run/mbongo-model
rmdir /sys/fs/cgroup/mbongo-provider/service /sys/fs/cgroup/mbongo-provider
bash "$PROVIDER" start
node "$HERE/acceptance.mjs" "$PROGRAMS" "$WORK" "$EXECUTOR" "$SHA256" one || fail "after a reboot"

step "removal"
bash "$PROVIDER" uninstall
nft list table inet mbongo_runner >/dev/null 2>&1 && fail "the firewall stayed"
pgrep -u mbongo-provider,mbongo-model,mbongo-runner,mbongo-console >/dev/null && fail "something still runs"
[ -s /srv/mbongo/keys/executor.key ] || fail "the identity is gone"

echo; echo "SECURE PROVIDER ACCEPTANCE: PASS"
