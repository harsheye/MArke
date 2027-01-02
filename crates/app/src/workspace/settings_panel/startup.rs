// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

use std::borrow::Cow;
use std::path::Path;

use gpui::{AnyElement, App, ClickEvent, Context, div, prelude::*};

use super::rows::{Ui, card, choice_with, needs, set, sub_row, sub_row_with, switch, text_button};
use super::{Browse, Page, SettingsEvent, SettingsPanel};
use crate::assets::Icon;
use crate::settings::{Settings, StartLocation};

pub(in crate::workspace) const AUTOSTART_TITLE: &str = if cfg!(windows) {
    "settings.autostart"
} else {
    "settings.autostart_linux"
};
pub(in crate::workspace) const START_MENU_TITLE: &str = if cfg!(windows) {
    "settings.start_menu"
} else {
    "settings.start_menu_linux"
};

#[cfg(not(target_os = "macos"))]
fn unless_portable(row: AnyElement) -> AnyElement {
    needs(!crate::paths::is_portable(), row)
}

#[cfg(not(target_os = "macos"))]
pub(super) fn autostart(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    unless_portable(card(
        Icon::Bolt,
        t!(AUTOSTART_TITLE),
        Some(t!("settings.autostart_desc")),
        switch("autostart", p.s.autostart, |st| {
            st.autostart = !st.autostart;
        }),
    ))
}

#[cfg(not(target_os = "macos"))]
pub(super) fn tray_icon(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Tray,
        t!("settings.tray"),
        (p.s.tray_icon && !crate::platform::tray::available()).then(|| t!("settings.tray_missing")),
        switch("tray-icon", p.s.tray_icon, |st| {
            st.tray_icon = !st.tray_icon;
        }),
    )
}

#[cfg(not(target_os = "macos"))]
pub(super) fn keep_running(p: &Page<'_>, cx: &mut Context<SettingsPanel>) -> AnyElement {
    let alone = cx.has_global::<crate::explorer::AdminAlone>();
    card(
        Icon::Power,
        t!("settings.keep_running"),
        Some(if alone {
            t!("settings.keep_running_alone")
        } else if p.s.folders_open_in_arke() {
            t!("settings.keep_running_takeover")
        } else {
            t!("settings.keep_running_desc")
        }),
        switch("keep-running", p.s.keep_running, |st| {
            st.keep_running = !st.keep_running;
        }),
    )
}

pub(super) fn start_options(home: bool) -> Vec<(StartLocation, Cow<'static, str>)> {
    let mut options = vec![
        (StartLocation::Home, t!("settings.start_home")),
        (StartLocation::LastFolder, t!("settings.start_last")),
        (StartLocation::LastSession, t!("settings.start_session")),
        (StartLocation::Folder, t!("settings.chosen_folder")),
    ];
    if home {
        options.insert(0, (StartLocation::HomePage, t!("home.title")));
    }
    options
}

pub(super) fn start_shown(s: &Settings) -> StartLocation {
    match s.start_location {
        StartLocation::HomePage if !s.home_on() => StartLocation::Home,
        start => start,
    }
}

pub(super) fn start_location(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::WindowStart,
        t!("settings.start"),
        None,
        choice_with(
            "start",
            &start_options(p.s.home_on()),
            start_shown(p.s),
            unless_folder(
                (StartLocation::Folder, p.s.start_folder.is_some()),
                Browse::StartFolder,
                |st, v| st.start_location = v,
                p.ui,
            ),
            None,
            p.ui,
        ),
    )
}

pub(super) fn unless_folder<T: Copy + PartialEq + 'static>(
    (folder, known): (T, bool),
    ask: Browse,
    apply: impl Fn(&mut Settings, T) + Clone + 'static,
    ui: &Ui,
) -> impl Fn(T, &mut App) + Clone + 'static {
    let view = ui.view.clone();
    move |value, cx| {
        if value == folder && !known {
            let view = view.clone();
            cx.defer(move |cx| {
                let _ = view.update(cx, |_, cx| cx.emit(SettingsEvent::Browse(ask)));
            });
            return;
        }
        let apply = apply.clone();
        set(cx, move |st| apply(st, value));
    }
}

pub(super) fn folder_row(
    id: &'static str,
    folder: Option<&Path>,
    ask: Browse,
    cx: &Context<SettingsPanel>,
) -> AnyElement {
    sub_row_with(
        t!("settings.folder_to_open"),
        folder.map(|f| Cow::Owned(arke_core::path::shown_text(f))),
        text_button(
            id,
            t!("settings.browse"),
            cx.listener(move |_, _: &ClickEvent, _, cx| cx.emit(SettingsEvent::Browse(ask))),
        ),
    )
}

pub(super) fn start_folder(p: &Page<'_>, cx: &mut Context<SettingsPanel>) -> AnyElement {
    folder_row(
        "start-folder",
        p.s.start_folder.as_deref(),
        Browse::StartFolder,
        cx,
    )
}

pub(super) fn single_window(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Window,
        t!("settings.single_window"),
        Some(t!("settings.single_window_desc")),
        switch("single-window", p.s.single_window, |st| {
            st.single_window = !st.single_window;
        }),
    )
}

#[cfg(not(target_os = "macos"))]
pub(super) fn takeover(p: &Page<'_>, cx: &mut Context<SettingsPanel>) -> AnyElement {
    let portable = crate::paths::is_portable();
    let active = p.s.folders_open_in_arke() && !portable;
    let row = card(
        Icon::Folder,
        t!("settings.takeover"),
        Some(if p.s.keep_running {
            t!("settings.takeover_desc")
        } else {
            t!("settings.also_keeps_running")
        }),
        switch("takeover", active, |st| {
            st.open_folders(!st.folders_open_in_arke());
        }),
    );
    unless_portable(icon_line(
        admin_line(row, active, cx),
        active && p.panel.direct_launch,
    ))
}

