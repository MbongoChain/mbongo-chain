#!/usr/bin/env bash
# Installs and runs a Mbongo compute provider on one Linux computer.
# docs/integration/COMPUTE_PROVIDER.md explains each step.
#
#   install <programs>                        accounts, files, firewall, services
#   model <engine dir> <model file> <sha256> <model id>
#   configure <node rpc> <node rest> --dev | --genesis <file>
#   allow <account> <name> [limit=value ...]  accept an account; again to change it
#   revoke <account>                          stop accepting it, at once
#   consumers                                 who is accepted
#   detect                                    what this computer has
#   start | stop | status
#   calibrate                                 how fast the model runs here
#   uninstall                                 services and firewall; keeps <base>
#
# Nobody is accepted until `allow` names them. Its limits are max_open_tasks,
# max_wall_ms, max_memory_mib, max_input_bytes and max_output_bytes.
#
# <programs> is the directory that holds the built provider_service.
# `install` needs MBONGO_INBOUND_ALLOW: the TCP ports this computer accepts
# connections on, comma-separated, or `none`. FORGETTING THE SSH PORT LOCKS YOU
# OUT: every other new connection is dropped.
#
# `model` leaves the engine only its AVX2 kernels, so that others can compute the
# answers again. MBONGO_REPLAYABLE=no keeps them all.
#
# Environment: MBONGO_BASE (/srv/mbongo), NODE (node on PATH, 20.19 or later),
# MBONGO_EXPLORER (an address for the console's links to blocks).
set -euo pipefail

BASE=${MBONGO_BASE:-/srv/mbongo}
ETC=/etc/mbongo
HERE=$(cd "$(dirname "$(realpath "$0")")" && pwd)
REPO=$(cd "$HERE/../.." && pwd)
SOCKET=/run/mbongo-model/model.sock
UNITS="mbongo-provider-setup mbongo-model mbongo-provider mbongo-provider-console"
CONSOLE_PORT=8770

die() {
  echo "error: $*" >&2
  exit 1
}
[ "$(uname -s)" = Linux ] || die "Linux only: no other platform isolates a provider"
[ "$(id -u)" = 0 ] || die "run as root"
[ -d /run/systemd/system ] || die "systemd is required"

install_provider() {
  local programs=$1 node unit
  [ -n "${MBONGO_INBOUND_ALLOW:-}" ] || die "MBONGO_INBOUND_ALLOW is required: list your SSH port"
  for tool in nft setpriv unshare sha256sum curl; do
    command -v "$tool" >/dev/null || die "$tool is missing: install nftables, curl, util-linux and coreutils"
  done
  node=$(command -v "${NODE:-node}") || die "Node.js is missing"
  "$node" -e 'const [a, b] = process.versions.node.split(".").map(Number); process.exit(a > 20 || (a === 20 && b >= 19) ? 0 : 1)' ||
    die "Node.js 20.19 or later is required"
  [ -f "$programs/provider_service" ] || die "no provider_service in $programs"

  install -d -m 0755 "$BASE" "$BASE/bin" "$BASE/models" "$ETC"
  install -m 0755 "$programs/provider_service" "$BASE/bin/"
  install -m 0755 "$(realpath "$node")" "$BASE/bin/node"
  install -m 0755 "$REPO/scripts/provider-containment-linux.sh" "$BASE/bin/"
  install -m 0644 "$REPO/mbongo-chat/runner.mjs" "$REPO/mbongo-chat/canonical.mjs" "$REPO/mbongo-chat/probabilities.mjs" "$REPO/mbongo-chat/environment.mjs" \
    "$HERE/calibrate.mjs" "$HERE/host.mjs" "$HERE/consumers.mjs" "$BASE/bin/"
  rm -rf "$BASE/bin/console"
  cp -r "$HERE/console" "$BASE/bin/console"
  chmod -R go=rX "$BASE/bin/console"
  [ -f "$ETC/provider.env" ] || printf 'MBONGO_INBOUND_ALLOW=\nMBONGO_NETWORK=\n' >"$ETC/provider.env"
  sed -i "s|^MBONGO_INBOUND_ALLOW=.*|MBONGO_INBOUND_ALLOW=$MBONGO_INBOUND_ALLOW|" "$ETC/provider.env"
  for unit in $UNITS; do
    sed "s|@BASE@|$BASE|g" "$HERE/$unit.service" >"/etc/systemd/system/$unit.service"
  done
  bash "$BASE/bin/provider-containment-linux.sh" prepare "$BASE" >"$ETC/ids"
  # The console's account reads what the provider writes about itself, and the
  # other way round. It holds no key but the one of its own page.
  id -u mbongo-console >/dev/null 2>&1 || useradd --system --no-create-home --shell /usr/sbin/nologin mbongo-console
  install -d -o mbongo-provider -g mbongo-console -m 2750 "$BASE/status"
  install -d -o mbongo-console -g mbongo-provider -m 2750 "$BASE/host"
  [ -f "$BASE/consumers.json" ] || printf '{\n  "consumers": []\n}\n' >"$BASE/consumers.json"
  chown root:mbongo-provider "$BASE/consumers.json"
  chmod 0640 "$BASE/consumers.json"
  # The environment names the runner too, and the runner was just replaced.
  if [ -f "$BASE/bin/environment.json" ]; then
    declare_environment "$(sed -n 's/^MODEL_SHA256=//p' "$ETC/model.env")"
  fi
  [ -f "$ETC/console.key" ] || (
    umask 077
    od -An -N32 -tx1 /dev/urandom | tr -d ' \n' >"$ETC/console.key"
  )
  chown mbongo-console "$ETC/console.key"
  systemctl daemon-reload
  echo "installed in $BASE"
}

