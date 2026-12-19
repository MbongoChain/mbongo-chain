#!/usr/bin/env bash
# On a disposable machine only: what Computer A would do. G3 in service (provider, verifier, gateway), then the final combined
# stack of #356 and #357 in its place, then back to G3, then the final stack again. A real question at each step. As root:
#   rehearse-final.sh <G3 checkout> <G3 programs> <final checkout> <final programs> <engine dir> <model file>
set -euo pipefail
OLD=$1 OLDP=$2 NEW=$3 NEWP=$4 ENGINE=$5 MODEL=$6 SHA=3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597
W=$(mktemp -d) B=/srv/mbongo V=/srv/mbongo-verifier BACK=/opt/mbongo/before-private G=$W/gateway
CHAIN=0x2fd700acc09b3d1752ca6fe21e7d6f4844917c5a9fcd41a34fe1d13d7deed1a4
step() { printf '\n== %s\n' "$*"; }
fail() { echo "FAIL: $*" >&2; journalctl --no-pager -n 30 -t mbongo-provider -t mbongo-verifier >&2; tail -20 "$W"/*.log >&2; exit 1; }
"$NEWP/mbongo-node" --dev --producer --block-time 1 --no-mdns --data-dir "$W/node" >"$W/node.log" 2>&1 &
NODEPID=$!; GW=; trap 'kill $NODEPID ${GW:-} 2>/dev/null || true' EXIT
for i in $(seq 60); do curl -sf http://127.0.0.1:8080/status >/dev/null && break; sleep 1; done
printf 'aa%.0s' $(seq 32) >"$W/client.key"

step "G3 in service, from its own scripts"
P=$OLD/scripts/provider/mbongo-provider.sh VS=$OLD/scripts/verification/mbongo-verifier.sh
MBONGO_INBOUND_ALLOW=22 bash $P install "$OLDP"
bash $P model "$ENGINE" "$MODEL" $SHA qwen3-4b-instruct-2507-q4_k_m >"$W/model.txt"; grep -q "can be computed again" "$W/model.txt" || fail "environment"
EXECUTOR=$(bash $P configure http://127.0.0.1:9944/rpc http://127.0.0.1:8080 --dev | sed -n 's/^EXECUTOR=//p')
MBONGO_MVP_EXECUTOR_KEY_FILE=$B/keys/executor.key "$OLDP/mvp_service" --dev fund-executor --funder-key-file "$W/client.key" >/dev/null
bash $P start >/dev/null
bash $VS install "$OLDP" "$ENGINE" "$MODEL" >/dev/null
VERIFIER=$(bash $VS configure http://127.0.0.1:9944/rpc http://127.0.0.1:8080 --dev | sed -n 's/^VERIFIER=//p')
bash $VS start >/dev/null || fail "verifier"
CLIENT=$("$OLDP/mbongo_verifier" identity --key-file "$W/client.key")
bash $P allow $CLIENT gateway >/dev/null; bash $VS allow $CLIENT gateway >/dev/null
grep -q private_bind $B/provider.json && fail "G3 has no private_bind"
mkdir -p $G
echo "{\"chain_id\":\"$CHAIN\",\"genesis\":null,\"rpc_url\":\"http://127.0.0.1:9944/rpc\",\"rest_url\":\"http://127.0.0.1:8080\",\"explorer_url\":null,\"port\":8750,\"programs\":\"$OLDP\",\"local_provider\":false,\"client_key_file\":\"$W/client.key\"}" >$G/chat.json
echo "{\"providers\":[{\"name\":\"Isolated\",\"executor\":\"$EXECUTOR\",\"url\":\"http://127.0.0.1:8760\",\"client_key_file\":\"$W/client.key\"}]}" >$G/providers.json
echo "{\"name\":\"V\",\"address\":\"$VERIFIER\",\"url\":\"http://127.0.0.1:8780\",\"client_key_file\":\"$W/client.key\",\"operator\":null,\"automatic\":false}" >$G/verifier.json
ACCESS=$(node $OLD/mbongo-chat/admin.mjs $G user add Ada --providers Isolated | tail -1)
gateway() { [ -n "${GW:-}" ] && { kill $GW; wait $GW 2>/dev/null || true; }; sed -i "s#\"programs\":\"[^\"]*\"#\"programs\":\"$2\"#" $G/chat.json
  node $1/mbongo-chat/start.mjs $G >>"$W/gateway.log" 2>&1 & GW=$!
  for i in $(seq 60); do curl -sf http://127.0.0.1:8750/ >/dev/null && return; sleep 1; done; fail "gateway"; }
ordinary() { # a request through the page's API, with its verification
  local r; r=$(curl -s -m 300 http://127.0.0.1:8750/v1/chat/completions -H "authorization: Bearer $ACCESS" -H 'content-type: application/json' \
    -d '{"model":"qwen3-4b-instruct-2507-q4_k_m","provider":"Isolated","temperature":0,"max_tokens":8,"messages":[{"role":"user","content":"What is the capital of Kenya? One word."}]}')
  echo "$r" | node -e 'const r=JSON.parse(require("fs").readFileSync(0));if(r.mbongo?.status!=="verified")process.exit(1);console.log("  ordinary request: "+r.choices[0].message.content+", receipt verified")' || fail "ordinary request: $r"; }
gateway $OLD $OLDP
ordinary
curl -s -m3 -H "authorization: Bearer $ACCESS" http://127.0.0.1:8750/v1/mbongo/private/x | grep -q "No such route" || fail "G3 has a private route"
mkdir -p $W/c; printf '%s' "$ACCESS" >$W/c/gateway.key
echo "{\"gateway_url\":\"http://127.0.0.1:8750\",\"gateway_key_file\":\"gateway.key\",\"executor\":\"$EXECUTOR\",\"verifier\":\"$VERIFIER\",\"chain_id\":\"$CHAIN\",\"genesis\":null,\"rpc_url\":\"http://127.0.0.1:9944/rpc\",\"rest_url\":\"http://127.0.0.1:8080\",\"programs\":\"$NEWP\"}" >$W/c/private.json
ACCOUNT=$(node $NEW/mbongo-chat/private.mjs $W/c account)
MBONGO_MVP_EXECUTOR_KEY_FILE=$W/c/consumer.key "$NEWP/mvp_service" --dev fund-executor --funder-key-file "$W/client.key" >/dev/null
bash $P allow $ACCOUNT consumer >/dev/null; bash $VS allow $ACCOUNT consumer >/dev/null
private() { # <expected exit>
  local code=0; echo "What is the capital of Kenya? One word." | node $NEW/mbongo-chat/private.mjs $W/c ask --max-tokens 5 --temperature 0 >$W/answer 2>$W/err || code=$?
  echo "  private request: exit $code, $(tail -1 $W/err)"; [ "$code" = "$1" ] || fail "private request: expected exit $1"; }
private 1; grep -q PRIVATE_GATEWAY_REFUSED $W/err || fail "G3 did not refuse a private request"
print() { (cd $B && sha256sum bin/provider_service provider.json keys/*.key consumers.json; cd $V && sha256sum bin/mbongo_verifier verifier.json keys/verifier.key consumers.json; sha256sum $G/chat.json $G/users.json $G/providers.json $G/verifier.json) | sha256sum | cut -c1-16; }
BEFORE=$(print); echo "  state $BEFORE"

deploy() { # the procedure for Computer A
  mkdir -p "$(dirname $BACK)"; mkdir $BACK $BACK/provider $BACK/verifier $BACK/gateway
  cp -a $B/bin/provider_service $B/provider.json $BACK/provider/
  cp -a $V/bin/mbongo_verifier $V/verifier.json $BACK/verifier/
  cp -a $G/providers.json $G/verifier.json $G/chat.json $BACK/gateway/
  [ "$(find $BACK -type f | wc -l)" = 7 ] || fail "the backup has $(find $BACK -type f | wc -l) files, not 7"
  systemctl stop mbongo-provider mbongo-verifier
  install -m 0755 $NEWP/provider_service $B/bin/provider_service; install -m 0755 $NEWP/mbongo_verifier $V/bin/mbongo_verifier
  $B/bin/node -e 'const f=process.argv[1],c=JSON.parse(require("fs").readFileSync(f));c.private_bind=process.argv[2];require("fs").writeFileSync(f,JSON.stringify(c,null,2)+"\n")' $B/provider.json 127.0.0.1:8762
  $B/bin/node -e 'const f=process.argv[1],c=JSON.parse(require("fs").readFileSync(f));c.private_bind=process.argv[2];require("fs").writeFileSync(f,JSON.stringify(c,null,2)+"\n")' $V/verifier.json 127.0.0.1:8782
  systemctl start mbongo-provider mbongo-verifier; ready
  gateway $NEW $NEWP
  node $NEW/mbongo-chat/admin.mjs $G provider private Isolated http://127.0.0.1:8762 >/dev/null
  node $NEW/mbongo-chat/admin.mjs $G verifier private http://127.0.0.1:8782 >/dev/null; }
rollback() {
  [ "$(find $BACK -type f | wc -l)" = 7 ] || fail "no complete backup to roll back to"
  systemctl stop mbongo-provider mbongo-verifier
  install -m 0755 $BACK/provider/provider_service $B/bin/provider_service; install -m 0755 $BACK/verifier/mbongo_verifier $V/bin/mbongo_verifier
  cp -a $BACK/provider/provider.json $B/; cp -a $BACK/verifier/verifier.json $V/; cp -a $BACK/gateway/providers.json $BACK/gateway/verifier.json $BACK/gateway/chat.json $G/
  rm -r $BACK; systemctl start mbongo-provider mbongo-verifier; ready
  gateway $OLD $OLDP; }
ready() { for i in $(seq 120); do curl -sf http://127.0.0.1:8760/v1/capabilities >/dev/null && curl -s -o /dev/null http://127.0.0.1:8780/ && return; sleep 1; done; fail "not back"; }
closed() { for p in 8762 8782; do curl -s -m 2 -o /dev/null http://127.0.0.1:$p/ && fail "port $p is open"; done; true; }

step "the final stack in place: private requests answered, ordinary ones too"
deploy
private 0; grep -q REPRODUCED $W/err || fail "not reproduced"
ordinary
step "rollback to G3: every file as before, the relay gone, ordinary requests answered"
rollback
[ "$(print)" = "$BEFORE" ] || fail "the rollback is not the state of before"
echo "  state $(print), as before"; closed
private 1; grep -q PRIVATE_GATEWAY_REFUSED $W/err || fail "a private request after the rollback"
ordinary
step "the final stack again"
deploy
private 0
ordinary
echo; echo "FINAL STACK DEPLOYMENT REHEARSAL: PASS"
