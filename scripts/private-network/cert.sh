#!/usr/bin/env bash
# Private network: make this machine's forwarding key and certificate (runbook section 2).
# usage: cert.sh producer <name> <SAN>   e.g. cert.sh producer producer IP:10.0.0.1
#        cert.sh follower <name>         e.g. cert.sh follower follower-a
# The .key never leaves this machine. Exchange the .pem, and check its SHA-256 by another channel.
set -euo pipefail
role=$1; name=$2; san=${3:-DNS:$2}
case $role in producer) usage=serverAuth;; follower) usage=clientAuth;; *) echo "role: producer or follower"; exit 2;; esac
[ -e "$name.key" ] && { echo "$name.key exists: refusing to overwrite"; exit 2; }
cat > "$name.cnf" <<CNF
[req]
distinguished_name = name
x509_extensions = use
prompt = no
[name]
CN = $name
[use]
basicConstraints = critical,CA:FALSE
extendedKeyUsage = $usage
subjectAltName = $san
CNF
umask 077
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 365 \
  -config "$name.cnf" -keyout "$name.key" -out "$name.pem"
chmod 600 "$name.key"; chmod 644 "$name.pem"
echo "$name.pem sha256 $(openssl x509 -in "$name.pem" -outform DER | sha256sum | cut -d' ' -f1)"
