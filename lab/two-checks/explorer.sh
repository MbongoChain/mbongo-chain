#!/usr/bin/env bash
# Laboratory only. Run in mbongo-explorer/, after npm ci. Restores what it edits.
# OLD = the route check of dev e763c79f; NEW = the corrected one.
set -uo pipefail
export NEXT_TELEMETRY_DISABLED=1 MBONGO_RPC_URL=http://127.0.0.1:59123
git show e763c79f0de07a6f7cee1011bac92c448a11c8ca:mbongo-explorer/test/routes.mjs > test/lab-old.mjs
trap 'rm -f test/lab-old.mjs; git checkout -q -- next.config.mjs app/page.tsx' EXIT
sed -i 's|reactStrictMode: true,|reactStrictMode: true, generateBuildId: () => process.env.LAB_BUILD_ID,|' next.config.mjs
grep -q LAB_BUILD_ID next.config.mjs || { echo "HARNESS: config not edited"; exit 2; }
bad=0
# expect <name> <script> <expected FAIL lines, sorted, or "none">
expect() {
  local out fails verdict
  out=$(node "$2" 2>&1); fails=$(grep -E '^  FAIL ' <<<"$out" | sed 's/^  FAIL //' | sort | paste -sd'|'); [ -n "$fails" ] || fails=none
  grep -qE '^explorer route check (passed|FAILED)' <<<"$out" || { echo "HARNESS: the check did not finish"; tail -20 <<<"$out"; exit 2; }
  [ "$fails" = "$3" ] && verdict=AS_EXPECTED || { verdict=UNEXPECTED; bad=1; }
  echo "$verdict | $1 | failed: $fails | $(tail -1 <<<"$out")"
}
build() { LAB_BUILD_ID=$1 npm run build > /tmp/lab-build.txt 2>&1 || { echo "HARNESS: build failed"; tail -20 /tmp/lab-build.txt; exit 2; }; [ "$(cat .next/BUILD_ID)" = "$1" ] || { echo "HARNESS: build id"; exit 2; }; }
PLAIN=q7Zk_tXsW2x-Vb9LmR4eY; TPS=q7Zk_tPsW2x-Vb9LmR4eY; S="/ invents no statistics"
echo "node $(node -v)"
build $PLAIN
expect "OLD, plain id" test/lab-old.mjs none
expect "NEW, plain id" test/routes.mjs none
build $TPS
expect "OLD, id with tPs" test/lab-old.mjs "$S"
expect "NEW, id with tPs" test/routes.mjs none
[ "${1:-}" = layout ] && { LAYOUT_REQUIRE_BROWSER=1 npm run test:layout 2>&1 | tail -3; [ "${PIPESTATUS[0]}" = 0 ] || bad=1; }
sed -i 's|Latest block time (UTC)|Latest block time (UTC), TPS 12|' app/page.tsx
grep -q 'TPS 12' app/page.tsx || { echo "HARNESS: page not edited"; exit 2; }
expect_shown() { expect "$1" test/routes.mjs "$S"; }
build $TPS;   expect_shown "NEW, a TPS shown by the page, id with tPs"
build $PLAIN; expect_shown "NEW, a TPS shown by the page, plain id"
exit $bad
