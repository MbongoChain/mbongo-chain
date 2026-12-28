#!/usr/bin/env bash
# Installs and runs an independent verifier on one Linux computer with AVX2.
# docs/integration/VERIFY_ANSWERS.md explains each step.
#
#   install <programs> <engine dir> <model file>
#   configure <node rpc> <node rest> --dev | --genesis <file>
#   allow <account> <name>       accept an account that may ask
#   revoke <account> | callers
#   start | stop | status | uninstall
#
# <programs> holds the built mbongo_verifier. The engine is the one that
# scripts/setup-mvp-inference-runtime.sh downloads. The node must be one that
# this verifier's operator trusts: it says what is on the chain.
#
# Environment: MBONGO_VERIFIER_BASE (/srv/mbongo-verifier), NODE (node on PATH).
set -euo pipefail

BASE=${MBONGO_VERIFIER_BASE:-/srv/mbongo-verifier}
ETC=/etc/mbongo-verifier
PORT=8780
PRIVATE_PORT=8782 # the same requests, over TLS: for consumers behind a gateway that cannot read them
HERE=$(cd "$(dirname "$(realpath "$0")")" && pwd)
REPO=$(cd "$HERE/../.." && pwd)
REFERENCE=$REPO/mbongo-chat/environments/llama.cpp-b11669-x86-64-avx2.json
MODEL_ID=qwen3-4b-instruct-2507-q4_k_m

die() {
  echo "error: $*" >&2
  exit 1
}
[ "$(uname -s)" = Linux ] || die "Linux only"
[ "$(id -u)" = 0 ] || die "run as root"
[ -d /run/systemd/system ] || die "systemd is required"

install_verifier() {
  local programs=$1 engine=$2 model=$3 node flag
  for flag in avx2 fma f16c bmi2; do
    grep -qw "$flag" /proc/cpuinfo || die "this processor has no $flag: it cannot compute these answers again"
  done
  node=$(command -v "${NODE:-node}") || die "Node.js is missing"
  [ -f "$programs/mbongo_verifier" ] || die "no mbongo_verifier in $programs"
  [ -f "$engine/llama-server" ] || die "no llama-server in $engine"
  systemctl stop mbongo-verifier 2>/dev/null || true
  id -u mbongo-verifier >/dev/null 2>&1 || useradd --system --no-create-home --shell /usr/sbin/nologin mbongo-verifier
  install -d -m 0755 "$BASE" "$BASE/bin" "$BASE/models" "$ETC"
  install -d -o mbongo-verifier -g mbongo-verifier -m 0700 "$BASE/work" "$BASE/keys"
  install -m 0755 "$programs/mbongo_verifier" "$BASE/bin/"
  install -m 0755 "$(realpath "$node")" "$BASE/bin/node"
  install -m 0644 "$REPO/mbongo-chat/runner.mjs" "$REPO/mbongo-chat/canonical.mjs" "$REPO/mbongo-chat/probabilities.mjs" "$REPO/mbongo-chat/environment.mjs" \
    "$REPO/scripts/provider/consumers.mjs" "$BASE/bin/"
  install -m 0644 "$REFERENCE" "$BASE/bin/environment.json"
  rm -rf "$BASE/engine"
  cp -r "$engine" "$BASE/engine"
  find "$BASE/engine" -name 'libggml-cpu-*.so' ! -name libggml-cpu-haswell.so -delete
  chown -R root:root "$BASE/engine"
  chmod -R go=rX "$BASE/engine"
  [ -f "$BASE/models/model.gguf" ] || install -m 0644 "$model" "$BASE/models/model.gguf"
  "$BASE/bin/node" "$BASE/bin/environment.mjs" check "$REFERENCE" "$BASE/engine" "$(sha256sum "$BASE/models/model.gguf" | cut -d' ' -f1)" "$BASE/bin" || {
    rm -f "$BASE/models/model.gguf"
    die "these are not the engine, the model and the runner of the reference environment"
  }
  [ -f "$BASE/consumers.json" ] || printf '{\n  "consumers": []\n}\n' >"$BASE/consumers.json"
  chown root:mbongo-verifier "$BASE/consumers.json"
  chmod 0640 "$BASE/consumers.json"
  # Made once and never replaced: reports are signed with it. Not a provider's.
  [ -f "$BASE/keys/verifier.key" ] || (
    umask 077
    od -An -N32 -tx1 /dev/urandom | tr -d ' \n' >"$BASE/keys/verifier.key"
  )
  chown mbongo-verifier "$BASE/keys/verifier.key"
  sed "s|@BASE@|$BASE|g" "$HERE/mbongo-verifier.service" >/etc/systemd/system/mbongo-verifier.service
  systemctl daemon-reload
  echo "installed in $BASE"
}

