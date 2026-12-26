#!/bin/bash
# Package the exact bundle validated by build.sh. Never rebuild during staging.
set -euo pipefail
cd "$(dirname "$0")/../.."
app="$PWD/target/Marke.app"
version=$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")
arch=$(lipo -archs "$app/Contents/MacOS/Marke" | tr ' ' '-')
name="Marke-$version-$arch.dmg"
stage=$(mktemp -d "$PWD/target/dmg.XXXXXXXX")
mounted=false
cleanup() {
    if $mounted; then hdiutil detach "$stage/mount" || return; fi
    rm -rf "$stage"
}
trap cleanup EXIT
codesign --verify --strict --deep "$app"
mkdir "$stage/files" "$stage/mount"
ditto "$app" "$stage/files/Marke.app"
ln -s /Applications "$stage/files/Applications"
image="$stage/$name"
hdiutil create -quiet -volname "Marke" -fs HFS+ -format UDZO -srcfolder "$stage/files" "$image"
identity=${ARKE_CODESIGN_IDENTITY:-$(cat "$HOME/Library/Application Support/Arke/Signing/identity.sha1")}
codesign --sign "$identity" --timestamp=none "$image"
codesign --verify --strict "$image"
hdiutil verify -quiet "$image"
hdiutil attach -quiet -readonly -nobrowse -mountpoint "$stage/mount" "$image"
mounted=true
codesign --verify --strict --deep "$stage/mount/Marke.app"
cmp "$app/Contents/MacOS/Marke" "$stage/mount/Marke.app/Contents/MacOS/Marke"
test "$(readlink "$stage/mount/Applications")" = /Applications
hdiutil detach -quiet "$stage/mount"
mounted=false
mv "$image" "$PWD/target/$name"
echo "$PWD/target/$name"
