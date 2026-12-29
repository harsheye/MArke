#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cat crates/app/src/platform/macos/SetupTour.swift packaging/macos/SetupTourTests.swift > "$tmp/Tour.swift"
swiftc -parse-as-library "$tmp/Tour.swift" -o "$tmp/TourTests"
"$tmp/TourTests"
