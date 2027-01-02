// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

use super::*;

#[gpui::test]
fn accent_hex_field_applies_complete_codes(cx: &mut TestAppContext) {
    use crate::settings::{Accent, SettingsStore};
    use gpui::Focusable;
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let (ws, cx) = setup_workspace_with(cx, fs, Arc::new(FakeShell::default()), r"C:\o");
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", loaded(r"C:\o"));
    let set = |cx: &mut VisualTestContext, accent: Accent| {
        cx.update(|_, cx| {
            SettingsStore::global(cx).update(cx, |s, cx| s.update(|st| st.accent = accent, cx));
        });
        cx.run_until_parked();
    };
    let chosen = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| SettingsStore::global(cx).read(cx).settings.accent)
    };

    set(cx, Accent::Color(0x8e_4ec6));
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.appearance"));
    assert!(cx.debug_bounds("accent-code").is_none());
    expand_card(cx, &t!("settings.custom"));
    assert!(cx.debug_bounds("accent-code").is_some());
    let input = read_settings(&ws, cx, |p, _| p.accent_input_for_test())
        .expect("settings page should have a hex field");
    assert_eq!(input.update(cx, |i, _| i.text().to_string()), "#8E4EC6");
    cx.update(|window, cx| {
        let handle = input.focus_handle(cx);
        window.focus(&handle, cx);
    });
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("#0078d");
    cx.run_until_parked();
    assert_eq!(
        chosen(cx),
        Accent::Color(0x8e_4ec6),
        "incomplete hex code should not apply"
    );
    cx.simulate_input("4");
    cx.run_until_parked();
    assert_eq!(chosen(cx), Accent::Color(0x0078d4));

    cx.simulate_keystrokes("enter");
    set(cx, Accent::Color(0x2e_8b3a));
    assert_eq!(input.update(cx, |i, _| i.text().to_string()), "#2E8B3A");
    set(cx, Accent::Arke);
    assert_eq!(input.update(cx, |i, _| i.text().to_string()), "#C2410C");
}

#[gpui::test]
fn the_settings_icons_open_their_names_while_the_pointer_rests(cx: &mut TestAppContext) {
    use std::time::Duration;
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let (ws, cx) = setup_workspace(cx, fs, r"C:\o");
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", loaded(r"C:\o"));
    cx.simulate_resize(gpui::size(gpui::px(900.), gpui::px(700.)));
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    let none = gpui::Modifiers::none();
    let nav = cx
        .debug_bounds("settings-nav")
        .expect("the categories are drawn");
    let page = gpui::point(nav.right() + gpui::px(300.), nav.center().y);
    let open = |cx: &mut VisualTestContext| cx.debug_bounds("settings-nav-flyout").is_some();

    cx.simulate_mouse_move(nav.center(), None, none);
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.simulate_mouse_move(page, None, none);
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert!(!open(cx), "passed over, not rested");

    cx.simulate_mouse_move(nav.center(), None, none);
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
    let flyout = cx
        .debug_bounds("settings-nav-flyout")
        .expect("rested: the names open");
    assert!(flyout.size.width > nav.size.width);
    assert_eq!(flyout.left(), nav.left());

    cx.simulate_mouse_move(page, None, none);
    cx.executor().advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
    assert!(!open(cx), "the pointer left");

    cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(700.)));
    cx.run_until_parked();
    let nav = cx
        .debug_bounds("settings-nav")
        .expect("the categories are drawn");
    cx.simulate_mouse_move(nav.center(), None, none);
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
    assert!(!open(cx), "the names are in the list");
}

fn squeezed_rows(cx: &mut VisualTestContext) -> (usize, Vec<String>) {
    use crate::theme;
    let screen = super::screen::Screen::read(cx);
    let width = cx.update(|window, _| window.viewport_size().width);
    let end = width - theme::paper_gap() - theme::s_32() - theme::s_16() + gpui::px(0.5);
    let nav = cx
        .debug_bounds("settings-nav")
        .expect("the categories are drawn");
    let heading = cx
        .debug_bounds("settings-page-title")
        .expect("the page has a title");
    let (mut measured, mut wrong) = (0, Vec::new());
    for role in ["ComboBox", "Switch", "Slider", "Button"] {
        for node in screen.with_role(role) {
            let name = node.label();
            let Some(id) = node.element().rsplit('"').nth(1) else {
                continue;
            };
            let Some(control) = cx.debug_bounds(id.to_owned().leak()) else {
                continue;
            };
            if control.left() < nav.right() || control.top() < heading.bottom() {
                continue;
            }
            let title = cx.debug_bounds(format!("row-text {name}").leak());
            if let Some(title) = title {
                measured += 1;
                let row = control.right() - title.left();
                if title.size.width < row / 3. - gpui::px(1.) {
                    wrong.push(format!(
                        "{name}: the title has {title:?} beside {control:?}"
                    ));
                }
            }
            let header = title.is_some_and(|t| control.left() < t.left());
            if !header && control.right() > end {
                wrong.push(format!("{id} ({name}) ends past {end:?}: {control:?}"));
            }
        }
    }
    (measured, wrong)
}

