#!/usr/bin/env bash
# Reference launcher for a contained provider service (P2). Linux, cgroup v2,
# root. docs/runbooks/PROVIDER_CONTAINMENT_LINUX.md describes what it gives.
#
#   prepare <base>                     accounts, directories, cgroup; idempotent
#   restore <base>                     only what a reboot loses: cgroup, firewall,
#                                      socket directory
#   run <base> <service> <config>      starts the service, unprivileged
#
# `run` gives the service, and so every runner, a private view of the host: the
# system's programs, read-only, <base>, its cgroup, the model server's socket
# directory, and nothing else. There is no option to leave it out, and the
# service refuses to start without it.
#
# <base>/keys, state and artifacts belong to the provider account, 0700.
# <base>/work belongs to it too, group runner, 2750. The service checks all of
# this itself and refuses to start otherwise: `run` repairs nothing.
#
# `prepare` also installs the runner's network policy and the host's inbound
# policy. `run` refuses to start unless the inbound policy is exactly what
# `prepare` installed, and unless the runner's policy is there.
# MBONGO_RUNNER_NETWORK=open drops that second condition only.
#
# MBONGO_INBOUND_ALLOW is required by both: the TCP ports this host accepts new
# connections on, comma-separated, or `none`. List everything the host needs,
# such as SSH: every other new connection to this host is dropped. Forwarded
# traffic, such as container ports, does not pass through this chain.
#
# Environment: MBONGO_PROVIDER_USER, MBONGO_RUNNER_USER, MBONGO_MODEL_USER, MBONGO_CGROUP,
# MBONGO_RUNNER_NETWORK, MBONGO_INBOUND_ALLOW, MBONGO_MODEL_DIR, MBONGO_VIEW
# (where the private view is put together, before it becomes the root), and
# MBONGO_PROGRAMS: further paths a runner needs to read, colon-separated, such
# as an interpreter outside /usr.
set -euo pipefail

PROVIDER_USER=${MBONGO_PROVIDER_USER:-mbongo-provider}
RUNNER_USER=${MBONGO_RUNNER_USER:-mbongo-runner}
MODEL_USER=${MBONGO_MODEL_USER:-mbongo-model}
CGROUP=${MBONGO_CGROUP:-/sys/fs/cgroup/mbongo-provider}
RUNNER_NETWORK=${MBONGO_RUNNER_NETWORK:-denied}
INBOUND_ALLOW=${MBONGO_INBOUND_ALLOW:-}
MODEL_DIR=${MBONGO_MODEL_DIR:-/run/mbongo-model}
PROGRAMS=${MBONGO_PROGRAMS:-}
VIEW=${MBONGO_VIEW:-/run/mbongo-view}
NFT_TABLE=mbongo_runner

die() {
  echo "error: $*" >&2
  exit 1
}

[ "$(uname -s)" = Linux ] || die "Linux only"
[ "$(id -u)" = 0 ] || die "run as root"

# An account someone can log in to is not dedicated to this service.
account() {
  if id -u "$1" >/dev/null 2>&1; then
    case "$(getent passwd "$1" | cut -d: -f7)" in
    */nologin | */false) ;;
    *) die "$1 has a login shell: the account must be dedicated" ;;
    esac
  else
    useradd --system --no-create-home --shell /usr/sbin/nologin "$1"
  fi
}

# Fails closed: no list and a malformed list are both refused.
inbound_ports() {
  [ -n "$INBOUND_ALLOW" ] || die "MBONGO_INBOUND_ALLOW is required: a port list, or none"
  [ "$INBOUND_ALLOW" = none ] && return 0
  case "$INBOUND_ALLOW" in
  *[!0-9,]* | ,* | *, | *,,* | 0* | *,0*) die "MBONGO_INBOUND_ALLOW is malformed" ;;
  esac
  local port
  for port in ${INBOUND_ALLOW//,/ }; do
    [ "${#port}" -le 5 ] && [ "$port" -le 65535 ] ||
      die "MBONGO_INBOUND_ALLOW holds a port out of range"
  done
}

