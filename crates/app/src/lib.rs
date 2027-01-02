// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


#![cfg_attr(
    test,
    expect(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::unwrap_in_result,
        clippy::panic,
        reason = "a failing test should stop right there"
    )
)]
#![cfg_attr(target_family = "wasm", feature(fs_set_times))]

#[macro_use]
mod texts;
#[macro_use]
mod plural;

use arke_ui::{
    a11y, chrome, components, file_art, keynav, motion, popup, reorder, scrollbar, slider,
    splitter, text_input, theme,
};

mod api;
mod api_host;
mod app_windows;
mod archive_password;
mod ask;
mod assets;
mod bench;
mod bench_index;
mod bench_list;
mod brand;
mod build_info;
mod caption;
#[cfg(windows)]
mod check_listing;
mod child_hosts;
mod cli;
#[cfg_attr(
    all(not(windows), not(test)),
    expect(dead_code, reason = "cloud sync roots are registered with Windows")
)]
mod cloud_places;
mod commands;
mod crashlog;
mod custom_commands;
#[cfg(feature = "demo-devices")]
mod demo_phone;
mod disk_turns;
mod drive_check;
mod drive_looks;
mod droppable;
mod explorer;
mod external;
mod file_icons;
mod finish_first;
mod folder_icon;
mod folder_views;
mod follow_settings;
mod frame_probe;
mod fresh_redraw;
mod global_hotkey;
mod global_search;
mod home;
#[cfg(windows)]
mod host_pipe;
mod instance;
mod json_store;
mod key_reorder;
mod known_places;
mod layout;
#[cfg(windows)]
mod legacy_tools;
mod localized;
mod low_memory;
mod media;
mod media_budget;
mod menu_entries;
mod menu_layout;
mod menu_names;
mod menu_order;
mod menu_pin_looks;
mod menu_rows;
mod net_dialog;
mod net_space;
mod onboarding;
mod op_center;
mod op_news;
mod op_queue;
mod open_request;
mod page_filter;
mod palette;
#[cfg(windows)]
mod phone_host;
use platform::paths;
mod pick_file;
mod place_names;
mod platform;
mod prefs;
mod press_guard;
mod properties;
mod quick_access;
mod recent_watch;
mod recycle_bin;
mod redraw;
mod remote_shell;
mod resident;
mod resident_service;
mod resource_growth;
mod saved_workspaces;
mod search_history;
mod session;
mod session_state;
mod settings;
mod shelf;
mod shell;
#[cfg(windows)]
mod shell_host;
mod spring;
pub(crate) const APP_NAME: &str = if cfg!(target_os = "macos") {
    "Marke"
} else {
    "Arke"
};
mod startup_wait;
mod system_look;
mod tags;
#[cfg(windows)]
mod thumb_host;
mod touch_hold;
mod tray;
mod type_facts;
mod ui_stall;
#[cfg(windows)]
mod uninstall;
mod update;
mod update_quiet;
mod update_route;
mod update_sig;
mod video_host;
#[cfg(target_family = "wasm")]
pub mod web;
mod whats_new;
mod window_place;
mod workspace;
mod workspace_icon;

#[cfg(test)]
mod tests;

rust_i18n::i18n!(
    "locales-in-texts-rs",
    fallback = "en",
    backend = texts::Packed
);

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arke_core::RealFs;
use gpui::{App, QuitMode};
use gpui_platform::application;

use crate::api_host::{run_api_cli, start_api};
use crate::app_windows::open_explorer;
use crate::assets::Assets;
use crate::bench::Bench;
use crate::child_hosts::{
    prewarm_shell_host, run_overlay_host, run_phone_host, run_shell_host, run_thumb_host,
    run_video_host,
};
use crate::cli::{Args, BenchArg, edit_label, parse_args, text_args};
use crate::explorer::Services;
use crate::follow_settings::{
    follow_autostart_setting, follow_drive_removals, follow_jump_list, follow_language_setting,
    follow_menu_learning, follow_pin_identity, follow_start_menu_setting, follow_takeover_setting,
    follow_update_route, follow_win_e_hook, start_type_names,
};
use crate::instance::{OpenRequest, Page, Request};
use crate::open_request::{
    bring_forward_to_search, note_launch, open_target, search_computer, shell_window, unix_ms_now,
};
use crate::platform::SystemShell;
use crate::resident_service::{HandOff, hand_off, quit_with_last_window, start_resident_service};
use crate::tray::install_tray;
use crate::window_place::use_mica;
use arke_core::takeover::Target;