#[gpui::test]
fn settings_rows_keep_their_titles_in_a_narrow_window(cx: &mut TestAppContext) {
    const PAGES: [&str; 9] = [
        "settings.page_general",
        "settings.appearance",
        "settings.page_browsing",
        "settings.page_tabs_windows",
        "settings.page_sidebar_home",
        "settings.page_file_ops",
        "settings.search",
        "settings.context_menu",
        "settings.page_integration",
    ];
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let (_ws, cx) = setup_workspace(cx, fs, r"C:\o");
    cx.update(|_, cx| {
        crate::settings::SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(|st| st.default_view = crate::explorer::ViewMode::Photos, cx);
        });
    });
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    let mut wrong = Vec::new();
    for (locale, scale) in [
        ("en", 100),
        ("de", 100),
        ("pl", 100),
        ("vi", 100),
        ("th", 100),
        ("de", 150),
    ] {
        rust_i18n::set_locale(locale);
        crate::theme::set_scale(scale);
        cx.simulate_resize(gpui::size(
            crate::theme::scaled_px(720.),
            crate::theme::scaled_px(6000.),
        ));
        for page in PAGES {
            settings_category(cx, &t!(page));
            let (measured, squeezed) = squeezed_rows(cx);
            let at = format!("{locale} at {scale}%, {page}");
            if measured == 0 {
                wrong.push(format!("{at}: no row was measured"));
            }
            wrong.extend(squeezed.into_iter().map(|w| format!("{at}: {w}")));
        }
    }
    rust_i18n::set_locale("en");
    crate::theme::set_scale(100);
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[gpui::test]
fn the_license_line_stays_in_a_narrow_window(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let (_ws, cx) = setup_workspace(cx, fs, r"C:\o");
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.about"));
    let mut line = |width: f32| {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(2000.)));
        cx.run_until_parked();
        cx.debug_bounds("about-legal").expect("the license line")
    };
    let wide = line(1600.);
    let narrow = line(720.);
    assert!(narrow.right() < gpui::px(720.), "cut off: {narrow:?}");
    assert!(narrow.size.height > wide.size.height, "{narrow:?}");
}

#[gpui::test]
fn a_dropdown_narrows_with_its_row(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let (_ws, cx) = setup_workspace(cx, fs, r"C:\o");
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.page_browsing"));
    let at = |cx: &mut VisualTestContext, width: f32| {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(5000.)));
        let screen = super::screen::Screen::read(cx);
        let said = screen
            .with_role("ComboBox")
            .find(|n| n.label() == t!("settings.nav_scope"))
            .expect("the dropdown is read by its row's title")
            .value()
            .to_owned();
        assert_eq!(said, t!("settings.nav_scope_across"), "{width} px wide");
        ["nav-scope", "sort-by"].map(|id| {
            cx.debug_bounds(id)
                .unwrap_or_else(|| panic!("{id} should be drawn"))
                .size
        })
    };
    let [narrow, _] = at(cx, 720.);
    let [wide, short] = at(cx, 1600.);
    assert!(
        narrow.width < wide.width,
        "narrow {narrow:?}, wide {wide:?}"
    );
    assert!(
        (narrow.height - wide.height).abs() < gpui::px(0.5),
        "one line either way"
    );
    let least = crate::components::dropdown::min_w();
    assert!(short.width >= least - gpui::px(0.5), "{short:?}");
}

#[test]
fn takeover_setting_mentions_show_in_folder() {
    for (locale, phrase) in [
        ("en", "Show in folder"),
        (
            "zh-TW",
            "\u{5728}\u{8CC7}\u{6599}\u{593E}\u{4E2D}\u{986F}\u{793A}",
        ),
        (
            "zh-CN",
            "\u{5728}\u{6587}\u{4EF6}\u{5939}\u{4E2D}\u{663E}\u{793A}",
        ),
    ] {
        let text = t!("settings.takeover_desc", locale = locale).into_owned();
        assert!(text.contains(phrase), "{locale}: {text}");
    }
}

#[gpui::test]
fn settings_export_import_and_undo(cx: &mut TestAppContext) {
    use crate::settings::{Density, SettingsStore};
    let tmp_dir = tempfile::tempdir().unwrap();
    let sandbox = tmp_dir.path().to_path_buf();
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\b", vec![file("a.txt", 1)]);
    let shell = Arc::new(FakeShell::default());
    shell.extra_places.lock().push(Place {
        label: "Downloads".into(),
        path: sandbox.clone(),
        kind: PlaceKind::Folder(KnownFolder::Downloads),
    });
    let (ws, cx) = setup_workspace_with(cx, fs, Arc::clone(&shell), r"C:\b");
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", |v| {
        loaded(r"C:\b")(v) && v.places.len() > 1
    });
    let density = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| SettingsStore::global(cx).read(cx).settings.density)
    };
    let set_density = |cx: &mut VisualTestContext, d: Density| {
        cx.update(|_, cx| {
            SettingsStore::global(cx).update(cx, |s, cx| s.update(|st| st.density = d, cx));
        });
    };
    let notes = |cx: &mut VisualTestContext| -> Vec<String> {
        let screen = screen::Screen::read(cx);
        screen
            .nodes()
            .filter(|n| matches!(n.role(), "Status" | "Alert"))
            .map(|n| n.label().to_owned())
            .collect()
    };
    let wait_note = |cx: &mut VisualTestContext, what: &str, pred: &dyn Fn(&str) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            cx.run_until_parked();
            if notes(cx).iter().any(|n| pred(n.as_str())) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for: {what} {:?}",
                notes(cx)
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };

    let exported_prefix = before_mark(&t!("backup.exported", path = MARK));
    let imported_prefix = before_mark(&t!("backup.imported", name = MARK));
    set_density(cx, Density::Compact);
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.page_general"));
    expand_card(cx, &t!("backup.title"));
    press_as(cx, "Button", &t!("backup.export"));
    wait_note(cx, "export", &|n| n.starts_with(exported_prefix.as_str()));
    let exported: Vec<PathBuf> = std::fs::read_dir(&sandbox)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(exported.len(), 1, "{exported:?}");
    let file_name = exported[0]
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(
        file_name.starts_with(&*t!("backup.file_stem"))
            && Path::new(&file_name)
                .extension()
                .is_some_and(|e| e == "json"),
        "{file_name}"
    );

    set_density(cx, Density::Comfortable);
    browse_to_import(cx, &shell, exported[0].clone());
    wait_note(cx, "import", &|n| n.starts_with(imported_prefix.as_str()));
    assert_eq!(density(cx), Density::Compact);

    press_as(cx, "Button", &t!("backup.undo"));
    assert_eq!(density(cx), Density::Comfortable);

    let other = sandbox.join("package.json");
    std::fs::write(&other, br#"{"name": "x"}"#).unwrap();
    browse_to_import(cx, &shell, other);
    wait_note(cx, "rejected", &|n| n.contains(&*t!("backup.not_arke")));
    assert_eq!(density(cx), Density::Comfortable);
}