# Everything the runner's account sends is refused, over IPv4 and IPv6,
# loopback included. The rule follows the socket's owner, so it holds for every
# descendant. A reset fails a TCP connection at once.
network_policy() {
  command -v nft >/dev/null || die "nftables is required"
  local uid allow=""
  uid=$(id -u "$RUNNER_USER")
  [ "$INBOUND_ALLOW" = none ] || allow="tcp dport { $INBOUND_ALLOW } ct state new accept"
  # One transaction: a re-run on a live service leaves no moment without the rule.
  nft -f - <<EOF
table inet $NFT_TABLE
delete table inet $NFT_TABLE
table inet $NFT_TABLE {
  chain output {
    type filter hook output priority filter; policy accept;
    meta skuid $uid meta l4proto tcp counter reject with tcp reset
    meta skuid $uid counter reject with icmpx type admin-prohibited
  }
  chain input {
    type filter hook input priority filter; policy drop;
    iif "lo" accept
    ct state established,related accept
    icmpv6 type { nd-neighbor-solicit, nd-neighbor-advert, nd-router-advert } accept
    $allow
  }
}
EOF
}

# The inbound chain as installed, with the list it was installed from. `prepare`
# records it and `run` compares, so any change to the chain is seen, whatever
# form it takes and whatever `nft` prints.
inbound_state() {
  echo "allow=$INBOUND_ALLOW"
  nft list chain inet "$NFT_TABLE" input
}

# What `run` will not start without.
check_policies() {
  local base=$1 table
  table=$(nft list table inet "$NFT_TABLE" 2>/dev/null) ||
    die "the runner's network policy is not installed: run prepare"
  if [ "$RUNNER_NETWORK" = denied ]; then
    grep -q "meta skuid $(id -u "$RUNNER_USER") " <<<"$table" ||
      die "the runner's network policy is not installed: run prepare"
  fi
  grep -q "hook input priority filter; policy drop;" <<<"$table" ||
    die "the inbound policy is not installed: run prepare"
  [ "$(inbound_state)" = "$(cat "$base/inbound.policy" 2>/dev/null)" ] ||
    die "the inbound policy does not match what prepare installed"
}

# One path of the host, at the same place in the view.
show() {
  local mode=$1 path=$2
  [ ! -e "$VIEW$path" ] || return 0
  if [ -d "$path" ]; then
    mkdir -p "$VIEW$path"
  else
    mkdir -p "$(dirname "$VIEW$path")"
    : >"$VIEW$path"
  fi
  mount -n --bind "$path" "$VIEW$path"
  [ "$mode" = rw ] || mount -n -o remount,bind,ro,nosuid "$VIEW$path"
}

# Runs in a mount namespace of its own. `-n`: mount must not write to /run. What
# is not listed here does not exist
# for the service and its runners: no /run, so no D-Bus, resolver or container
# socket; no /tmp, /var or /dev/shm to leave files in; no home directory.
private_view() {
  local base=$1 config=$2 path
  umask 022
  mkdir -p "$VIEW"
  mount -n -t tmpfs -o mode=0755,nosuid,nodev,size=4m tmpfs "$VIEW"
  for path in /usr /bin /sbin /lib /lib32 /lib64 /libx32; do
    if [ -L "$path" ]; then
      cp -P "$path" "$VIEW$path"
    elif [ -d "$path" ]; then
      show ro "$path"
    fi
  done
  mkdir "$VIEW/etc" "$VIEW/proc" "$VIEW/dev"
  for path in passwd group nsswitch.conf ld.so.cache hosts; do
    [ ! -e "/etc/$path" ] || cp -L "/etc/$path" "$VIEW/etc/$path"
  done
  mount -n -t proc -o nosuid,nodev,noexec proc "$VIEW/proc"
  for path in null zero full random urandom; do show rw "/dev/$path"; done
  ln -s /proc/self/fd "$VIEW/dev/fd"
  show rw "$base"
  show rw "$CGROUP"
  # Only for a configuration that has a model server.
  if grep -q '"model_socket"' "$config" && [ -d "$MODEL_DIR" ]; then show ro "$MODEL_DIR"; fi
  while read -r -d : path; do
    [ -z "$path" ] || show ro "$path"
  done <<<"$PROGRAMS:"
  cd "$VIEW"
  pivot_root . .
  umount -n -l .
  cd /
  mount -n -o remount,ro,mode=0755,nosuid,nodev tmpfs /
}

