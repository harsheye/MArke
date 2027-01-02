#!/bin/bash
# Opt-in live test. Start from a regular desktop with Brave in full screen.
set -euo pipefail
cd "$(dirname "$0")/../.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
dir="$tmp/SpaceVerification.app"
mkdir -p "$dir/Contents/MacOS"
cat crates/app/src/platform/macos/WindowSwitcher.swift packaging/macos/BraveSpaceTests.swift >"$tmp/BraveHarness.swift"
swiftc -parse-as-library "$tmp/BraveHarness.swift" -o "$dir/Contents/MacOS/SpaceVerification"
cat >"$dir/Contents/Info.plist" <<'PLIST'
<plist version="1.0"><dict><key>CFBundleName</key><string>SpaceVerification</string><key>CFBundleIdentifier</key><string>local.doomsday.SpaceVerification</string><key>CFBundleExecutable</key><string>SpaceVerification</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>
PLIST
codesign -s - --force "$dir"

open -n -W --stdout "$tmp/output" --stderr "$tmp/errors" "$dir" --args --background
cat "$tmp/output" "$tmp/errors"
grep -q "^Round trip passed true$" "$tmp/output"
