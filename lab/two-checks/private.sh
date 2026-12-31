#!/usr/bin/env bash
# Laboratory only. variant, runs, expected result of every run.
set -uo pipefail
bad=0
run() {
  local ok=0 ko=0 i out why
  echo "=== $1, $2 runs, expected: $3"
  for i in $(seq "$2"); do
    out=$(cargo test -q -p mbongo-compute --all-features --locked --test "$1" -- --exact a_changed_bit_is_never_read_as_something_else --nocapture 2>&1)
    if grep -q 'test result: ok. 1 passed' <<<"$out"; then ok=$((ok+1)); why=passed
    elif grep -q 'test result: FAILED. 0 passed; 1 failed' <<<"$out"; then ko=$((ko+1)); why=$(grep -A3 'panicked at' <<<"$out" | tr '\n' ' ')
    else echo "HARNESS: no result"; tail -30 <<<"$out"; exit 2; fi
    echo "  $i: $why"
    grep 'LAB JOB' <<<"$out" | sed 's/^/     /'; sed -n '/LAB JOB/,/panicked at\|LAB served PUT/p' <<<"$out" | grep 'LAB served' | sed 's/^/     after it: /' | head -3
  done
  echo "RESULT $1: $ok passed, $ko failed of $2"
  case "$3" in passed) [ "$ok" = "$2" ] || bad=1;; failed) [ "$ko" = "$2" ] || bad=1;; esac
}
run lab_old_goodbye_in 10 failed
run lab_old_goodbye_out 10 passed
run lab_new_goodbye_in 10 passed
run lab_new_as_is 10 passed
run lab_new_mutant_accepted 5 failed
run lab_new_mutant_place 5 failed
run lab_old_as_is 20 observed
exit $bad