pub(super) fn browse_to_import(cx: &mut VisualTestContext, shell: &FakeShell, path: PathBuf) {
    shell.picks.lock().push(Some(path));
    press_as(cx, "Button", &t!("settings.browse"));
    wait_shell_in(cx, "the file dialog", || shell.picks.lock().is_empty());
}

#[gpui::test]
fn search_settings_need_search_this_pc(cx: &mut TestAppContext) {
    use crate::settings::SettingsStore;
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let (_ws, cx) = setup_workspace(cx, fs, r"C:\o");
    let skip_build = |cx: &mut VisualTestContext| settings(cx).search_skip_build_dirs;
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.search"));
    cx.run_until_parked();
    assert!(!settings(cx).global_search, "off by default");
    let click_switch = |cx: &mut VisualTestContext| {
        let bounds = cx
            .debug_bounds("search-skip-build")
            .expect("the skip build folders switch should be drawn");
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
    };
    click_switch(cx);
    assert!(!skip_build(cx), "covered while whole-PC search is off");

    cx.update(|_, cx| {
        SettingsStore::global(cx).update(cx, |s, cx| s.update(|st| st.global_search = true, cx));
    });
    cx.run_until_parked();
    click_switch(cx);
    assert!(skip_build(cx), "works once whole-PC search is on");
}

#[gpui::test]
fn the_wheel_over_dimmed_settings_scrolls_the_page(cx: &mut TestAppContext) {
    use gpui::{ScrollDelta, ScrollEvent, point, px};
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let (ws, cx) = setup_workspace(cx, fs, r"C:\o");
    cx.simulate_resize(gpui::size(px(1200.), px(500.)));
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.search"));
    cx.run_until_parked();
    assert!(!settings(cx).global_search, "off by default");
    let page = |cx: &mut VisualTestContext| {
        read_settings(&ws, cx, |p, _| p.scroll_for_test())
            .expect("settings should be open")
            .0
    };
    assert_eq!(page(cx), px(0.));
    let over = cx
        .debug_bounds("search-skip-build")
        .expect("the skip build folders switch should be drawn")
        .center();
    cx.simulate_event(ScrollEvent {
        position: over,
        delta: ScrollDelta::Pixels(point(px(0.), px(-200.))),
        ..ScrollEvent::default()
    });
    cx.run_until_parked();
    assert!(
        page(cx) < px(0.),
        "the page should scroll, got {:?}",
        page(cx)
    );
}

