#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
swiftc -parse-as-library crates/app/src/platform/macos/QuickSearch.swift \
    packaging/macos/QuickSearchTests.swift -o "$tmp/QuickSearchTests"
"$tmp/QuickSearchTests"
