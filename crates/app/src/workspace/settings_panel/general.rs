//! Settings › General: the language, how Arke starts and stays in the background (`startup.rs`
//! draws those), and the settings' own data: the backup and "Reset all" (`reset.rs`). The
//! portable copy's note heads this page and Integration.

use std::borrow::Cow;

use gpui::{AnyElement, Context};
#[cfg(not(target_os = "macos"))]
use gpui::{div, prelude::*};
use rust_i18n::t;

use super::rows::{card, choice, expander};
use super::{Page, SettingsPanel, backup};
use crate::assets::Icon;
use crate::settings::Language;
#[cfg(not(target_os = "macos"))]
use crate::theme;

/// The languages, the system's first, then those of `arke_lang` in its order. Language names are
/// written in their own language (`Lang::native`), so every locale shows the same ones.
pub(super) fn language_options() -> Vec<(Language, Cow<'static, str>)> {
    std::iter::once((Language::System, t!("settings.language_system")))
        .chain(
            arke_lang::LANGS
                .iter()
                .map(|lang| (Language::Is(lang), Cow::Borrowed(lang.native))),
        )
        .collect()
}

pub(super) fn language(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Globe,
        t!("settings.language"),
        None,
        choice(
            "language",
            &language_options(),
            p.s.language,
            |st, v| st.language = v,
            p.ui,
        ),
    )
}

/// A portable copy writes nothing outside its folder: this says why what would is off (#345).
/// Only drawn in a portable copy (`registry.rs`).
#[cfg(not(target_os = "macos"))]
pub(super) fn portable_note(_: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    div()
        .px(theme::s_4())
        .text_size(theme::fs_12())
        .text_color(theme::text_subtle())
        .child(t!("settings.portable").to_string())
        .into_any_element()
}

/// The settings' backup: export to Downloads, import from a file, and how it went.
pub(super) fn backup(p: &Page<'_>, cx: &mut Context<SettingsPanel>) -> AnyElement {
    let body = backup::backup_body(p.panel.backup.as_ref(), &p.panel.import_input, p.window, cx);
    expander(
        "backup",
        Icon::Restore,
        t!("backup.title"),
        t!("backup.desc"),
        backup::backup_summary(),
        p.panel.expanded.contains("backup"),
        body,
        cx,
    )
}

#[cfg(marke_intents)]
pub(super) fn window_switcher_mode_options() -> Vec<(crate::settings::WindowSwitcherMode, Cow<'static, str>)> {
    use crate::settings::WindowSwitcherMode;
    vec![
        (WindowSwitcherMode::Off, Cow::Borrowed("Off")),
        (WindowSwitcherMode::Active, Cow::Borrowed("Active windows only")),
        (WindowSwitcherMode::All, Cow::Borrowed("Active + background windows")),
    ]
}

#[cfg(marke_intents)]
pub(super) fn window_switcher(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    use crate::platform::macos::intents;
    use crate::settings::WindowSwitcherMode;
    let enabled = p.s.mac_window_switcher.is_enabled();
    let desc = if !cfg!(test) && enabled && !intents::switcher_accessible() {
        "Accessibility permission is needed for Option-Tab. Click Configure… to open Accessibility settings."
    } else {
        "Option-Tab lists each window separately across desktops, Stage Manager and full-screen Spaces, most recently used first."
    };
    card(
        Icon::Window,
        t!("settings.mac_window_switcher"),
        Some(Cow::Borrowed(desc)),
        super::rows::two_controls(
            super::rows::text_button("mac-window-switcher-configure", "Configure…", |_, _, _| {
                intents::window_switcher();
            }),
            crate::theme::s_12(),
            super::rows::switch("mac-window-switcher", enabled, |st| {
                st.mac_window_switcher = if st.mac_window_switcher.is_enabled() {
                    WindowSwitcherMode::Off
                } else {
                    WindowSwitcherMode::Active
                };
            }),
        ),
    )
}

#[cfg(marke_intents)]
pub(super) fn window_switcher_mode(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    use crate::settings::WindowSwitcherMode;
    super::rows::sub_row_with(
        t!("settings.mac_window_switcher_mode"),
        Some(Cow::Borrowed("Active includes all open windows except minimized windows and hidden apps. Choose Active + background to include those too.")),
        choice(
            "mac-window-switcher-mode",
            &[
                (WindowSwitcherMode::Active, Cow::Borrowed("Active windows only")),
                (WindowSwitcherMode::All, Cow::Borrowed("Active + background windows")),
            ],
            p.s.mac_window_switcher,
            |st, v| st.mac_window_switcher = v,
            p.ui,
        ),
    )
}

#[cfg(marke_intents)]
pub(super) fn window_switcher_previews(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    super::rows::sub_row_with(
        t!("settings.mac_window_previews"),
        Some(Cow::Borrowed("Capture live thumbnails for windows (uses Screen Recording).")),
        super::rows::switch("mac-window-previews", p.s.mac_window_previews, |st| {
            st.mac_window_previews = !st.mac_window_previews;
        }),
    )
}