#[cfg(any(windows, target_os = "linux"))]
pub(crate) const INDEXD_ARG: &str = "--indexd";

pub fn run() -> std::process::ExitCode {
    text_input::set_edit_labels(edit_label);
    let args = text_args();
    #[cfg(not(windows))]
    if let Some(code) = platform::sys::admin_helper(&args) {
        return code;
    }
    if args.get(1).map(String::as_str) == Some(cli::VERSION_ARG) {
        return cli::print_version();
    }
    #[cfg(any(windows, target_os = "linux"))]
    if args.get(1).map(String::as_str) == Some(INDEXD_ARG) {
        return arke_indexd::cli::run(args[2..].to_vec(), Some(INDEXD_ARG));
    }
    #[cfg(windows)]
    if args.get(1).map(String::as_str) == Some(uninstall::ARG) {
        rust_i18n::set_locale(&platform::sys::ui_locale());
        return uninstall::run_cli(&args[2..]);
    }
    #[cfg(windows)]
    if args.get(1).map(String::as_str) == Some(check_listing::ARG) {
        return check_listing::run(std::env::args_os().skip(2));
    }
    if args.get(1).map(String::as_str) == Some(api::ARG) {
        let json = match args.get(2).map(String::as_str) {
            Some("-") => {
                let mut bytes = Vec::new();
                if let Err(err) = std::io::Read::read_to_end(&mut std::io::stdin(), &mut bytes) {
                    log::warn!("reading the API request from stdin failed: {err}");
                }
                api::stdin_text(&bytes)
            }
            other => {
                let raw = platform::sys::raw_command_line();
                api::command_line_request(other.unwrap_or_default(), &raw)
            }
        };
        return run_api_cli(json.trim());
    }
    if let Some(code) = platform::sys::run_helper(&args) {
        return code;
    }
    let mut args = parse_args();
    let asked = args.path.as_deref().filter(|_| !args.own_place);
    if let Some(target) = asked.and_then(Path::to_str) {
        #[cfg(target_os = "linux")]
        let route = arke_core::takeover::route_desktop_uri(target)
            .unwrap_or_else(|| arke_core::takeover::route_argument(target));
        #[cfg(not(target_os = "linux"))]
        let route = arke_core::takeover::route_argument(target);
        match route {
            arke_core::takeover::Route::Explorer(target) => {
                hand_to_explorer(&target);
                return std::process::ExitCode::SUCCESS;
            }
            arke_core::takeover::Route::Arke(Target::Home) if !settings::home_opens_arke() => {
                hand_to_explorer(target);
                return std::process::ExitCode::SUCCESS;
            }
            arke_core::takeover::Route::Arke(Target::Home) => {
                args.path = None;
            }
            arke_core::takeover::Route::Arke(Target::RecycleBin) => {
                args.path = None;
                args.page = Some(Page::RecycleBin);
            }
            arke_core::takeover::Route::Arke(Target::Folder(folder))
                if arke_core::site::off_disk(&folder) =>
            {
                args.path = Some(folder);
            }
            arke_core::takeover::Route::Arke(Target::Folder(_)) => {}
        }
    }
    if args.restore_explorer {
        return if platform::takeover::restore_cli() {
            std::process::ExitCode::SUCCESS
        } else {
            std::process::ExitCode::FAILURE
        };
    }
    if args.bench == Some(BenchArg::Index) {
        return bench_index::run(args.bench_out.as_deref());
    }
    if args.bench == Some(BenchArg::List) {
        return bench_list::run(args.path.as_deref(), args.bench_out.as_deref());
    }
    app_main(args);
    std::process::ExitCode::SUCCESS
}

fn hand_to_explorer(target: &str) {
    match open_request::hand_back(target) {
        arke_core::takeover::Repeat::Go => {
            platform::sys::open_in_explorer(target);
        }
        arke_core::takeover::Repeat::Stop { first } => {
            if first {
                crashlog::init();
                log::warn!("folder handler: {}", open_request::stopped_text(target));
                crashlog::flush(Duration::from_millis(200));
            }
        }
    }
}

#[cfg(windows)]
fn hand_over_print_server(path: &Path) {
    std::thread::scope(|scope| {
        let ask = || {
            let probe = platform::sys::SystemNetProbe;
            open_request::hand_over_print_server(&probe, path, hand_to_explorer);
        };
        let _ = scope.spawn(ask).join();
    });
}