#[gpui::test]
#[cfg_attr(
    not(any(windows, target_os = "linux")),
    ignore = "the background service is Windows' and Linux's"
)]
fn an_outdated_search_service_offers_an_update(cx: &mut TestAppContext) {
    use crate::settings::SettingsStore;
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let shell = Arc::new(FakeShell::default());
    let (_ws, cx) = setup_workspace_with(cx, Arc::clone(&fs), Arc::clone(&shell), r"C:\o");
    cx.update(|_, cx| {
        crate::global_search::GlobalSearch::init(
            Arc::clone(&fs) as Arc<dyn arke_core::Fs>,
            Arc::clone(&shell) as Arc<dyn crate::shell::Shell>,
            crate::global_search::Roots::Fixed(vec![PathBuf::from(r"C:\")]),
            None,
            cx,
        );
        SettingsStore::global(cx).update(cx, |s, cx| s.update(|st| st.global_search = true, cx));
    });
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.search"));
    let set = |cx: &mut VisualTestContext, outdated: Option<&str>| {
        cx.update(|_, cx| {
            let global = crate::global_search::GlobalSearch::global(cx).expect("global search");
            global.update(cx, |g, cx| {
                g.service_installed = Some(true);
                g.service_outdated = outdated.map(str::to_owned);
                cx.notify();
            });
            cx.refresh_windows();
        });
        cx.run_until_parked();
    };
    set(cx, None);
    assert!(cx.debug_bounds("search-service").is_some(), "Remove");
    assert!(cx.debug_bounds("search-service-update").is_none());
    set(cx, Some("0.5.2"));
    assert!(cx.debug_bounds("search-service-update").is_some(), "Update");
    assert!(cx.debug_bounds("search-service").is_some(), "Remove stays");
}

#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_folder_to_exclude_is_found_by_name(cx: &mut TestAppContext) {
    use crate::settings::SettingsStore;
    let fs = FakeFs::new();
    let dir = |name: &str| Entry::new(name, EntryKind::Dir, 0, None, 0);
    fs.insert_dir(
        r"C:\",
        vec![dir("Games"), dir("Work"), file("steam.txt", 1)],
    );
    fs.insert_dir(r"C:\Games", vec![dir("steamapps")]);
    fs.insert_dir(r"C:\Games\steamapps", vec![dir("steamcache")]);
    fs.insert_dir(r"C:\Games\steamapps\steamcache", vec![]);
    fs.insert_dir(r"C:\Work", vec![file("a.txt", 1)]);
    let shell = Arc::new(FakeShell::default());
    let (_ws, cx) = setup_workspace_with(cx, Arc::clone(&fs), Arc::clone(&shell), r"C:\Work");
    cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(2400.)));
    cx.update(|_, cx| {
        crate::global_search::GlobalSearch::init(
            Arc::clone(&fs) as Arc<dyn arke_core::Fs>,
            Arc::clone(&shell) as Arc<dyn crate::shell::Shell>,
            crate::global_search::Roots::Fixed(vec![PathBuf::from(r"C:\")]),
            None,
            cx,
        );
        SettingsStore::global(cx).update(cx, |s, cx| s.update(|st| st.global_search = true, cx));
    });
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.search"));
    let until = |cx: &mut VisualTestContext, what: &str, ok: &dyn Fn(&mut App) -> bool| {
        wait(cx, what, |cx| cx.update(|_, cx| ok(cx)));
    };
    until(cx, "the index", &|cx| {
        crate::global_search::GlobalSearch::local_service(cx)
            .is_some_and(|s| s.status().count.is_some() && s.status().scanning.is_none())
    });
    let found = |cx: &mut VisualTestContext, folder: &str| {
        let (place, name) = folder.rsplit_once('\\').unwrap();
        let button = format!("{name}, {}", t!("settings.index_hot_exclude"));
        let screen = super::screen::Screen::read(cx);
        screen
            .find(&button)
            .is_some_and(|b| b.description().trim_end_matches('\\') == place)
    };

    click_drawn(cx, "exclude-folder");
    let offered = |cx: &mut VisualTestContext, folder: &str| {
        wait(cx, &format!("{folder} isn't offered"), |cx| {
            found(cx, folder)
        });
    };
    cx.simulate_input("steam");
    offered(cx, r"C:\Games\steamapps\steamcache");
    assert!(found(cx, r"C:\Games\steamapps"));
    assert!(!found(cx, r"C:\steam.txt"), "folders only");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let excluded = settings(cx).search_excluded;
    assert_eq!(excluded, [PathBuf::from(r"C:\Games\steamapps")]);
    assert!(!found(cx, r"C:\Games\steamapps\steamcache"), "emptied");

    cx.simulate_input(r"C:\Games\steamapps\steamcache");
    cx.run_until_parked();
    assert!(!found(cx, r"C:\Games\steamapps\steamcache"));
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input(r"C:\Work");
    offered(cx, r"C:\Work");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(settings(cx).search_excluded.len(), 2);
}

#[cfg(windows)]
#[gpui::test]
fn admin_programs_line_offers_a_fix_while_the_setting_is_on(cx: &mut TestAppContext) {
    use crate::platform::takeover::{
        AdminProgramsJob, AdminProgramsStatus, set_admin_programs_for_test,
    };
    use crate::settings::SettingsStore;
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let (_ws, cx) = setup_workspace(cx, fs, r"C:\o");
    cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(1400.)));
    let missing = AdminProgramsStatus {
        missing: true,
        busy: false,
    };
    let jobs = cx.update(|_, cx| set_admin_programs_for_test(missing, cx));
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.page_integration"));
    cx.run_until_parked();
    assert!(!settings(cx).open_folders_in_arke, "off by default");
    assert!(
        cx.debug_bounds("takeover-admin-fix").is_none(),
        "setting off"
    );

    let turn = |cx: &mut VisualTestContext, on: bool| {
        cx.update(|_, cx| {
            SettingsStore::global(cx)
                .update(cx, |s, cx| s.update(|st| st.open_folders_in_arke = on, cx));
        });
        cx.run_until_parked();
    };
    turn(cx, true);
    let fix = cx
        .debug_bounds("takeover-admin-fix")
        .expect("the line and Fix show while the setting is on");
    cx.simulate_click(fix.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(jobs.try_recv().ok(), Some(AdminProgramsJob::Register));

    let busy_jobs = cx.update(|_, cx| {
        set_admin_programs_for_test(
            AdminProgramsStatus {
                missing: true,
                busy: true,
            },
            cx,
        )
    });
    cx.run_until_parked();
    let fix = cx
        .debug_bounds("takeover-admin-fix")
        .expect("still shown while busy");
    cx.simulate_click(fix.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(busy_jobs.try_recv().is_err(), "disabled while busy");

    let _ = cx.update(|_, cx| set_admin_programs_for_test(AdminProgramsStatus::default(), cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("takeover-admin-fix").is_none(), "reached");

    let _ = cx.update(|_, cx| set_admin_programs_for_test(missing, cx));
    turn(cx, false);
    assert!(cx.debug_bounds("takeover-admin-fix").is_none(), "off again");
}

fn icon_note_shown(cx: &mut TestAppContext, forced: bool) -> (bool, bool) {
    use crate::platform::takeover::DirectLaunchForTest;
    use crate::settings::SettingsStore;
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let (_ws, cx) = setup_workspace(cx, fs, r"C:\o");
    cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(1400.)));
    cx.update(|_, cx| cx.set_global(DirectLaunchForTest(forced)));
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.page_integration"));
    cx.run_until_parked();
    let off = cx.debug_bounds("takeover-icon-note").is_some();
    cx.update(|_, cx| {
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(|st| st.open_folders_in_arke = true, cx);
        });
    });
    cx.run_until_parked();
    (off, cx.debug_bounds("takeover-icon-note").is_some())
}

