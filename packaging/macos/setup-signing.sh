#!/bin/bash
# Create one per-user identity for local Arke development. No CA or trust changes.
set -euo pipefail
umask 077
config="$HOME/Library/Application Support/Arke/Signing"
pin="$config/identity.sha1"
keychain="$HOME/Library/Keychains/login.keychain-db"
label="Arke Local Development (local.doomsday.Arke)"
mkdir -p "$config"
if ! mkdir "$config/setup.lock"; then
    echo "Another signing setup is in progress. Check $config/setup.lock." >&2
    exit 1
fi
work=""
cleanup() {
    if [[ -n "$work" ]]; then rm -rf "$work"; fi
    rmdir "$config/setup.lock"
}
trap cleanup EXIT
if [[ -e "$pin" ]]; then
    id=$(cat "$pin")
    if [[ "$id" =~ ^[0-9A-F]{40}$ ]] && /usr/bin/security find-identity -p codesigning "$keychain" | grep -F "$id" >/dev/null; then
        echo "Already configured: $id"
        exit 0
    fi
    echo "The pinned identity is unavailable. Restore it before rebuilding." >&2
    exit 1
fi
if /usr/bin/security find-certificate -c "$label" "$keychain" >/dev/null 2>&1; then
    echo "A certificate with the Arke label exists. Check Keychain Access before proceeding." >&2
    exit 1
fi
work=$(mktemp -d "$config/setup.XXXXXXXX")
cat > "$work/profile" <<'PROFILE'
[req]
distinguished_name = dn
prompt = no
x509_extensions = extensions
[dn]
CN = Arke Local Development (local.doomsday.Arke)
[extensions]
basicConstraints = critical, CA:FALSE
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
subjectKeyIdentifier = hash
PROFILE
# The temporary files are private to this account. No private key in the
# repository or in the permanent configuration. Only codesign gets a key ACL.
/usr/bin/openssl req -new -x509 -newkey rsa:3072 -sha256 -days 3650 -nodes \
    -config "$work/profile" -keyout "$work/key.pem" -out "$work/cert.pem"
cat "$work/key.pem" "$work/cert.pem" > "$work/identity.pem"
id=$(/usr/bin/openssl x509 -in "$work/cert.pem" -noout -fingerprint -sha1 | cut -d= -f2 | tr -d : | tr 'a-f' 'A-F')
[[ "$id" =~ ^[0-9A-F]{40}$ ]]
/usr/bin/security import "$work/identity.pem" -k "$keychain" -f pemseq -x -T /usr/bin/codesign
printf '%s\n' "$id" > "$work/pin"
mv "$work/pin" "$pin"
echo "Pinned Arke development identity: $id"