#[expect(
    clippy::too_many_lines,
    reason = "Startup order (args, handoff to the resident process, window, settings-driven pieces) reads best top to bottom in one place"
)]
fn app_main(mut args: Args) {
    if run_shell_host()
        || run_thumb_host()
        || run_video_host()
        || run_phone_host()
        || run_overlay_host()
    {
        return;
    }
    let shift_started = args.path.is_none()
        && args.page.is_none()
        && args.search.is_none()
        && platform::sys::shift_down();
    update::wait_for_previous(&text_args());
    let started_at = Instant::now();
    if !args.background {
        explorer::mark_process_start(started_at);
    }
    let launched_unix_ms = unix_ms_now();
    crashlog::init();
    platform::sys::take_taskbar_identity();
    platform::sys::refresh_ui_settings();
    rust_i18n::set_locale(&platform::sys::ui_locale());
    theme::set_mica_available(use_mica());
    let _ = update::package_manager();
    arke_core::fs::mark_ui_thread();
    arke_core::archive::set_free_space(platform::sys::free_space);
    #[cfg(windows)]
    arke_core::fs::set_windows_share_check(platform::sys::is_windows_share);

    if let Some(path) = &args.path
        && !arke_core::site::off_disk(path)
        && let Ok(abs) = std::path::absolute(path)
    {
        args.path = Some(abs);
    }
    #[cfg(target_os = "macos")]
    let introduce_access = (!cfg!(marke_intents) || platform::macos::access::root())
        && platform::macos::access::needs_intro(
            args.background || args.embedding || args.quit,
            args.window_bench().is_some(),
        );
    #[cfg(not(target_os = "macos"))]
    let introduce_access = false;
    if !introduce_access {
        args.path = args.path.take().map(open_request::into_archive);
    }

    if args.quit {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        match instance::quit_resident_of(&exe, Duration::from_secs(10)) {
            instance::Quit::Gone => log::info!("--quit: resident Arke gone"),
            instance::Quit::StillRunning => log::info!("--quit: resident Arke still running"),
            instance::Quit::OtherCopy(other) => log::info!(
                "--quit: the resident Arke is another copy ({}), left running",
                other.display()
            ),
        }
        return;
    }
    #[cfg(windows)]
    if platform::sys::too_old_for_windows() {
        log::error!("this Windows is too old for Arke's windows");
        if !args.background && !args.embedding {
            uninstall::message_box(&t!("start.too_old"), false, true);
        }
        crashlog::flush(Duration::from_millis(200));
        return;
    }
    if !args.embedding && platform::sys::restart_unguarded(settings::redirection_guard_by_policy) {
        crashlog::flush(Duration::from_millis(200));
        return;
    }
    if !args.embedding && platform::sys::restart_outside_setup(args.from_setup) {
        crashlog::flush(Duration::from_millis(200));
        return;
    }
    let admin = if args.embedding {
        platform::sys::ElevationPlan::Normal
    } else {
        platform::sys::elevation_plan()
    };
    let elevated = admin != platform::sys::ElevationPlan::Normal;
    let relaunch_tried = elevated && !instance::resident_exists();
    if relaunch_tried && platform::sys::start_unelevated(admin) {
        crashlog::flush(Duration::from_millis(200));
        return;
    }
    let linger = shell_window(&args);
    let listener = if cfg!(marke_intents) && args.background && !args.embedding {
        None
    } else if args.background || args.embedding {
        match instance::listen() {
            Some(_) if elevated => return,
            Some(listener) => Some(listener),
            None if args.embedding => {
                platform::takeover::forward_until_idle();
                return;
            }
            None => return,
        }
    } else if args.resident || args.quit {
        let request = if args.quit {
            Request::Quit
        } else if let Some(text) = &args.search {
            Request::Search(text.clone())
        } else {
            Request::Open(OpenRequest {
                path: args.path.clone(),
                bench: args.window_bench(),
                bench_out: args.bench_out.clone(),
                launched_unix_ms,
                page: args.page,
                new_window: args.new_window || shift_started,
                from_handler: false,
            })
        };
        match hand_off(&request) {
            HandOff::Done => {
                #[cfg(windows)]
                if let Some(server) = args.path.as_deref() {
                    hand_over_print_server(server);
                }
                if let Some(linger) = linger {
                    linger.wait();
                }
                return;
            }
            outcome if elevated => {
                drop(outcome);
                if !relaunch_tried && platform::sys::start_unelevated(admin) {
                    crashlog::flush(Duration::from_millis(200));
                    return;
                }
                None
            }
            HandOff::BecomeResident(listener) => Some(listener),
            HandOff::Standalone => None,
        }
    } else {
        None
    };
    if args.quit {
        log::info!("no resident Arke running");
        return;
    }

    let background = args.background || args.embedding;
    let bench = args
        .window_bench()
        .map(|mode| Bench::new(mode, args.bench_out));
    let start_path = args.path;
    let start_page = args.page;
    let start_new_window = args.new_window;
    let start_search = args.search;
    let resident = listener.is_some();
    let ahead = start_path
        .as_deref()
        .filter(|_| !introduce_access && !background && bench.is_none())
        .and_then(explorer::ahead::ColdStart::begin);
    if resident && bench.is_none() && platform::takeover::registration_allowed() {
        let _ = platform::takeover::serve();
    }
    log::info!(
        "{}",
        if resident {
            "resident mode"
        } else {
            "standalone mode"
        }
    );
    if arke_core::fs::old_listing() {
        log::info!("ARKE_OLD_LISTING is set: folders are listed as before 0.14");
    }
    ui_stall::start();

    let app = application()
        .with_assets(Assets)
        .with_quit_mode(QuitMode::Explicit);
    #[cfg(marke_intents)]
    let app = if background && !platform::macos::access::root() {
        app.with_windowing(gpui::WindowingRequest::Headless)
    } else {
        app
    };
    #[cfg(marke_intents)]
    platform::macos::intents::install_viewer();
    let launch = move |cx: &mut App| {
        #[cfg(target_os = "macos")]
        let start_path = if introduce_access {
            start_path.map(open_request::into_archive)
        } else {
            start_path
        };
        if elevated && !resident {
            cx.set_global(explorer::AdminAlone);
        }
        start_type_names(cx);
        platform::sys::sync_ui_settings(cx);
        components::set_snap_to_default(
            cx,
            components::SnapToDefault {
                enabled: platform::sys::snap_to_default_button,
                move_to: platform::sys::move_cursor_to,
            },
        );
        frame_probe::init();
        let store = settings::SettingsStore::init(
            if bench.is_some() {
                None
            } else {
                settings::default_path()
            },
            cx,
        );
        commands::init(&store, cx);
        #[cfg(target_os = "macos")]
        platform::macos::menus(cx);
        folder_views::FolderViewStore::init(
            if bench.is_some() {
                None
            } else {
                folder_views::default_path()
            },
            cx,
        );
        search_history::SearchHistory::init(
            if bench.is_some() {
                None
            } else {
                search_history::default_path()
            },
            cx,
        );
        saved_workspaces::WorkspaceStore::init(
            if bench.is_some() {
                None
            } else {
                saved_workspaces::default_path()
            },
            cx,
        );
        shelf::ShelfStore::init(
            if bench.is_some() {
                None
            } else {
                shelf::default_path()
            },
            cx,
        );
        follow_language_setting(&store, cx);
        follow_update_route(&store, cx);
        let remotes = remote_shell::start(&store, cx);
        let system: Arc<dyn shell::Shell> = Arc::new(SystemShell);
        let archives = remote_shell::start_archives(Arc::clone(&system), &remotes, cx);
        let files = arke_remote::RoutingFs::new(Arc::new(RealFs), Arc::clone(&remotes));
        let shell = remote_shell::RemoteShell::new(system, Arc::clone(&remotes));
        let listed = Arc::clone(&archives);
        let services = Services {
            fs: Arc::new(files.with_archives(listed)),
            shell: Arc::new(shell.with_archives(archives)),
            remotes,
        };
        if bench.is_some() {
            tags::TagStore::init(None, None, cx);
        } else {
            let disk = (Arc::clone(&services.fs), Arc::clone(&services.shell));
            tags::TagStore::init(tags::default_path(), Some(disk), cx);
        }
        let api_queue = start_api(cx, &services);
        if bench.is_none() {
            follow_drive_removals(cx, &services);
            recycle_bin::follow_bin_held(Arc::clone(&services.shell), Arc::clone(&services.fs), cx);
        }
        if resident && bench.is_none() {
            install_tray(cx, &services, &store);
            follow_autostart_setting(&store, &services, cx);
            follow_takeover_setting(&store, &services, cx);
            follow_win_e_hook(&store, &services, cx);
        }
        if bench.is_none() {
            let services = services.clone();
            global_hotkey::follow(
                &store,
                std::rc::Rc::new(global_hotkey::SystemBackend),
                move |cx| bring_forward_to_search(cx, &services),
                cx,
            );
        }
        if bench.is_none() {
            platform::takeover::follow_registration(&store, resident, cx);
        }
        if bench.is_none() {
            follow_jump_list(&store, cx);
            follow_menu_learning(&store, cx);
            follow_start_menu_setting(&store, &services, cx);
            follow_pin_identity(&store, &services, cx);
        }
        if bench.is_none() {
            global_search::GlobalSearch::init(
                Arc::clone(&services.fs),
                Arc::clone(&services.shell),
                global_search::Roots::LocalDrives,
                global_search::default_cache_path(),
                cx,
            );
        }
        if bench.is_none() {
            let cleaned = ask::on_thread("update-cleanup", move || {
                let pending = update::clean_up_old();
                if pending.is_some() {
                    update_quiet::probe_install_folder();
                }
                pending
            });
            update_quiet::mark_resident(resident, background);
            if resident {
                platform::takeover::take_name_back();
            }
            cx.on_app_quit(|cx| {
                platform::takeover::give_back_on_quit(update_quiet::quit_reason(), cx);
                update_quiet::on_quit(cx);
                platform::sys::before_quit();
                crashlog::flush(Duration::from_millis(200));
                async {}
            })
            .detach();
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(15))
                    .await;
                if let Some(Some(file)) = cleaned.await {
                    cx.update(|cx| update_quiet::restore(file, cx));
                }
                loop {
                    cx.update(update::auto_check);
                    cx.background_executor()
                        .timer(Duration::from_secs(3600))
                        .await;
                }
            })
            .detach();
        }
        let benchmarking = bench.is_some();
        finish_first::init(services.clone(), cx);
        #[cfg(marke_intents)]
        let mac_session = !benchmarking && !platform::macos::access::root();
        #[cfg(not(marke_intents))]
        let mac_session = false;
        #[cfg(marke_intents)]
        if mac_session {
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    if platform::macos::intents::ServiceMode::current(cx).resident() {
                        cx.set_activation_policy(gpui::ActivationPolicy::Accessory);
                    } else {
                        update_quiet::quit(update_quiet::QuitReason::User, cx);
                    }
                }
            })
            .detach();
        }
        if !mac_session {
            quit_with_last_window(resident, cx);
        }
        if !background && bench.is_none() {
            note_launch(start_path.as_deref(), start_page, start_new_window);
        }
        if let Some(ahead) = &ahead {
            ahead.hand_to(cx);
        }
        let first_window_opened = if background {
            true
        } else if let Some(page) = start_page {
            open_target(cx, &services, page.target(), &[], None)
        } else {
            open_explorer(cx, &services, start_path, bench, started_at)
        };
        explorer::ahead::end(cx);
        if !first_window_opened && !resident {
            cx.quit();
            return;
        }
        #[cfg(marke_intents)]
        if !benchmarking {
            platform::macos::intents::start(cx, services.clone());
        }
        if let Some(text) = start_search.filter(|_| first_window_opened) {
            search_computer(cx, text);
        }
        if let Some(listener) = listener {
            start_resident_service(cx, listener, services, api_queue);
            resident::watch(cx);
            if background {
                resident::enter(cx);
            }
        }
        if !benchmarking {
            low_memory::watch(cx);
            prewarm_shell_host();
            platform::sys::warm_up_recycle_bin();
            let settings = &settings::SettingsStore::global(cx).read(cx).settings;
            let own = custom_commands::keys(&settings.commands).into_iter();
            let mut pinned = settings.menu_pinned.clone();
            pinned.extend(own.map(str::to_owned));
            let _ = std::thread::Builder::new()
                .name("menu-icons-load".into())
                .spawn(move || {
                    menu_pin_looks::load(&pinned);
                    menu_rows::load();
                });
        }
        if !background {
            cx.activate(true);
        }
    };
    #[cfg(marke_intents)]
    app.on_reopen(|cx| {
        if cx.windows().is_empty() {
            platform::macos::intents::reopen();
        }
    });
    app.run(move |cx: &mut App| {
        #[cfg(target_os = "macos")]
        if introduce_access {
            cx.activate(true);
            cx.spawn(async move |cx| {
                let quit = platform::macos::access::introduce();
                cx.update(move |cx| {
                    if quit {
                        cx.quit();
                    } else {
                        launch(cx);
                    }
                });
            })
            .detach();
            return;
        }
        launch(cx);
    });
}
