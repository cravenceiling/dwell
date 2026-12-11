#!/usr/bin/env bash
set -euo pipefail
umask 077

work="${DWELL_RELEASE_KEYS:-$HOME/.dwell-release/macos}"
if [ -e "$work/signing.p12" ]; then
  echo "error: $work/signing.p12 exists. Releases must keep the same identity, so it isn't replaced." >&2
  exit 1
fi
mkdir -p "$work"
printf 'Writing release signing files to %s\n' "$work"
cat > "$work/cert.cnf" <<'CNF'
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = Dwell Release
[ext]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
CNF

openssl req -x509 -newkey rsa:3072 -nodes -days 3650 \
  -config "$work/cert.cnf" -keyout "$work/key.pem" -out "$work/cert.pem"
openssl rand -hex 32 | tr -d '\n' > "$work/password.txt"
# macOS security import cannot read OpenSSL's default PBES2 PKCS#12 encryption.
openssl pkcs12 -export -name 'Dwell Release' \
  -inkey "$work/key.pem" -in "$work/cert.pem" -out "$work/signing.p12" \
  -passout "file:$work/password.txt" \
  -keypbe PBE-SHA1-3DES -certpbe PBE-SHA1-3DES -macalg sha1
rm "$work/cert.cnf" "$work/key.pem"

printf '\nKeep %s in a private backup. apps/desktop/macos/release.sh signs every release with it.\n' "$work"