# What lives in the kernel and not on a disk.
restore() {
  local base=$1
  inbound_ports
  [ "$(stat -f -c %T /sys/fs/cgroup)" = cgroup2fs ] || die "cgroup v2 is required"
  # The service sits in a leaf: a cgroup with processes cannot hand controllers
  # down. The provider account owns the rest, so it can create and remove job
  # cgroups and move a new runner into one, and nothing else.
  mkdir -p "$CGROUP/service"
  echo "+memory +pids" >"$CGROUP/cgroup.subtree_control"
  chown "$PROVIDER_USER:$PROVIDER_USER" "$CGROUP" "$CGROUP/cgroup.procs" \
    "$CGROUP/cgroup.threads" "$CGROUP/cgroup.subtree_control"
  # Model servers put their sockets here, and the provider connects to them. The
  # runner's account cannot even enter.
  install -d -o "$MODEL_USER" -g "$PROVIDER_USER" -m 2710 "$MODEL_DIR"

  network_policy
  (
    umask 077
    inbound_state >"$base/inbound.policy"
  )
}

prepare() {
  local base=$1
  inbound_ports
  account "$PROVIDER_USER"
  account "$RUNNER_USER"
  account "$MODEL_USER"

  install -d -o "$PROVIDER_USER" -g "$PROVIDER_USER" -m 0700 "$base/keys" "$base/state" "$base/artifacts"
  chown -R "$PROVIDER_USER:$PROVIDER_USER" "$base/keys" "$base/state" "$base/artifacts"
  chmod -R go-rwx "$base/keys" "$base/state" "$base/artifacts"
  find "$base/keys" -type f -exec chmod 0600 {} +
  install -d -o "$PROVIDER_USER" -g "$RUNNER_USER" -m 2750 "$base/work"

  restore "$base"

  echo "RUNNER_UID=$(id -u "$RUNNER_USER")"
  echo "RUNNER_GID=$(id -g "$RUNNER_USER")"
  echo "PROVIDER_UID=$(id -u "$PROVIDER_USER")"
  echo "PROVIDER_GID=$(id -g "$PROVIDER_USER")"
  echo "MODEL_UID=$(id -u "$MODEL_USER")"
  echo "MODEL_DIR=$MODEL_DIR"
  echo "CGROUP_ROOT=$CGROUP"
}

run() {
  local base=$1 service=$2 config=$3
  # What follows is the network the service signs for: --dev or
  # --genesis <file> (RFC 0006 section 2), passed through unchanged.
  shift 3
  case "$RUNNER_NETWORK" in
  denied | open) ;;
  *) die "MBONGO_RUNNER_NETWORK must be denied or open" ;;
  esac
  inbound_ports
  check_policies "$base"
  echo $$ >"$CGROUP/service/cgroup.procs"
  # The same process from here to the service: its pid does not change.
  exec unshare --mount --ipc --propagation private \
    bash "$(realpath "$0")" confined "$base" "$service" "$config" "$@"
}

# Second half of `run`, in its own mount and IPC namespaces.
confined() {
  local base=$1 service=$2 config=$3
  shift 3
  private_view "$base" "$config"
  # Job directories inherit group runner from work/; 027 lets it read them.
  umask 027
  # CAP_SETUID and CAP_SETGID are what it takes to start a runner under another
  # account. The bounding set allows nothing else, and the runner keeps neither.
  exec setpriv --reuid="$PROVIDER_USER" --regid="$PROVIDER_USER" --clear-groups \
    --bounding-set=-all,+setuid,+setgid \
    --inh-caps=-all,+setuid,+setgid \
    --ambient-caps=-all,+setuid,+setgid \
    --no-new-privs \
    "$service" --config "$config" "$@"
}

case "${1:-}" in
prepare)
  [ $# = 2 ] || die "usage: $0 prepare <base>"
  prepare "$2"
  ;;
restore)
  [ $# = 2 ] || die "usage: $0 restore <base>"
  restore "$2"
  ;;
confined)
  # Only `run` starts this. Anywhere else it would hide the host from itself.
  [ "$(stat -L -c %i /proc/self/ns/mnt)" != "$(stat -L -c %i /proc/1/ns/mnt)" ] || die "use run"
  shift
  confined "$@"
  ;;
run)
  [ $# -ge 5 ] || die "usage: $0 run <base> <service> <config> --dev|--genesis <file>"
  # Everything after `run`: base, service, config, then the network arguments.
  shift
  run "$@"
  ;;
*)
  die "usage: $0 prepare|restore|run ..."
  ;;
esac