#[gpui::test]
fn taskbar_icon_note_shows_only_with_direct_launch(cx: &mut TestAppContext) {
    assert_eq!(icon_note_shown(cx, true), (false, true));
}

#[gpui::test]
fn taskbar_icon_note_is_absent_without_direct_launch(cx: &mut TestAppContext) {
    assert_eq!(icon_note_shown(cx, false), (false, false));
}

#[gpui::test]
fn the_settings_file_is_shown_in_arke(cx: &mut TestAppContext) {
    let path = crate::settings::default_path().expect("APPDATA is set");
    let dir = path.parent().expect("settings folder").to_path_buf();
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    fs.insert_dir(
        dir.to_str().expect("UTF-8 path"),
        vec![file("folder_views.json", 1), file("settings.json", 1)],
    );
    let shell = Arc::new(FakeShell::default());
    let (ws, cx) = setup_workspace_with(cx, fs, Arc::clone(&shell), r"C:\o");
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.about"));
    cx.run_until_parked();
    let button = cx
        .debug_bounds("reveal-settings")
        .expect("the settings file card should be drawn");
    let tabs_before = ws.update(cx, |ws, cx| tab_paths(ws, cx));
    cx.simulate_click(button.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    let folder = dir.to_str().expect("UTF-8 path").to_owned();
    wait_until(cx, &view, "the settings folder", loaded(&folder));
    assert_eq!(view.update(cx, |v, _| selected_names(v)), ["settings.json"]);
    let tabs = ws.update(cx, |ws, cx| tab_paths(ws, cx));
    assert_eq!(tabs.len(), tabs_before.len() + 1, "a new tab: {tabs:?}");
    assert_eq!(
        tabs[..tabs_before.len()],
        tabs_before[..],
        "the tabs there were stay as they were"
    );
    assert_eq!(
        tabs.last().and_then(Option::as_deref),
        Some(dir.as_path()),
        "the folder is the new, last tab"
    );
    assert!(
        ws.update(cx, |ws, _| ws.settings_panel_for_test().is_some()),
        "Settings stays open in its tab"
    );
    assert!(
        shell.revealed.lock().is_empty(),
        "File Explorer isn't opened"
    );
}

#[gpui::test]
fn the_report_card_copies_the_support_address(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let shell = Arc::new(FakeShell::default());
    let (_ws, cx) = setup_workspace_with(cx, fs, Arc::clone(&shell), r"C:\o");
    cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(2400.)));
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.about"));
    cx.update(|_, cx| Workspace::set_report_text_for_test("report".to_owned(), cx));
    expand_card(cx, &t!("report.title"));
    let copy = cx
        .debug_bounds("report-email-copy")
        .expect("the address has a Copy button");
    cx.simulate_click(copy.center(), gpui::Modifiers::none());
    wait_shell_in(cx, "the copy", || shell.clipboard_text.lock().is_some());
    assert_eq!(
        shell.clipboard_text.lock().as_deref(),
        Some("service@koimsurai.com")
    );
}

#[gpui::test]
fn a_long_report_is_copied_as_far_as_it_fits(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let shell = Arc::new(FakeShell::default());
    let (_ws, cx) = setup_workspace_with(cx, fs, Arc::clone(&shell), r"C:\o");
    cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(2400.)));
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.about"));
    let report_of = |lines: u32| {
        let line = |i| format!("[12:00] 第 {i} 行記錄，一段文字\n");
        let log: String = (0..lines).map(line).collect();
        format!("## x\n\n## {}\n\n```\n{log}```\n", t!("report.log"))
    };
    let report = report_of(2000);
    cx.update(|_, cx| Workspace::set_report_text_for_test(report.clone(), cx));
    expand_card(cx, &t!("report.title"));
    let copied = |cx: &mut VisualTestContext| {
        *shell.clipboard_text.lock() = None;
        let copy = cx.debug_bounds("report-copy").expect("Copy report");
        cx.simulate_click(copy.center(), gpui::Modifiers::none());
        wait_shell_in(cx, "the copy", || shell.clipboard_text.lock().is_some());
        shell.clipboard_text.lock().clone().unwrap()
    };
    assert_eq!(copied(cx), report, "one that fits is copied whole");

    cx.update(|_, cx| Workspace::set_report_text_for_test(report_of(9000), cx));
    cx.run_until_parked();
    let text = copied(cx);
    assert!(text.chars().count() <= 55_000, "{}", text.chars().count());
    assert!(text.starts_with("## x\n"));
    assert!(text.contains("```\n…\n[12:00] 第 "));
    assert!(text.ends_with("第 8999 行記錄，一段文字\n```\n"));
}

