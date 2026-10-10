#!/bin/sh
# Synthetic local-test certificates. Never install these roots in an operating system.
set -eu
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
openssl req -x509 -newkey rsa:2048 -nodes -keyout "$work/ca.key" -out ca.pem -sha256 -days 3650 -subj '/CN=Rava local transport fixture CA' -addext 'basicConstraints=critical,CA:TRUE' -addext 'keyUsage=critical,keyCertSign,cRLSign' >/dev/null 2>&1
openssl req -newkey rsa:2048 -nodes -keyout "$work/server.key" -out "$work/server.csr" -subj '/CN=provider.test' >/dev/null 2>&1
printf '%s\n' 'subjectAltName=DNS:provider.test,DNS:localhost,IP:127.0.0.1' 'basicConstraints=critical,CA:FALSE' 'keyUsage=critical,digitalSignature,keyEncipherment' 'extendedKeyUsage=serverAuth' > "$work/extensions"
openssl x509 -req -in "$work/server.csr" -CA ca.pem -CAkey "$work/ca.key" -CAcreateserial -out "$work/server.pem" -days 3650 -sha256 -extfile "$work/extensions" >/dev/null 2>&1
openssl x509 -in "$work/server.pem" -outform DER -out server.der
openssl pkcs8 -topk8 -nocrypt -in "$work/server.key" -outform DER -out server-key.der
rm -f ca.srl