add_model() {
  local engine=$1 file=$2 sha256=$3 id=$4 target size
  [ -f "$ETC/ids" ] || die "run install first"
  [[ $sha256 =~ ^[0-9a-f]{64}$ ]] || die "the SHA-256 must be 64 lowercase hex characters"
  [[ $id =~ ^[A-Za-z0-9._-]{1,128}$ ]] || die "the model id may hold letters, digits, dots, dashes and underscores"
  [ -x "$engine/llama-server" ] || die "no llama-server in $engine"
  "$engine/llama-server" --version >/dev/null 2>&1 ||
    die "llama-server does not run here: $("$engine/llama-server" --version 2>&1 | head -1)"
  systemctl stop mbongo-model 2>/dev/null || true
  rm -rf "$BASE/engine"
  cp -r "$engine" "$BASE/engine"
  pin_environment "$sha256"
  chown -R root:root "$BASE/engine"
  chmod -R go=rX "$BASE/engine"
  # Named by its content, so that a model is stored once. The copy is checked,
  # and checked again before each start.
  target=$BASE/models/$sha256.gguf
  [ -f "$target" ] || install -m 0640 -o root -g mbongo-model "$file" "$target"
  echo "$sha256  $target" | sha256sum --check --status || {
    rm -f "$target"
    die "the model file does not have this SHA-256"
  }
  size=$(stat -c %s "$target")
  printf 'MODEL_FILE=%s\nMODEL_SHA256=%s\nMODEL_ID=%s\nMODEL_CONTEXT=%s\nMODEL_THREADS=%s\n' \
    "$target" "$sha256" "$id" "${MODEL_CONTEXT:-8192}" "${MODEL_THREADS:-$(physical_cores)}" >"$ETC/model.env"
  # Twice the file, because the engine repacks it, and 2 GiB to work in.
  install -d /etc/systemd/system/mbongo-model.service.d
  printf '[Service]\nMemoryMax=%s\n' "$((size * 2 + 2147483648))" >/etc/systemd/system/mbongo-model.service.d/memory.conf
  systemctl daemon-reload
  echo "model $id stored as $target"
}

# Answers can be computed again by someone else only in one known environment
# (docs/architecture/INDEPENDENT_VERIFICATION.md). The engine would choose the
# fastest kernels of this computer, and other kernels give other answers: it is
# left with the AVX2 ones. Where this does not apply, answers are as before, and
# the provider does not declare that they can be computed again.
pin_environment() {
  local flag
  rm -f "$BASE/bin/environment.json"
  if [ "${MBONGO_REPLAYABLE:-yes}" != yes ] || [ "${MODEL_CONTEXT:-8192}" != 8192 ]; then return; fi
  for flag in avx2 fma f16c bmi2; do
    grep -qw "$flag" /proc/cpuinfo || { echo "no $flag: answers cannot be computed again elsewhere"; return; }
  done
  [ -f "$BASE/engine/libggml-cpu-haswell.so" ] || return 0
  find "$BASE/engine" -name 'libggml-cpu-*.so' ! -name libggml-cpu-haswell.so -delete
  declare_environment "$1"
}

