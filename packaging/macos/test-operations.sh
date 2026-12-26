#!/bin/bash
# Optional native integration tests. Only mount the image created by this run.
set -euo pipefail
cd "$(dirname "$0")/../.."
scratch=$(mktemp -d)
export ARKE_TEST_VOLUME="$scratch/volume"
mkdir "$ARKE_TEST_VOLUME"
cleanup() {
    if [[ "${mounted:-}" == yes ]]; then
        hdiutil detach "$ARKE_TEST_VOLUME" || return 1
    fi
    rm -f "$scratch/media.dmg"
    rmdir "$ARKE_TEST_VOLUME" 2>/dev/null || true
    rmdir "$scratch"
}
trap cleanup EXIT
hdiutil create -size 64m -fs APFS -volname "Arke-$(uuidgen)" -type UDIF "$scratch/media.dmg"
hdiutil attach -nobrowse -noautoopen -mountpoint "$ARKE_TEST_VOLUME" "$scratch/media.dmg"
mounted=yes
cargo test --locked -p arke-app --lib -- --ignored --test-threads=1 --nocapture \
    mac_operations::external_volume mac_operations::trash_and_restore
