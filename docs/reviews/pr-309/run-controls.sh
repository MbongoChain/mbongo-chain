#!/usr/bin/env bash
# Breaks one protection at a time and requires a test to notice.
#   bash run-controls.sh [C01 C19 ...]
# Run it from a clean checkout of the review candidate. CARGO_FLAGS is passed on.
set -uo pipefail
CANDIDATE=1d3b9d01299dff7167f98d135a538ba7fc454b19
here=$(cd "$(dirname "$0")" && pwd)
cd "$(git rev-parse --show-toplevel)" || exit 2
[ "$(git rev-parse HEAD)" = "$CANDIDATE" ] || { echo "HEAD is not $CANDIDATE"; exit 2; }
git diff --quiet HEAD || { echo "the checkout has changes"; exit 2; }
trap 'git checkout -q -- crates' EXIT
[ $# -gt 0 ] || set -- $(cd "$here/controls" && ls *.patch | sed 's/.patch//')
caught=0
for id in "$@"; do
  patch="$here/controls/$id.patch"
  if ! git apply "$patch"; then echo "$id: INVALID, the patch does not apply"; continue; fi
  if [ "$id" = C18 ]; then tests=(--test tx_forwarding); filter=()
  else tests=(--bin mbongo-node); filter=(-- forward producer listener resend); fi
  out=$(cargo test --locked ${CARGO_FLAGS:-} -p mbongo-node "${tests[@]}" "${filter[@]}" 2>&1)
  git apply -R "$patch"
  # A build that fails proves nothing: the tests must have run, and one failed.
  failed=$(sed -n 's/^test \(.*\) \.\.\. FAILED$/\1/p' <<<"$out" | sed 's/.*:://' | tr '\n' ' ')
  if ! grep -q '^test result' <<<"$out"; then echo "$id: INVALID, the tests did not run"
  elif [ -n "$failed" ]; then caught=$((caught + 1)); echo "$id: CAUGHT by $failed"
  else echo "$id: NOT CAUGHT"; fi
done
echo "$caught of $# caught"
[ "$caught" = $# ]
