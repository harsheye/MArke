#!/bin/bash
# Explicit, foreground administrator session only. No change to sudoers or the root login.
set -euo pipefail
cd "$(dirname "$0")/../.."
app="$PWD/target/Marke.app"
pin=$(cat "$HOME/Library/Application Support/Arke/Signing/identity.sha1")
[[ "$pin" =~ ^[0-9A-Fa-f]{40}$ ]] || exit 1
/usr/bin/codesign --verify --strict -R="identifier \"local.doomsday.Arke\" and certificate leaf = H\"$pin\"" "$app"
[[ ! -e "$app/Contents/MacOS/data" ]] || { echo "Portable profiles are unsupported for root sessions."; exit 1; }
if [[ ${1:-} == --check ]]; then echo "Verified Marke. No elevated process started."; exit 0; fi
echo "This runs Marke and its file operations as root. Only continue with a trusted local build."
echo "Quit Marke when finished. Leave this Terminal window open while it runs."
cd /
exec /usr/bin/sudo -k -H -u root -- /usr/bin/env -i HOME=/var/root USER=root LOGNAME=root PATH=/usr/bin:/bin:/usr/sbin:/sbin "$app/Contents/MacOS/Marke" /