#[gpui::test]
fn the_wheel_over_the_report_scrolls_the_report_first(cx: &mut TestAppContext) {
    use gpui::{ScrollDelta, ScrollEvent, point, px};
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let (ws, cx) = setup_workspace(cx, fs, r"C:\o");
    cx.simulate_resize(gpui::size(px(1200.), px(600.)));
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.about"));
    expand_card(cx, &t!("report.title"));
    let report: Vec<String> = (0..200).map(|i| format!("- line {i}")).collect();
    cx.update(|_, cx| Workspace::set_report_text_for_test(report.join("\n"), cx));
    cx.run_until_parked();
    let offsets = |cx: &mut VisualTestContext| {
        read_settings(&ws, cx, |p, _| p.scroll_for_test()).expect("settings should be open")
    };
    let preview = |cx: &mut VisualTestContext| {
        cx.debug_bounds("report-preview")
            .expect("the report text should be drawn")
    };
    let wheel = |cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>, dy: f32| {
        cx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            ..ScrollEvent::default()
        });
        cx.run_until_parked();
    };
    assert_eq!(offsets(cx), (px(0.), px(0.)));

    let above = point(preview(cx).origin.x, px(300.));
    wheel(cx, above, -400.);
    let (page, text) = offsets(cx);
    assert!(page < px(0.), "the page scrolls: {page:?}");
    assert_eq!(text, px(0.));

    let over = preview(cx).center();
    wheel(cx, over, -60.);
    let (still, text) = offsets(cx);
    assert!(text < px(0.), "the report text scrolls: {text:?}");
    assert_eq!(still, page, "the page stays put");
    wheel(cx, over, 30.);
    assert_eq!(offsets(cx), (page, text + px(30.)));
    let text = text + px(30.);

    for _ in 0..100 {
        let over = preview(cx).center();
        wheel(cx, over, -60.);
    }
    let (after, end) = offsets(cx);
    assert!(end < text, "{end:?}");
    assert!(after < page, "then the page scrolls: {after:?}");
}

#[gpui::test]
fn browse_buttons_apply_the_chosen_file(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let shell = Arc::new(FakeShell::default());
    let (_ws, cx) = setup_workspace_with(cx, fs, Arc::clone(&shell), r"C:\o");
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    let browse = |cx: &mut VisualTestContext, pick: Option<&str>| {
        shell.picks.lock().push(pick.map(PathBuf::from));
        press_as(cx, "Button", &t!("settings.browse"));
        let deadline = Instant::now() + Duration::from_secs(20);
        while !shell.picks.lock().is_empty() {
            assert!(Instant::now() < deadline, "file dialog never ran");
            std::thread::sleep(Duration::from_millis(10));
        }
        for _ in 0..20 {
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
    };

    settings_category(cx, &t!("settings.appearance"));
    expand_card(cx, &t!("settings.background"));
    browse(cx, None);
    assert_eq!(
        settings(cx).background_image,
        None,
        "cancel changes nothing"
    );
    browse(cx, Some(r"C:\pics\sky.png"));
    assert_eq!(
        settings(cx).background_image,
        Some(PathBuf::from(r"C:\pics\sky.png"))
    );
    let request = shell.pick_requests.lock().last().cloned().unwrap();
    assert!(request.patterns.contains("*.png"), "{request:?}");

    settings_category(cx, &t!("settings.context_menu"));
    browse(cx, Some(r"C:\tools\editor.exe"));
    assert_eq!(
        settings(cx).open_with_extra,
        vec![PathBuf::from(r"C:\tools\editor.exe")]
    );
    let request = shell.pick_requests.lock().last().cloned().unwrap();
    assert_eq!(request.patterns, "*.exe");
}

#[gpui::test]
fn a_folder_of_your_choice_is_asked_for(cx: &mut TestAppContext) {
    use crate::settings::{NewTabAction, StartLocation};
    let p = |path: &str| PathBuf::from(path);
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let shell = Arc::new(FakeShell::default());
    let (_ws, cx) = setup_workspace_with(cx, fs, Arc::clone(&shell), r"C:\o");
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.page_tabs_windows"));
    let list = |cx: &mut VisualTestContext, title: &str, key: &str| {
        press_as(cx, "ComboBox", title);
        for _ in 0..8 {
            cx.simulate_keystrokes(key);
        }
        cx.simulate_keystrokes("enter");
        super::dialog_keys::release(cx, "enter");
        cx.run_until_parked();
    };
    let dialogs = || shell.pick_requests.lock().len();
    let wait = |cx: &mut VisualTestContext, done: &dyn Fn(&crate::settings::Settings) -> bool| {
        super::wait(cx, "the folder never arrived", |cx| {
            done(&settings(cx)) && shell.picks.lock().is_empty()
        });
        settings(cx)
    };
    let start = t!("settings.start").into_owned();
    let new_tab = t!("settings.new_tab").into_owned();

    let before = settings(cx);
    shell.picks.lock().push(None);
    list(cx, &start, "down");
    let after = wait(cx, &|_| dialogs() == 1);
    assert_eq!(after.start_location, before.start_location, "cancelled");
    assert!(shell.pick_requests.lock()[0].folders, "asks for a folder");

    shell.picks.lock().push(Some(p(r"C:\mine")));
    list(cx, &start, "down");
    let now = wait(cx, &|s| s.start_folder.is_some());
    assert_eq!(now.start_location, StartLocation::Folder);
    assert_eq!(now.start_folder, Some(p(r"C:\mine")));
    assert_eq!(now.new_tab, before.new_tab, "new tabs have their own");

    shell.picks.lock().push(Some(p(r"C:\tabs")));
    list(cx, &new_tab, "down");
    let now = wait(cx, &|s| s.new_tab_folder.is_some());
    assert_eq!(now.new_tab, NewTabAction::Folder);
    assert_eq!(now.start_folder, Some(p(r"C:\mine")));

    let asked = dialogs();
    list(cx, &start, "up");
    assert_ne!(settings(cx).start_location, StartLocation::Folder);
    list(cx, &start, "down");
    assert_eq!(settings(cx).start_location, StartLocation::Folder);
    assert_eq!(settings(cx).start_folder, Some(p(r"C:\mine")));
    assert_eq!(dialogs(), asked);
}

#[gpui::test]
fn the_font_can_be_heavier(cx: &mut TestAppContext) {
    use crate::theme;
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let (ws, cx) = setup_workspace(cx, fs, r"C:\o");
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.appearance"));
    let title = t!("settings.font_weight").into_owned();
    let offered = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        super::screen::Screen::read(cx)
            .with_role("ComboBox")
            .find(|n| n.label() == title)
            .map(|n| n.value().to_owned())
    };
    wait(cx, "no weights", |cx| {
        offered(cx).as_deref() == Some("Regular")
    });
    press_as(cx, "ComboBox", &title);
    cx.simulate_keystrokes("down");
    cx.simulate_keystrokes("enter");
    super::dialog_keys::release(cx, "enter");
    assert_eq!(offered(cx).as_deref(), Some("Semibold"));
    assert_eq!(settings(cx).font_weight, 600);
    assert_eq!(theme::fw_text(), gpui::FontWeight(600.));
    assert_eq!(
        theme::ui_font_at(gpui::FontWeight::NORMAL).weight,
        gpui::FontWeight(600.),
        "text is measured as it is drawn"
    );

    let panel = ws
        .read_with(cx, |ws, _| ws.settings_panel_for_test())
        .expect("Settings is open");
    panel.update(cx, |p, cx| {
        p.set_fonts_for_test(&["Plain".to_owned()]);
        cx.notify();
    });
    cx.run_until_parked();
    press_as(cx, "ComboBox", &t!("settings.font"));
    cx.simulate_keystrokes("down");
    cx.simulate_keystrokes("enter");
    super::dialog_keys::release(cx, "enter");
    assert_eq!(offered(cx), None, "one weight is no choice");
    let now = settings(cx);
    assert_eq!((now.font.as_str(), now.font_weight), ("Plain", 400));
    assert_eq!(theme::fw_text(), gpui::FontWeight::NORMAL);
}

