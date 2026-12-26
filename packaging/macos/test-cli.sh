#!/bin/zsh -f
set -eu
cd "${0:A:h}"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/packaging/macos" "$tmp/target/Marke.app/Contents/MacOS" "$tmp/a folder"
touch "$tmp/target/Marke.app/Contents/MacOS/Marke"
chmod +x "$tmp/target/Marke.app/Contents/MacOS/Marke"
# Capture the LaunchServices arguments without opening a GUI during tests.
sed 's|exec /usr/bin/open |print -rl -- |' marke > "$tmp/packaging/macos/marke"
chmod +x "$tmp/packaging/macos/marke"
ln -s "$tmp/packaging/macos/marke" "$tmp/marke"
cd "$tmp/a folder"
expected=$(print -rl -- -a "${tmp:A}/target/Marke.app" "${PWD:A}" --args --background)
for folder in . "$PWD" "../a folder"; do
    [[ $("$tmp/marke" "$folder") == "$expected" ]] || exit 1
done
if "$tmp/marke" missing 2>/dev/null || "$tmp/marke" "$tmp/marke" 2>/dev/null || "$tmp/marke" . . >/dev/null; then
    exit 1
fi
echo "Marke CLI path and argument checks passed."
