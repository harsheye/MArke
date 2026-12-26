#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
app=target/Marke.app
codesign --verify --strict "$app"
metadata="$app/Contents/Resources/Metadata.appintents/extract.actionsdata"
for key in actions.SearchMarkeIntent actions.OpenMarkeItem entities.MarkeItem queries.MarkeQuery; do
    plutil -extract "$key" json -o - "$metadata" >/dev/null
done
symbols=$(mktemp)
trap 'rm -f "$symbols"' EXIT
nm "$app/Contents/MacOS/Marke" > "$symbols"
for symbol in start options window_switcher matches release state sync; do
    grep -q " _marke_${symbol}$" "$symbols"
done
echo "Signed bundle, action metadata and native bridge verified."
if ! codesign -dv "$app" 2>&1 | grep -Eq '^TeamIdentifier=[A-Z0-9]+$'; then
    echo "No Apple Team ID. System registration may fail." >&2
    exit 2
fi