configure() {
  local rpc=$1 rest=$2 cores
  shift 2
  [ -f "$BASE/bin/mbongo_verifier" ] || die "run install first"
  case "$*" in
  --dev) ;;
  "--genesis "*)
    [ -f "$2" ] || die "no genesis file: $2"
    install -m 0644 "$2" "$BASE/genesis.json"
    set -- --genesis "$BASE/genesis.json"
    ;;
  *) die "name the network: --dev, or --genesis <file>" ;;
  esac
  cores=$(lscpu -p=Core,Socket | grep -v '^#' | sort -u | wc -l)
  echo "MBONGO_NETWORK=$*" >"$ETC/verifier.env"
  BASE=$BASE RPC=$rpc REST=$rest PORT=$PORT PRIVATE_PORT=$PRIVATE_PORT ID=$MODEL_ID THREADS=${MODEL_THREADS:-$cores} "$BASE/bin/node" -e '
    const e = process.env, b = e.BASE;
    const { model } = JSON.parse(require("fs").readFileSync(`${b}/bin/environment.json`));
    console.log(JSON.stringify({
      bind: `127.0.0.1:${e.PORT}`, private_bind: `127.0.0.1:${e.PRIVATE_PORT}`, rpc_url: e.RPC, rest_url: e.REST,
      key_file: `${b}/keys/verifier.key`, callers_file: `${b}/consumers.json`, work_dir: `${b}/work`,
      environments: [{
        environment_file: `${b}/bin/environment.json`, engine_dir: `${b}/engine`, model: `${b}/models/model.gguf`,
        engine_command: ["{engine}/llama-server", "--model", "{model}", "--alias", e.ID, "--host", "127.0.0.1", "--port", "{port}",
          "--api-key-file", "{key}", "--threads", e.THREADS, "--threads-batch", e.THREADS, "--no-webui", "--no-slots", "--offline"],
        ready_path: "/health",
        runner_command: [`${b}/bin/node`, `${b}/bin/runner.mjs`, "http://127.0.0.1:{port}", model.sha256, "{key}", "--environment", "{environment}"],
        runner_files: ["canonical.mjs", "probabilities.mjs", "runner.mjs"].map((f) => `${b}/bin/${f}`),
        family: "openai-chat-completions", revision: "replayable-1", accelerator_class: "cpu",
      }],
    }, null, 2));' >"$BASE/verifier.json"
  echo "VERIFIER=$("$BASE/bin/mbongo_verifier" identity --key-file "$BASE/keys/verifier.key")"
  echo "back up $BASE/keys/verifier.key: it is this verifier's identity"
}

callers() { "$BASE/bin/node" "$BASE/bin/consumers.mjs" "$BASE/consumers.json" "$@"; }

start() {
  [ -f "$BASE/verifier.json" ] || die "run configure first"
  systemctl enable mbongo-verifier 2>/dev/null
  systemctl restart mbongo-verifier
  for _ in $(seq 300); do
    # Any answer, even a refusal: it listens only once its engine is ready.
    curl -s -o /dev/null "http://127.0.0.1:$PORT/" && { echo "the verifier is running: http://127.0.0.1:$PORT"; return; }
    systemctl is-failed --quiet mbongo-verifier && break
    sleep 1
  done
  journalctl --no-pager -o cat -n 15 -t mbongo-verifier >&2
  die "the verifier is not running: its last lines are above"
}

command=${1:-}
[ $# = 0 ] || shift
case "$command" in
install) [ $# = 3 ] || die "usage: $0 install <programs> <engine dir> <model file>"; install_verifier "$@" ;;
configure) [ $# -ge 3 ] || die "usage: $0 configure <node rpc> <node rest> --dev|--genesis <file>"; configure "$@" ;;
allow) [ $# = 2 ] || die "usage: $0 allow <account> <name>"; callers allow "$@" ;;
revoke) [ $# = 1 ] || die "usage: $0 revoke <account>"; callers revoke "$1" ;;
callers) callers list ;;
start) start ;;
stop) systemctl disable --now mbongo-verifier ;;
status) systemctl --no-pager --lines=5 status mbongo-verifier || true ;;
uninstall)
  systemctl disable --now mbongo-verifier 2>/dev/null || true
  rm -f /etc/systemd/system/mbongo-verifier.service
  systemctl daemon-reload
  echo "removed. Kept: $BASE, which holds this verifier's identity"
  ;;
*) die "usage: $0 install|configure|allow|revoke|callers|start|stop|status|uninstall" ;;
esac