# What is declared is measured: the engine, the model and the runner that are
# installed. If one of them is another, the provider declares nothing.
declare_environment() {
  local reference=$REPO/mbongo-chat/environments/llama.cpp-b11669-x86-64-avx2.json
  rm -f "$BASE/bin/environment.json"
  if "$BASE/bin/node" "$BASE/bin/environment.mjs" check "$reference" "$BASE/engine" "$1" "$BASE/bin"; then
    install -m 0644 "$reference" "$BASE/bin/environment.json"
    echo "answers can be computed again: AVX2 kernels only"
  fi
}

physical_cores() {
  local cores
  cores=$(lscpu -p=Core,Socket 2>/dev/null | grep -v '^#' | sort -u | wc -l)
  [ "$cores" -gt 0 ] && echo "$cores" || nproc
}

configure() {
  local rpc=$1 rest=$2 name
  shift 2
  [ -f "$ETC/model.env" ] || die "run model first"
  case "$*" in
  --dev) ;;
  "--genesis "*)
    [ -f "$2" ] || die "no genesis file: $2"
    install -m 0644 "$2" "$BASE/genesis.json"
    set -- --genesis "$BASE/genesis.json"
    ;;
  *) die "name the network: --dev, or --genesis <file>" ;;
  esac
  sed -i "s|^MBONGO_NETWORK=.*|MBONGO_NETWORK=$*|" "$ETC/provider.env"
  # The identity is made once and never replaced: receipts are signed with it.
  for name in executor state; do
    [ -f "$BASE/keys/$name.key" ] || (
      umask 077
      od -An -N32 -tx1 /dev/urandom | tr -d ' \n' >"$BASE/keys/$name.key"
    )
  done
  (
    set -a
    # shellcheck disable=SC1091
    . "$ETC/ids"
    . "$ETC/model.env"
    BASE=$BASE SOCKET=$SOCKET RPC=$rpc REST=$rest "$BASE/bin/node" -e '
      const e = process.env, b = e.BASE;
      const runtime = {
        family: "openai-chat-completions", revision: "experimental-1", accelerator_class: "cpu", binary_sha256: null,
        command: [`${b}/bin/node`, `${b}/bin/runner.mjs`, "inherited", e.MODEL_SHA256], model_socket: e.SOCKET,
        models: [{ id: e.MODEL_ID, sha256: e.MODEL_SHA256 }],
      };
      const environment = `${b}/bin/environment.json`;
      const replayable = require("fs").existsSync(environment)
        ? [{ ...runtime, revision: "replayable-1", command: [...runtime.command, "--environment", environment], environment_file: environment,
            runner_files: ["canonical.mjs", "probabilities.mjs", "runner.mjs"].map((f) => `${b}/bin/${f}`) }] : [];
      console.log(JSON.stringify({
        bind: "127.0.0.1:8760", private_bind: "127.0.0.1:8762", rpc_url: e.RPC, rest_url: e.REST,
        executor_key_file: `${b}/keys/executor.key`, state_key_file: `${b}/keys/state.key`,
        state_dir: `${b}/state`, artifact_dir: `${b}/artifacts`, work_dir: `${b}/work`,
        isolation: {
          mode: "required", runner_uid: +e.RUNNER_UID, runner_gid: +e.RUNNER_GID, cgroup_root: e.CGROUP_ROOT,
          max_memory_mib: 512, max_pids: 64, network: "denied", model_uid: +e.MODEL_UID,
        },
        runtimes: [runtime, ...replayable],
        consumers_file: `${b}/consumers.json`, claims_files: [`${b}/host/host.json`, `${b}/host/calibration.json`],
        status_file: `${b}/status/status.json`,
      }, null, 2));'
  ) >"$BASE/provider.json"
  cat >"$BASE/console.json" <<J
{
  "port": $CONSOLE_PORT,
  "key_file": "$ETC/console.key",
  "status_file": "$BASE/status/status.json",
  "host_file": "$BASE/host/host.json",
  "calibration_file": "$BASE/host/calibration.json",
  "explorer_url": $([ -n "${MBONGO_EXPLORER:-}" ] && echo "\"$MBONGO_EXPLORER\"" || echo null),
  "cgroups": {
    "model": "/sys/fs/cgroup/system.slice/mbongo-model.service",
    "provider": "/sys/fs/cgroup/mbongo-provider"
  }
}
J
  MBONGO_INBOUND_ALLOW=$(sed -n 's/^MBONGO_INBOUND_ALLOW=//p' "$ETC/provider.env") \
    bash "$BASE/bin/provider-containment-linux.sh" prepare "$BASE" >"$ETC/ids"
  # shellcheck disable=SC2086
  echo "EXECUTOR=$("$BASE/bin/provider_service" --config "$BASE/provider.json" $* --identity)"
  echo "back up $BASE/keys/executor.key: it is this provider's identity"
}