#[cfg(marke_intents)]
pub(super) fn quick_search_enabled(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    use crate::platform::macos::intents;
    let active = p.s.mac_quick_enabled && p.s.global_search;
    let desc = if !p.s.global_search {
        "Search indexed locations over other apps, even with all Marke windows closed. Turning this on also enables Search this Mac."
    } else if !cfg!(test) && active && !intents::registered() {
        "Shortcut unavailable. Choose another combination."
    } else {
        "Search indexed locations over other apps, even with all Marke windows closed. Use ⌘Q to quit."
    };
    card(
        Icon::Search,
        t!("settings.mac_quick_enabled"),
        Some(Cow::Borrowed(desc)),
        super::rows::switch("mac-quick-enabled-general", active, |s| {
            if s.mac_quick_enabled && s.global_search {
                s.mac_quick_enabled = false;
            } else {
                s.mac_quick_enabled = true;
                s.global_search = true;
            }
        }),
    )
}

#[cfg(marke_intents)]
pub(super) fn quick_search_key(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    super::rows::sub_row_with(
        t!("settings.mac_quick_key"),
        Some(Cow::Borrowed("Click Edit, press a shortcut or choose the keys, then click Save.")),
        super::rows::text_button(
            "mac-quick-key-general",
            format!("{}   Edit…", p.s.mac_quick_key),
            |_, _, _| crate::platform::macos::intents::record(),
        ),
    )
}

#[cfg(marke_intents)]
pub(super) fn quick_search_glass_style(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    super::rows::sub_row_with(
        Cow::Borrowed("Quick Search appearance"),
        Some(Cow::Borrowed("Choose the glass material and pill geometry for Quick Search.")),
        choice(
            "mac-quick-glass-style",
            &[
                (0u8, Cow::Borrowed("Apple Glass (Liquid)")),
                (1u8, Cow::Borrowed("Frosted Dark")),
                (2u8, Cow::Borrowed("Minimal Pill")),
            ],
            p.s.mac_quick_glass_style,
            |st, v| st.mac_quick_glass_style = v,
            p.ui,
        ),
    )
}

#[cfg(marke_intents)]
pub(super) fn quick_search_layout(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    super::rows::sub_row_with(
        Cow::Borrowed("Quick Search layout"),
        Some(Cow::Borrowed("Press Tab on a result to see its preview and actions.")),
        choice(
            "mac-quick-layout",
            &[(false, Cow::Borrowed("List")), (true, Cow::Borrowed("Tiles"))],
            p.s.mac_quick_tiles,
            |st, v| st.mac_quick_tiles = v,
            p.ui,
        ),
    )
}

#[cfg(marke_intents)]
pub(super) fn quick_search_compact_empty(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    super::rows::sub_row_with(
        Cow::Borrowed("Hide empty results panel"),
        Some(Cow::Borrowed("Start with the search bar alone. Pinned items appear after four seconds. Press ↓ for recents.")),
        super::rows::switch("mac-quick-compact-empty", p.s.mac_quick_compact_empty, |st| {
            st.mac_quick_compact_empty = !st.mac_quick_compact_empty;
        }),
    )
}

#[cfg(marke_intents)]
pub(super) fn quick_search_previews(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    super::rows::sub_row_with(
        Cow::Borrowed("Show image & video thumbnails in Quick Search"),
        Some(Cow::Borrowed("Render live image and video preview thumbnails in Quick Search results and details.")),
        super::rows::switch("mac-quick-previews", p.s.mac_quick_previews, |st| {
            st.mac_quick_previews = !st.mac_quick_previews;
        }),
    )
}

#[cfg(marke_intents)]
pub(super) fn quick_search_clipboard_enabled(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    super::rows::sub_row_with(
        Cow::Borrowed("Clipboard history & CopyQ search"),
        Some(Cow::Borrowed("Save copied text, links, images, and files locally for instant search, pinning, editing, and pasting.")),
        super::rows::switch("mac-clipboard-enabled", p.s.mac_clipboard_enabled, |st| {
            st.mac_clipboard_enabled = !st.mac_clipboard_enabled;
        }),
    )
}

#[cfg(marke_intents)]
pub(super) fn quick_search_clipboard_limit(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    super::rows::sub_row_with(
        Cow::Borrowed("Clipboard history limit"),
        Some(Cow::Borrowed("Maximum unpinned clipboard entries stored on disk (pinned items are always kept).")),
        choice(
            "mac-clipboard-limit",
            &[
                (50u32, Cow::Borrowed("50 items")),
                (100u32, Cow::Borrowed("100 items")),
                (200u32, Cow::Borrowed("200 items")),
                (500u32, Cow::Borrowed("500 items")),
            ],
            p.s.mac_clipboard_limit,
            |st, v| st.mac_clipboard_limit = v,
            p.ui,
        ),
    )
}

#[cfg(marke_intents)]
pub(super) fn quick_search_win_e(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    super::rows::sub_row_with(
        Cow::Borrowed("Open Marke with ⌘E (Win+E)"),
        Some(Cow::Borrowed("Use ⌘E (Windows+E on external keyboards) globally to open Marke instead of Finder.")),
        super::rows::switch("mac-win-e-enabled", p.s.mac_win_e_enabled, |st| {
            st.mac_win_e_enabled = !st.mac_win_e_enabled;
        }),
    )
}