#[cfg(not(target_os = "macos"))]
fn icon_line(row: AnyElement, shown: bool) -> AnyElement {
    if !shown {
        return row;
    }
    div()
        .flex()
        .flex_col()
        .child(row)
        .child(
            div()
                .debug_selector(|| "takeover-icon-note".to_owned())
                .child(sub_row(
                    t!("settings.takeover_icon"),
                    div().into_any_element(),
                )),
        )
        .into_any_element()
}

#[cfg(not(target_os = "macos"))]
fn admin_line(row: AnyElement, on: bool, cx: &App) -> AnyElement {
    let status = crate::platform::takeover::admin_programs_status(cx);
    if !status.shows_line(on) {
        return row;
    }
    let fix = crate::components::Button::new(
        "takeover-admin-fix",
        t!("settings.takeover_admin_fix").to_string(),
    )
    .uac_shield()
    .in_row()
    .key_stop()
    .disabled(status.busy)
    .on_click(|_, _, cx| crate::platform::takeover::fix_admin_programs(cx))
    .into_any_element();
    div()
        .flex()
        .flex_col()
        .child(row)
        .child(sub_row(t!("settings.takeover_admin"), fix))
        .into_any_element()
}

#[cfg(not(target_os = "macos"))]
pub(super) fn win_e(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    unless_portable(sub_row_with(
        t!("settings.win_e"),
        Some(if p.s.keep_running {
            t!("settings.win_e_desc")
        } else {
            t!("settings.also_keeps_running")
        }),
        switch(
            "win-e",
            p.s.win_e_opens_arke_now() && !crate::paths::is_portable(),
            |st| {
                let on = !st.win_e_opens_arke_now();
                st.win_e_opens_arke = on;
                if on {
                    st.open_folders(true);
                }
            },
        ),
    ))
}

#[cfg(not(target_os = "macos"))]
pub(super) fn start_menu(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    unless_portable(card(
        Icon::WindowStart,
        t!(START_MENU_TITLE),
        None,
        switch("start-menu", p.s.start_menu, |st| {
            st.start_menu = !st.start_menu;
            st.start_menu_offered = true;
        }),
    ))
}

#[cfg(marke_intents)]
pub(super) fn mac_service(p: &Page<'_>, cx: &mut Context<SettingsPanel>) -> AnyElement {
    use crate::platform::macos::intents::ServiceMode;
    use crate::theme;
    let mode = ServiceMode::current(cx);
    let running = mode.resident();
    let stopped = mode == ServiceMode::Stopped;
    let (label, desc) = if stopped {
        (
            "Stopped",
            "Global shortcuts and clipboard capture are paused. Your settings are saved.",
        )
    } else if running {
        (
            "Running",
            "Enabled shortcuts stay available after the last window closes.",
        )
    } else {
        (
            "Window only",
            "Start the service to keep shortcuts available after closing all windows.",
        )
    };
    let warning = mode.warning(p.s);
    let desc = warning.unwrap_or(desc);
    let mut controls = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(theme::s_8());
    if running {
        controls = controls.child(text_button("mac-service-restart", "Restart", |_, _, cx| {
            ServiceMode::restart(cx)
        }));
    } else {
        controls = controls.child(text_button("mac-service-start", "Start", |_, _, cx| {
            ServiceMode::Running.apply(cx)
        }));
    }
    if !stopped {
        controls = controls.child(text_button("mac-service-stop", "Stop", |_, _, cx| {
            ServiceMode::Stopped.apply(cx)
        }));
    }
    let color = if warning.is_some() {
        gpui::rgb(0xe7a038)
    } else if running {
        gpui::rgb(0x35b879)
    } else {
        theme::text_muted()
    };
    let indicator = div()
        .flex()
        .items_center()
        .gap(theme::s_8())
        .child(div().size(theme::s_8()).rounded_full().bg(color))
        .child(super::rows::readable(label));
    card(
        Icon::Bolt,
        t!("settings.mac_service_status"),
        Some(Cow::Borrowed(desc)),
        super::rows::two_controls(indicator, theme::s_16(), controls),
    )
}

#[cfg(marke_intents)]
pub(super) fn mac_login(_p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    use crate::platform::macos::intents;
    use gpui::prelude::*;
    let status = intents::login_status();
    let description = match status {
        2 => "Approval needed in System Settings → General → Login Items. Click to review.",
        -1 => "Login item unavailable. Use the signed Marke app in your user account.",
        _ => "Start automatically when you sign in to macOS. Stop only affects this session.",
    };
    sub_row_with(
        t!("settings.mac_login"),
        Some(Cow::Borrowed(description)),
        crate::components::Switch::new("mac-login", status == 1)
            .key_stop()
            .on_toggle(|enabled, window, cx| {
                intents::set_login(enabled);
                if intents::login_status() == i32::from(enabled) {
                    intents::ServiceMode::Automatic.apply(cx);
                }
                window.refresh();
            })
            .into_any_element(),
    )
}

#[cfg(marke_intents)]
pub(super) fn mac_viewer(_: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    use crate::platform::macos::intents;
    use gpui::prelude::*;
    card(
        Icon::Search,
        t!("settings.mac_viewer"),
        Some(Cow::Borrowed(
            "Show browser downloads and other apps’ revealed files in Marke. Restart those apps if needed. Turn off to restore the previous file viewer.",
        )),
        crate::components::Switch::new("mac-file-viewer", intents::is_viewer())
            .key_stop()
            .on_toggle(|enabled, window, _| {
                intents::set_viewer(enabled);
                window.refresh();
            })
            .into_any_element(),
    )
}