#[cfg(windows)]
#[gpui::test]
fn uninstall_asks_before_removing(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let (_ws, cx) = setup_workspace(cx, fs, r"C:\o");
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.about"));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("uninstall-open").is_some(),
        "the About page shows the remove button"
    );
    assert!(
        cx.debug_bounds("about-source").is_some() && cx.debug_bounds("about-licenses").is_some(),
        "the license line links to the source code and the license texts"
    );
    press_as(cx, "Button", &t!("uninstall.button"));
    assert_eq!(uninstall_asked(cx), Some(false));
    assert!(cx.debug_bounds("uninstall-confirm").is_some());
    let keep = cx
        .debug_bounds("uninstall-keep")
        .expect("the keep settings box is drawn");
    cx.simulate_click(keep.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(uninstall_asked(cx), Some(true));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(uninstall_asked(cx), None);
    assert!(
        cx.debug_bounds("uninstall-open").is_some(),
        "Esc closes the dialog, not the settings page"
    );
}

#[cfg(windows)]
fn uninstall_asked(cx: &mut VisualTestContext) -> Option<bool> {
    screen::connect(cx);
    let screen = screen::Screen::read(cx);
    let title = t!("uninstall.confirm_title");
    let dialog = screen
        .nodes()
        .find(|n| matches!(n.role(), "Dialog" | "AlertDialog") && n.label() == title)?;
    let keep = t!("uninstall.keep");
    let ticked = dialog
        .descendants()
        .into_iter()
        .find(|n| n.label() == keep)
        .expect("the confirmation has the keep settings box")
        .toggled()
        == Some("True");
    Some(ticked)
}

#[gpui::test]
fn welcome_tip_stays_in_the_corner_with_motion_on(cx: &mut TestAppContext) {
    use crate::settings::SettingsStore;
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let (_ws, cx) = setup_workspace(cx, fs, r"C:\o");
    cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(1000.)));
    crate::motion::force_for_test(true);
    cx.update(|_, cx| {
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.set_first_run_for_test(true);
            cx.notify();
        });
    });
    cx.run_until_parked();
    let bounds = cx
        .debug_bounds("welcome-skip")
        .expect("a first run opens the welcome page");
    cx.simulate_click(bounds.center(), gpui::Modifiers::none());
    for wait in [0, 50, 400] {
        cx.executor().advance_clock(Duration::from_millis(wait));
        cx.run_until_parked();
        let b = cx.debug_bounds("welcome-tip").expect("the note is drawn");
        assert!(
            b.origin.x > gpui::px(1000.)
                && b.origin.y > gpui::px(100.)
                && b.size.height < gpui::px(900.),
            "after {wait} ms: {b:?}"
        );
    }
    crate::motion::force_for_test(false);
}

