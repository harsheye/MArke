#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
export MARKE_INTENTS="$PWD/target/intents"
bash packaging/macos/intents.sh "$MARKE_INTENTS"
profile=debug
args=()
if [[ "${1:-}" == --release ]]; then
    profile=release-fast
    args=(--profile release-fast)
fi
cargo build --locked -p arke-app --bin arke ${args[@]+"${args[@]}"}
# Assemble away from the running app. A signing failure leaves it intact.
destination="$PWD/target/Marke.app"
stage=$(mktemp -d "$PWD/target/arke-build.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
app="$stage/Marke.app"
mkdir -p "$app/Contents/"{MacOS,Resources}
cp -R "$MARKE_INTENTS/Metadata.appintents" "$app/Contents/Resources/"
cp packaging/macos/Info.plist "$app/Contents/"
install -m 755 "target/$profile/arke" "$app/Contents/MacOS/Marke"
iconset="$stage/Arke.iconset"
mkdir -p "$iconset"
for n in 16 32 128 256 512; do
    for scale in 1 2; do
        suffix=""
        if [[ $scale = 2 ]]; then suffix="@2x"; fi
        sips -s format png -z "$((n*scale))" "$((n*scale))" crates/app/assets/brand/marke.svg --out "$iconset/icon_${n}x${n}$suffix.png" >/dev/null
    done
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/Arke.icns"
helper="$app/Contents/Library/LoginItems/MarkeLogin.app"
mkdir -p "$helper/Contents/MacOS"
cp packaging/macos/Login.plist "$helper/Contents/Info.plist"
xcrun swiftc -O -target "$(uname -m)-apple-macosx14.0" packaging/macos/Login.swift -o "$helper/Contents/MacOS/MarkeLogin"
packaging/macos/sign.sh "$app"
# Keep the existing macOS privacy identity across local rebuilds. Allow
# migration from ad hoc builds and explicit signer changes.
baseline="$destination"
if [[ ! -d "$baseline" ]]; then baseline="$PWD/target/Arke.app"; fi
if [[ -d "$baseline" && -z "${ARKE_CODESIGN_IDENTITY:-}" ]]; then
    previous=$(/usr/bin/codesign -dr - "$baseline" 2>&1 | sed -n 's/^designated => //p')
    if [[ "$previous" == *"certificate leaf"* ]]; then
        current=$(/usr/bin/codesign -dr - "$app" 2>&1 | sed -n 's/^designated => //p')
        if [[ "$previous" != "$current" ]]; then
            echo "Marke's signing identity changed. Keeping the installed app." >&2
            exit 1
        fi
        /usr/bin/codesign --verify --strict -R="$previous" "$app"
    fi
fi
if [[ -e "$destination" ]]; then
    mv "$destination" "$stage/previous.app"
fi
if ! mv "$app" "$destination"; then
    if [[ -d "$stage/previous.app" ]]; then
        mv "$stage/previous.app" "$destination" || { trap - EXIT; echo "Previous app saved at $stage/previous.app" >&2; }
    fi
    exit 1
fi
echo "$destination"