# Read from this computer, and worth what its owner's word is worth. The file it
# writes goes into the declaration; the console keeps it current.
detect() {
  setpriv --reuid=mbongo-console --regid=mbongo-console --clear-groups \
    "$BASE/bin/node" "$BASE/bin/host.mjs" "$BASE" "$BASE/host/host.json"
}

# Changes the list in one step: the provider reads it for every request.
consumers() {
  "$BASE/bin/node" "$BASE/bin/consumers.mjs" "$BASE/consumers.json" "$@"
}

uninstall() {
  local unit
  # shellcheck disable=SC2086
  systemctl disable --now $UNITS 2>/dev/null || true
  for unit in $UNITS; do rm -rf "/etc/systemd/system/$unit.service" "/etc/systemd/system/$unit.service.d"; done
  systemctl daemon-reload
  nft delete table inet mbongo_runner 2>/dev/null || true
  find /sys/fs/cgroup/mbongo-provider -depth -type d -exec rmdir {} + 2>/dev/null || true
  rm -rf /run/mbongo-model
  echo "removed. Kept: $BASE, which holds this provider's identity, and $ETC"
}

# Says why a service is not running, rather than where to look.
explain() {
  journalctl --no-pager -o cat -n 15 -t "$1" >&2
  die "$1 is not running: its last lines are above"
}

model_ready() {
  as_provider curl -sf --unix-socket "$SOCKET" http://model/health >/dev/null
}
as_provider() {
  setpriv --reuid=mbongo-provider --regid=mbongo-provider --clear-groups "$@"
}

start() {
  local i
  [ -f "$BASE/provider.json" ] || die "run configure first"
  systemctl enable --now $UNITS 2>/dev/null || true
  systemctl restart mbongo-model || explain mbongo-model
  for i in $(seq 300); do
    model_ready && break
    sleep 1
    [ "$i" -lt 300 ] || explain mbongo-model
  done
  detect >/dev/null
  systemctl restart mbongo-provider
  for i in $(seq 60); do
    curl -sf http://127.0.0.1:8760/v1/capabilities >/dev/null && break
    sleep 1
    [ "$i" -lt 60 ] || explain mbongo-provider
  done
  systemctl restart mbongo-provider-console
  echo "the provider is running: http://127.0.0.1:8760"
  echo "its console: http://127.0.0.1:$CONSOLE_PORT, with the key in $ETC/console.key"
  grep -q '"account"' "$BASE/consumers.json" || echo "nobody is accepted yet: use allow"
}

command=${1:-}
[ $# = 0 ] || shift
case "$command" in
install) [ $# = 1 ] || die "usage: $0 install <programs>"; install_provider "$1" ;;
model) [ $# = 4 ] || die "usage: $0 model <engine dir> <model file> <sha256> <model id>"; add_model "$@" ;;
configure) [ $# -ge 3 ] || die "usage: $0 configure <node rpc> <node rest> --dev|--genesis <file>"; configure "$@" ;;
detect) detect ;;
start) start ;;
stop) systemctl disable --now mbongo-provider-console mbongo-provider mbongo-model ;;
allow) [ $# -ge 2 ] || die "usage: $0 allow <account> <name> [limit=value ...]"; consumers allow "$@" ;;
revoke) [ $# = 1 ] || die "usage: $0 revoke <account>"; consumers revoke "$1" ;;
consumers) consumers list ;;
uninstall) uninstall ;;
status) systemctl --no-pager --lines=5 status $UNITS || true ;;
calibrate)
  # shellcheck disable=SC1091
  . "$ETC/model.env"
  as_provider "$BASE/bin/node" "$BASE/bin/calibrate.mjs" "$SOCKET" "$MODEL_ID" "$MODEL_SHA256" >"$BASE/host/calibration.next"
  chown mbongo-console "$BASE/host/calibration.next"
  chmod 0640 "$BASE/host/calibration.next"
  mv "$BASE/host/calibration.next" "$BASE/host/calibration.json"
  cat "$BASE/host/calibration.json"
  ;;
*) die "usage: $0 install|model|configure|allow|revoke|consumers|detect|start|stop|status|calibrate|uninstall" ;;
esac