#[gpui::test]
fn a_note_says_that_settings_are_not_saved(cx: &mut TestAppContext) {
    use crate::settings::SettingsStore;
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let (_ws, cx) = setup_workspace(cx, fs, r"C:\o");
    assert!(cx.debug_bounds("unsaved-note").is_none());
    cx.update(|_, cx| {
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.unsaved_note = true;
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("unsaved-note").is_some());
    let close = cx.debug_bounds("unsaved-note-close").expect("drawn");
    cx.simulate_click(close.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("unsaved-note").is_none());
}

#[gpui::test]
fn the_drag_default_dropdown_shows_and_changes_the_setting(cx: &mut TestAppContext) {
    use crate::explorer::drop_policy::DragDefault;
    use crate::settings::SettingsStore;
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let (ws, cx) = setup_workspace(cx, fs, r"C:\o");
    cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(4000.)));
    cx.update(|_, cx| {
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(|st| st.drag_default = DragDefault::Copy, cx);
        });
    });
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.page_file_ops"));
    cx.run_until_parked();
    let cursor = |cx: &mut VisualTestContext| {
        read_settings(&ws, cx, |p, _| p.dropdown_cursor_for_test())
            .flatten()
            .expect("the list is open")
    };

    let button = cx
        .debug_bounds("drag-default")
        .expect("the drag dropdown is drawn on the File operations page");
    cx.simulate_click(button.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(cursor(cx), (1, false), "the list opens on \"Always copy\"");

    cx.simulate_keystrokes("up");
    assert_eq!(cursor(cx), (0, true));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(settings(cx).drag_default, DragDefault::Explorer);
    assert_eq!(
        read_settings(&ws, cx, |p, _| p.dropdown_cursor_for_test()).flatten(),
        None,
        "Enter closes the list"
    );
}

#[cfg(marke_intents)]
#[gpui::test]
fn mac_quick_search_controls(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir("/demo", vec![file("a.txt", 1)]);
    let (_ws, cx) = setup_workspace(cx, fs, "/demo");
    cx.update(|_, cx| {
        crate::settings::SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(
                |st| {
                    st.global_search = true;
                    st.mac_quick_enabled = true;
                },
                cx,
            )
        });
    });
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.search"));
    cx.run_until_parked();
    let click = |cx: &mut VisualTestContext, id: &'static str| {
        let bounds = cx.debug_bounds(id).expect(id);
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
    };
    click(cx, "mac-quick-files");
    assert!(!settings(cx).mac_quick_files);
    click(cx, "mac-quick-folders");
    assert!(!settings(cx).mac_quick_folders && settings(cx).mac_quick_files);
    click(cx, "mac-quick-volumes");
    assert!(!settings(cx).mac_quick_volumes);
    click(cx, "mac-quick-enabled");
    assert!(!settings(cx).mac_quick_enabled && settings(cx).global_search);
}

#[cfg(marke_intents)]
#[gpui::test]
fn mac_login_switch_on_general_page(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir("/demo", vec![]);
    let (_ws, cx) = setup_workspace(cx, fs, "/demo");
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    assert!(cx.debug_bounds("mac-login").is_some());
    assert!(cx.debug_bounds("autostart").is_none());
}

#[cfg(marke_intents)]
#[gpui::test]
fn mac_general_switcher_and_quick_search_controls(cx: &mut TestAppContext) {
    use crate::settings::WindowSwitcherMode;
    let fs = FakeFs::new();
    fs.insert_dir("/demo", vec![file("a.txt", 1)]);
    let (_ws, cx) = setup_workspace(cx, fs, "/demo");
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    let click = |cx: &mut VisualTestContext, id: &'static str| {
        let bounds = cx.debug_bounds(id).expect(id);
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
    };
    assert_eq!(settings(cx).mac_window_switcher, WindowSwitcherMode::Off);
    assert!(cx.debug_bounds("mac-window-previews").is_none());
    click(cx, "mac-window-switcher");
    assert_eq!(settings(cx).mac_window_switcher, WindowSwitcherMode::Active);
    assert!(cx.debug_bounds("mac-window-previews").is_some());
    click(cx, "mac-window-previews");
    assert!(!settings(cx).mac_window_previews);
    click(cx, "mac-window-switcher");
    assert_eq!(settings(cx).mac_window_switcher, WindowSwitcherMode::Off);

    assert!(!settings(cx).global_search);
    assert!(cx.debug_bounds("mac-quick-key-general").is_some());
    click(cx, "mac-quick-enabled-general");
    assert!(settings(cx).mac_quick_enabled && settings(cx).global_search);
    click(cx, "mac-quick-enabled-general");
    assert!(!settings(cx).mac_quick_enabled && settings(cx).global_search);
}

#[cfg(marke_intents)]
#[gpui::test]
fn mac_service_controls_preserve_preferences(cx: &mut TestAppContext) {
    use crate::platform::macos::intents::ServiceMode;
    let fs = FakeFs::new();
    fs.insert_dir("/demo", vec![]);
    let (_ws, cx) = setup_workspace(cx, fs, "/demo");
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    let before = settings(cx);
    for (id, expected) in [
        ("mac-service-start", ServiceMode::Running),
        ("mac-service-restart", ServiceMode::Running),
        ("mac-service-stop", ServiceMode::Stopped),
        ("mac-service-start", ServiceMode::Running),
    ] {
        let bounds = cx.debug_bounds(id).expect(id);
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(cx.update(|_, cx| ServiceMode::current(cx)), expected);
        assert_eq!(
            cx.debug_bounds("mac-service-restart").is_some(),
            expected.resident()
        );
        assert_eq!(
            cx.debug_bounds("mac-service-start").is_some(),
            !expected.resident()
        );
        assert!(cx.debug_bounds("mac-login").is_some());
        assert_eq!(settings(cx).mac_window_switcher, before.mac_window_switcher);
        assert_eq!(settings(cx).mac_quick_enabled, before.mac_quick_enabled);
        assert_eq!(
            settings(cx).mac_clipboard_enabled,
            before.mac_clipboard_enabled
        );
    }
}
