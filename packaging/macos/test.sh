#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
cargo test --locked -p arke-app --lib -- --test-threads=1 --nocapture \
    platform::macos::access::tests \
    platform::macos::spotlight::tests::spotlight_scope \
    tests::settings_search::mac_disk_access_settings \
    mac_phase5 \
    mac_live \
    the_context_menu_opens_in_a_window_of_its_own \
    the_drag_default_dropdown_shows_and_changes_the_setting \
    tests::op_pause::the_toast_pauses_and_resumes_a_running_job \
    mac_operations \
    mac_private_pasteboard \
    tests::settings_page::search_settings_need_search_this_pc \
    tests::search::ctrl_k_searches_the_whole_computer \
    platform::macos::trash::tests \
    platform::macos::volumes::tests \
    platform::macos::tests \
    texts::tests::every_text \
    settings::tests::mac_theme_survives_restart \
    settings::tests::round_trips_and_tolerates_missing_fields \
    tests::path_bar::mac_folder_navigation \
    tests::settings_search::chinese_and_english
