#!/bin/bash
# Verify an independently signed, changed bundle against the installed build.
set -euo pipefail
cd "$(dirname "$0")/../.."
original="$PWD/target/Marke.app"
stage=$(mktemp -d "$PWD/target/arke-sign-test.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
other="$stage/Marke.app"
cp -R "$original" "$other"
/usr/bin/plutil -replace CFBundleVersion -string "smoke-$$" "$other/Contents/Info.plist"
packaging/macos/sign.sh "$other"
requirement() { /usr/bin/codesign -dr - "$1" 2>&1 | sed -n 's/^designated => //p'; }
hash() { /usr/bin/codesign -dv --verbose=4 "$1" 2>&1 | sed -n 's/^CDHash=//p'; }
first=$(requirement "$original")
second=$(requirement "$other")
[[ -n "$first" && "$first" == "$second" ]]
[[ -n "$(hash "$original")" && -n "$(hash "$other")" && "$(hash "$original")" != "$(hash "$other")" ]]
/usr/bin/codesign --verify --strict -R="$first" "$other"
/usr/bin/codesign --verify --strict -R="$second" "$original"
echo "Different code hashes, same designated requirement: $first"
