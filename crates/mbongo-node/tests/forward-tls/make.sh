#!/usr/bin/env bash
# Makes the certificates of the forwarding tests. TEST ONLY: these keys are
# public, and must never be used by a node that anyone relies on.
#
#   bash crates/mbongo-node/tests/forward-tls/make.sh
#
# Needs OpenSSL 3.4 or later, for the fixed dates. The result is committed, so
# the tests need neither openssl nor another crate. Running it again makes new
# keys: the tests compute every fingerprint, and need no other change.
set -euo pipefail
cd "$(dirname "$0")"
rm -f ./*.pem ./*.key
# Git Bash would turn "/CN=..." into a Windows path.
export MSYS2_ARG_CONV_EXCL='*'

FROM=20260101000000Z
TO=21251231235959Z

# own NAME USAGE SAN [FROM TO] [KEY_OPTIONS...]: a certificate signed by its own key
own() {
  local name=$1 usage=$2 san=$3 from=${4:-$FROM} to=${5:-$TO}
  shift 3; shift $(( $# < 2 ? $# : 2 ))
  local key=("$@"); [ $# -gt 0 ] || key=(ec -pkeyopt ec_paramgen_curve:P-256)
  openssl req -x509 -newkey "${key[@]}" -noenc -keyout "$name.key" -out "$name.pem" \
    -subj "/CN=${CN:-$name}" -not_before "$from" -not_after "$to" \
    -addext basicConstraints=critical,CA:FALSE \
    -addext "extendedKeyUsage=$usage" -addext "subjectAltName=$san" 2>/dev/null
}

# issued NAME ISSUER: a client certificate signed by ISSUER's key
issued() {
  local name=$1 issuer=$2
  printf "%s\n" basicConstraints=critical,CA:FALSE extendedKeyUsage=clientAuth > extensions.tmp
  openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:P-256 -noenc \
    -keyout "$name.key" -subj "/CN=$name" 2>/dev/null |
    openssl x509 -req -CA "$issuer.pem" -CAkey "$issuer.key" -out "$name.pem" \
      -not_before "$FROM" -not_after "$TO" -extfile extensions.tmp 2>/dev/null
  rm extensions.tmp
}

HERE=DNS:localhost,IP:127.0.0.1
own producer serverAuth "$HERE"
# The same name as the producer, with another key.
CN=producer own impostor serverAuth "$HERE"
own producer-elsewhere serverAuth DNS:producer.invalid
own producer-expired serverAuth "$HERE" 20200101000000Z 20210101000000Z

own follower-a clientAuth DNS:follower-a
# Another algorithm: nothing in the node names one.
own follower-b clientAuth DNS:follower-b "$FROM" "$TO" ed25519
own follower-expired clientAuth DNS:follower-expired 20200101000000Z 20210101000000Z
own follower-early clientAuth DNS:follower-early 21200101000000Z "$TO"
own follower-wrong-use serverAuth DNS:follower-wrong-use
CN=follower-a own stranger clientAuth DNS:follower-a

# A private authority, which issues a follower's certificate.
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -noenc -keyout authority.key \
  -out authority.pem -subj /CN=authority -not_before "$FROM" -not_after "$TO" 2>/dev/null
issued follower-issued authority
rm authority.key
# What a listed follower can make with its own key. It is not on the list.
issued minted-by-follower-a follower-a

# What the producer trusts. The stranger is the one left out.
cat follower-a.pem follower-b.pem follower-expired.pem follower-early.pem \
  follower-wrong-use.pem authority.pem > followers.pem
echo "made $(ls ./*.pem | wc -l) certificate files and $(ls ./*.key | wc -l) keys"
