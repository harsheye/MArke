#!/bin/bash
set -euo pipefail
export DEVELOPER_DIR="${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}"
out=$1
mkdir -p "$out"
sdk=$(xcrun --sdk macosx --show-sdk-path)
tc=$(dirname "$(dirname "$(dirname "$(xcrun --find swiftc)")")")
triple="$(uname -m)-apple-macosx14.0"
source="$PWD/crates/app/src/platform/macos/MarkeIntents.swift"
echo '["AppIntent","AppEntity","AppEnum","AppShortcutsProvider","EntityQuery","OpenIntent"]' > "$out/protocols.json"
quick="$PWD/crates/app/src/platform/macos/QuickSearch.swift"
switcher="$PWD/crates/app/src/platform/macos/WindowSwitcher.swift"
tour="$PWD/crates/app/src/platform/macos/SetupTour.swift"
printf "%s\n" "$source" "$quick" "$switcher" "$tour" > "$out/sources"
echo "$out/Marke.swiftconstvalues" > "$out/values"
xcrun swiftc -parse-as-library -O -target "$triple" -sdk "$sdk" -module-name Marke \
    -import-objc-header "$PWD/crates/app/src/platform/macos/MarkeIntents.h" -emit-object -emit-const-values -Xfrontend -const-gather-protocols-file \
    -Xfrontend "$out/protocols.json" -whole-module-optimization "$source" "$quick" "$switcher" "$tour" -o "$out/Marke.o"
xcrun appintentsmetadataprocessor --module-name Marke --sdk-root "$sdk" \
    --xcode-version "$(xcrun xcodebuild -version |awk '/Build version/{print $3}')" \
    --platform-family macOS --deployment-target 14.0 --target-triple "$triple" \
    --output "$out" --toolchain-dir "$tc" --source-file-list "$out/sources" \
    --swift-const-vals-list "$out/values" --force
test -s "$out/Metadata.appintents/extract.actionsdata"
echo "$tc/usr/lib/swift/macosx" > "$out/swiftpath"
