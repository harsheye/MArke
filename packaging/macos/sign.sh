#!/bin/bash
# Sign only a staged local Arke bundle. A missing pin must not silently change
# the application's identity on the next rebuild.
set -euo pipefail
app=${1:?Pass a staged Marke.app}
pin="$HOME/Library/Application Support/Arke/Signing/identity.sha1"
identifier="local.doomsday.Arke"
if [[ "$(/usr/bin/plutil -extract CFBundleIdentifier raw "$app/Contents/Info.plist")" != "$identifier" ]]; then
    echo "Unexpected Arke bundle identifier." >&2
    exit 1
fi
identity=${ARKE_CODESIGN_IDENTITY:-}
requirement="identifier \"$identifier\""
if [[ -z "$identity" ]]; then
    if [[ ! -r "$pin" ]]; then
        echo "Run packaging/macos/setup-signing.sh once or provide ARKE_CODESIGN_IDENTITY." >&2
        exit 1
    fi
    identity=$(cat "$pin")
    if [[ ! "$identity" =~ ^[0-9A-F]{40}$ ]]; then
        echo "Invalid Arke identity pin in $pin." >&2
        exit 1
    fi
    requirement="$requirement and certificate leaf = H\"$identity\""
fi
helper="$app/Contents/Library/LoginItems/MarkeLogin.app"
if [[ -d "$helper" ]]; then
    /usr/bin/codesign --force --timestamp=none --sign "$identity" "$helper"
    /usr/bin/codesign --verify --strict "$helper"
fi
/usr/bin/codesign --force --timestamp=none --sign "$identity" "$app"
/usr/bin/codesign --verify --strict --verbose=2 "$app"
/usr/bin/codesign --verify --strict -R="$requirement" "$app"
/usr/bin/codesign -dr - "$app"
