#!/bin/bash
# Records this host's configuration: CPU, kernel, memory, limits, load. Read-only.
set -u
echo "== date";        date -u +%FT%TZ
echo "== uname";       uname -a
echo "== os-release";  cat /etc/os-release
echo "== virt";        systemd-detect-virt 2>&1 || true
echo "== lscpu";       lscpu
echo "== cpu models";  grep -m1 'model name' /proc/cpuinfo; grep -c ^processor /proc/cpuinfo
echo "== nproc";       nproc; nproc --all
echo "== affinity";    taskset -pc $$ 2>&1 || true
echo "== memory";      free -m; grep -E 'MemTotal|MemAvailable|SwapTotal' /proc/meminfo
echo "== disk";        df -h / "${RUNNER_TEMP:-/tmp}"
echo "== cgroup";      cat /proc/self/cgroup
cg=/sys/fs/cgroup$(cut -d: -f3 /proc/self/cgroup | head -1)
for f in cpu.max cpu.weight memory.max memory.high pids.max; do
  printf '%s %s: ' "$cg" "$f"; cat "$cg/$f" 2>/dev/null || echo absent
done
for f in cpu.max memory.max; do printf 'root %s: ' "$f"; cat /sys/fs/cgroup/$f 2>/dev/null || echo absent; done
echo "== ulimit";      ulimit -a
echo "== governor";    cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor 2>/dev/null || echo "no cpufreq"
echo "== toolchain";   rustc -vV; cargo -V; clang --version 2>&1 | head -1; ip -V; nft -v; openssl version
echo "== runner";      env | grep -E '^(RUNNER_(OS|ARCH|NAME|ENVIRONMENT)|ImageOS|ImageVersion|GITHUB_(SHA|REF|RUN_ID|RUN_ATTEMPT|JOB|WORKFLOW))=' | sort
echo "== load";        cat /proc/loadavg
echo "== top cpu";     ps -eo pid,pcpu,pmem,comm --sort=-pcpu | head -15
echo "== services";    systemctl list-units --type=service --state=running --no-pager --plain 2>/dev/null | head -40
