#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# Keep the test extension in the same Swift file to exercise private event handling.
cat crates/app/src/platform/macos/WindowSwitcher.swift packaging/macos/WindowSwitcherTests.swift > "$tmp/Test.swift"
swiftc -parse-as-library "$tmp/Test.swift" -o "$tmp/WindowSwitcherTests"
"$tmp/WindowSwitcherTests"
