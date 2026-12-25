#!/bin/bash
# Creates or reuses a local self-signed macOS Code Signing certificate in the user's login keychain
# and prints `export APPLE_SIGNING_IDENTITY=...` so local `scripts/sign-adhoc-macos.sh` builds keep
# a stable code-signing identity and preserve macOS TCC grants (Microphone, Speech Recognition,
# Accessibility, Screen Recording) across rebuilds.
#
# Usage:
#   scripts/macos/make-dev-signing-cert.sh [cert-name]
#   eval "$(scripts/macos/make-dev-signing-cert.sh)"
set -euo pipefail

if [ "$(uname -s)" != "Darwin" ]; then
  echo "make-dev-signing-cert: macOS only (requires Security.framework keychain + codesign)" >&2
  exit 1
fi

CERT_NAME="${1:-${ORBYN_DEV_CERT_NAME:-Orbyn Local Dev}}"
if [[ -z "$CERT_NAME" || "$CERT_NAME" =~ [[:cntrl:]] ]]; then
  echo "make-dev-signing-cert: certificate name must be non-empty and must not contain control characters or newlines." >&2
  exit 1
fi

KEYCHAIN="${HOME}/Library/Keychains/login.keychain-db"
if [ ! -f "$KEYCHAIN" ]; then
  KEYCHAIN="${HOME}/Library/Keychains/login.keychain"
fi

if security find-identity -v -p codesigning "$KEYCHAIN" 2>/dev/null | grep -Fq "\"${CERT_NAME}\""; then
  echo "# Reusing existing macOS Code Signing certificate \"${CERT_NAME}\" in ${KEYCHAIN}" >&2
  printf 'export APPLE_SIGNING_IDENTITY=%q\n' "$CERT_NAME"
  exit 0
fi

TMPDIR_WORK="$(mktemp -d)"
trap 'rm -rf "$TMPDIR_WORK"' EXIT

CONF="${TMPDIR_WORK}/cert.cnf"
KEY="${TMPDIR_WORK}/key.pem"
CRT="${TMPDIR_WORK}/cert.pem"
P12="${TMPDIR_WORK}/cert.p12"
P12_PASS="$(openssl rand -hex 16)"

cat > "$CONF" <<EOF
[req]
distinguished_name = req_distinguished_name
x509_extensions = v3_codesign
prompt = no

[req_distinguished_name]
CN = ${CERT_NAME}

[v3_codesign]
basicConstraints = critical,CA:FALSE
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,codeSigning
subjectKeyIdentifier = hash
EOF

openssl req -x509 -newkey rsa:2048 -nodes \
  -keyout "$KEY" -out "$CRT" \
  -days 3650 -config "$CONF" >/dev/null

# macOS `security import` uses legacy PKCS#12 MAC/cipher compatibility on OpenSSL 3 when available.
pkcs12_help="$(openssl pkcs12 -help 2>&1 || true)"
if [[ "$pkcs12_help" == *"-legacy"* ]]; then
  openssl pkcs12 -export -legacy -inkey "$KEY" -in "$CRT" -out "$P12" -passout "pass:${P12_PASS}" >/dev/null
else
  openssl pkcs12 -export -inkey "$KEY" -in "$CRT" -out "$P12" -passout "pass:${P12_PASS}" >/dev/null
fi

security import "$P12" -k "$KEYCHAIN" -P "$P12_PASS" -T /usr/bin/codesign -T /usr/bin/security >/dev/null
security add-trusted-cert -p codeSign -k "$KEYCHAIN" "$CRT" >/dev/null

if ! security find-identity -v -p codesigning "$KEYCHAIN" 2>/dev/null | grep -Fq "\"${CERT_NAME}\""; then
  echo "make-dev-signing-cert: certificate imported, but not yet listed as a valid codesigning identity." >&2
  echo "make-dev-signing-cert: open Keychain Access, trust \"${CERT_NAME}\" for Code Signing, then re-run." >&2
  exit 1
fi

echo "# Created and trusted macOS Code Signing certificate \"${CERT_NAME}\" in ${KEYCHAIN}" >&2
echo "# Use with: APPLE_SIGNING_IDENTITY=\"${CERT_NAME}\" scripts/sign-adhoc-macos.sh" >&2
printf 'export APPLE_SIGNING_IDENTITY=%q\n' "$CERT_NAME"
