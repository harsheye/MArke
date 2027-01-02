// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

use std::borrow::Cow;

use gpui::{AnyElement, Context, div, prelude::*};

use super::rows::{self, group_with, needs};
use super::{
    Page, SettingsPanel, about, appearance, arrangement, context_menu, files, general,
    own_commands, reset, search, search_page, shortcuts, sorting, startup, tabs_sidebar,
};
use crate::assets::Icon;
use crate::settings::{HomePart, Language, NewTabAction, Settings, StartLocation};
use crate::theme;

use GroupId as G;
use PageId as P;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PageId {
    General,
    Appearance,
    Browsing,
    TabsWindows,
    SidebarHome,
    FileOps,
    Search,
    ContextMenu,
    Shortcuts,
    Integration,
    About,
}

impl PageId {
    pub(super) fn ix(self) -> usize {
        PAGES.iter().position(|p| p.id == self).unwrap_or_default()
    }
}

pub(super) struct PageDef {
    pub(super) id: PageId,
    pub(super) title: &'static str,
    pub(super) icon: Icon,
}

pub(super) const PAGES: [PageDef; 11] = [
    PageDef {
        id: PageId::General,
        title: "settings.page_general",
        icon: Icon::Settings,
    },
    PageDef {
        id: PageId::Appearance,
        title: "settings.appearance",
        icon: Icon::Theme,
    },
    PageDef {
        id: PageId::Browsing,
        title: "settings.page_browsing",
        icon: Icon::Folder,
    },
    PageDef {
        id: PageId::TabsWindows,
        title: "settings.page_tabs_windows",
        icon: Icon::TabsTop,
    },
    PageDef {
        id: PageId::SidebarHome,
        title: "settings.page_sidebar_home",
        icon: Icon::Sidebar,
    },
    PageDef {
        id: PageId::FileOps,
        title: "settings.page_file_ops",
        icon: Icon::Copy,
    },
    PageDef {
        id: PageId::Search,
        title: "settings.search",
        icon: Icon::Search,
    },
    PageDef {
        id: PageId::ContextMenu,
        title: "settings.context_menu",
        icon: Icon::Menu,
    },
    PageDef {
        id: PageId::Shortcuts,
        title: "settings.shortcuts",
        icon: Icon::Bolt,
    },
    PageDef {
        id: PageId::Integration,
        title: "settings.page_integration",
        icon: Icon::WindowStart,
    },
    PageDef {
        id: PageId::About,
        title: "settings.about",
        icon: Icon::Info,
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GroupId {
    GeneralNote,
    #[cfg(marke_intents)]
    MacService,
    #[cfg(marke_intents)]
    MacKeyboard,
    #[cfg(marke_intents)]
    MacSwitcher,
    #[cfg(marke_intents)]
    GeneralQuickSearch,
    #[cfg(marke_intents)]
    MacClipboard,
    #[cfg(marke_intents)]
    MacIntegration,
    GeneralTop,
    Startup,
    Data,
    Colors,
    Type,
    Shown,
    Clicking,
    ViewSort,
    Details,
    Tabs,
    Windows,
    Sidebar,
    Copy,
    Delete,
    SearchTop,
    #[cfg(marke_intents)]
    QuickSearch,
    Index,
    Scope,
    Network,
    Ranking,
    Menu,
    OwnCommands,
    OpenWith,
    Keys,
    IntegrationNote,
    WindowsShell,
    Programs,
    AboutHead,
    AboutRows,
    AboutAdvanced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Look {
    Boxed,
    Bare,
}

pub(super) struct GroupDef {
    pub(super) id: GroupId,
    pub(super) page: PageId,
    pub(super) title: Option<&'static str>,
    pub(super) note: Option<&'static str>,
    pub(super) look: Look,
    pub(super) needs: Option<fn(&Settings) -> bool>,
}

impl GroupDef {
    const fn boxed(id: GroupId, page: PageId, title: Option<&'static str>) -> Self {
        Self {
            id,
            page,
            title,
            note: None,
            look: Look::Boxed,
            needs: None,
        }
    }

    const fn bare(id: GroupId, page: PageId) -> Self {
        Self {
            id,
            page,
            title: None,
            note: None,
            look: Look::Bare,
            needs: None,
        }
    }

    const fn note(mut self, note: &'static str) -> Self {
        self.note = Some(note);
        self
    }

    const fn needs(mut self, needs: fn(&Settings) -> bool) -> Self {
        self.needs = Some(needs);
        self
    }
}

fn global_search_on(s: &Settings) -> bool {
    s.global_search
}

pub(super) static GROUPS: &[GroupDef] = &[
    GroupDef::bare(GroupId::GeneralNote, PageId::General),
    #[cfg(marke_intents)]
    GroupDef::boxed(
        GroupId::MacService,
        PageId::General,
        Some("settings.mac_service"),
    ),
    #[cfg(marke_intents)]
    GroupDef::boxed(GroupId::MacKeyboard, PageId::General, Some("settings.mac_keyboard")),
    #[cfg(marke_intents)]
    GroupDef::boxed(
        GroupId::MacSwitcher,
        PageId::General,
        Some("settings.mac_window_switcher"),
    ),
    #[cfg(marke_intents)]
    GroupDef::boxed(
        GroupId::GeneralQuickSearch,
        PageId::General,
        Some("settings.mac_quick_search"),
    ),
    #[cfg(marke_intents)]
    GroupDef::boxed(
        GroupId::MacClipboard,
        PageId::General,
        Some("settings.mac_clipboard_group"),
    ),
    #[cfg(marke_intents)]
    GroupDef::boxed(
        GroupId::MacIntegration,
        PageId::General,
        Some("settings.mac_integration_group"),
    ),
    GroupDef::boxed(
        GroupId::GeneralTop,
        PageId::General,
        if cfg!(marke_intents) {
            Some("settings.mac_language_group")
        } else {
            None
        },
    ),
    GroupDef::boxed(
        GroupId::Startup,
        PageId::General,
        Some("settings.group_startup"),
    ),
    GroupDef::boxed(GroupId::Data, PageId::General, Some("settings.group_data")),
    GroupDef::boxed(
        GroupId::Colors,
        PageId::Appearance,
        Some("settings.group_colors"),
    ),
    GroupDef::boxed(
        GroupId::Type,
        PageId::Appearance,
        Some("settings.group_type"),
    ),
    GroupDef::boxed(
        GroupId::Shown,
        PageId::Browsing,
        Some("settings.group_shown"),
    ),
    GroupDef::boxed(
        GroupId::Clicking,
        PageId::Browsing,
        Some("settings.group_clicking"),
    ),
    GroupDef::boxed(
        GroupId::ViewSort,
        PageId::Browsing,
        Some("settings.group_view_sort"),
    )
    .note("settings.group_view_sort_note"),
    GroupDef::boxed(
        GroupId::Details,
        PageId::Browsing,
        Some("settings.group_details"),
    ),
    GroupDef::boxed(
        GroupId::Tabs,
        PageId::TabsWindows,
        Some("settings.group_tabs"),
    ),
    GroupDef::boxed(
        GroupId::Windows,
        PageId::TabsWindows,
        Some("settings.group_windows"),
    ),
    GroupDef::boxed(
        GroupId::Sidebar,
        PageId::SidebarHome,
        Some("settings.group_sidebar"),
    ),
    GroupDef::boxed(
        GroupId::Copy,
        PageId::FileOps,
        Some("settings.group_file_ops"),
    ),
    GroupDef::boxed(
        GroupId::Delete,
        PageId::FileOps,
        Some("settings.group_delete"),
    ),
    GroupDef::boxed(GroupId::SearchTop, PageId::Search, None),
    #[cfg(marke_intents)]
    GroupDef::boxed(
        GroupId::QuickSearch,
        PageId::Search,
        Some("settings.mac_quick_search"),
    )
    .needs(global_search_on),
    GroupDef::boxed(
        GroupId::Index,
        PageId::Search,
        Some("settings.search_index"),
    )
    .needs(global_search_on),
    GroupDef::boxed(
        GroupId::Scope,
        PageId::Search,
        Some("settings.search_scope"),
    )
    .needs(global_search_on),
    GroupDef::boxed(
        GroupId::Network,
        PageId::Search,
        Some("settings.search_network"),
    )
    .note("settings.search_network_desc")
    .needs(global_search_on),
    GroupDef::boxed(
        GroupId::Ranking,
        PageId::Search,
        Some("settings.search_ranking"),
    ),
    GroupDef::boxed(GroupId::Menu, PageId::ContextMenu, None),
    GroupDef::bare(GroupId::OwnCommands, PageId::ContextMenu),
    GroupDef::bare(GroupId::OpenWith, PageId::ContextMenu),
    GroupDef::bare(GroupId::Keys, PageId::Shortcuts),
    GroupDef::bare(GroupId::IntegrationNote, PageId::Integration),
    GroupDef::boxed(
        GroupId::WindowsShell,
        PageId::Integration,
        Some(if cfg!(windows) {
            "settings.group_windows_shell"
        } else {
            "settings.group_desktop_linux"
        }),
    ),
    GroupDef::boxed(
        GroupId::Programs,
        PageId::Integration,
        Some("settings.group_programs"),
    ),
    GroupDef::bare(GroupId::AboutHead, PageId::About),
    GroupDef::boxed(GroupId::AboutRows, PageId::About, None),
    GroupDef::boxed(
        GroupId::AboutAdvanced,
        PageId::About,
        Some("settings.group_advanced"),
    ),
];

pub(super) type Draw = fn(&Page<'_>, &mut Context<SettingsPanel>) -> AnyElement;

pub(super) type Shown = fn(&Page<'_>) -> bool;

#[derive(Clone, Copy)]
pub(super) struct Value {
    pub(super) differs: fn(&Settings, &Settings) -> bool,
    pub(super) copy: fn(&mut Settings, &Settings),
    pub(super) words: fn(&Settings) -> Cow<'static, str>,
    report: fn(&Settings) -> Option<String>,
}

#[derive(Clone, Copy)]
pub(super) enum Holds {
    Nothing,
    Value(Value),
    UserData(fn(&Settings, &Settings) -> bool),
}

pub(super) struct Row {
    pub(super) key: &'static str,
    pub(super) page: PageId,
    pub(super) group: GroupId,
    pub(super) order: u16,
    pub(super) sub: bool,
    pub(super) title: &'static str,
    pub(super) keywords: &'static [&'static str],
    pub(super) holds: Holds,
    pub(super) windows: bool,
    pub(super) shown: Option<Shown>,
    pub(super) draw: Draw,
}

impl Row {
    const fn new(
        (page, group, order): (PageId, GroupId, u16),
        key: &'static str,
        title: &'static str,
        draw: Draw,
    ) -> Self {
        Self {
            key,
            page,
            group,
            order,
            sub: false,
            title,
            keywords: &[],
            holds: Holds::Nothing,
            windows: false,
            shown: None,
            draw,
        }
    }

    const fn windows(mut self) -> Self {
        self.windows = true;
        self
    }

    const fn sub(mut self) -> Self {
        self.sub = true;
        self
    }

    const fn holds(mut self, holds: Holds) -> Self {
        self.holds = holds;
        self
    }

    const fn words(mut self, keywords: &'static [&'static str]) -> Self {
        self.keywords = keywords;
        self
    }

    const fn when(mut self, shown: Shown) -> Self {
        self.shown = Some(shown);
        self
    }

    pub(super) const fn value(&self) -> Option<Value> {
        match self.holds {
            Holds::Value(value) => Some(value),
            Holds::Nothing | Holds::UserData(_) => None,
        }
    }

    pub(super) fn modified(&self, s: &Settings) -> bool {
        self.value()
            .is_some_and(|v| with_defaults(|d| (v.differs)(s, d)))
    }
}

macro_rules! plain {
    ($field:ident, $words:expr) => {
        plain!($field, $words, |s| Some(said(s.$field)))
    };
    ($field:ident, $words:expr, $report:expr) => {
        Holds::Value(Value {
            differs: |s, d| s.$field != d.$field,
            copy: |to, from| to.$field.clone_from(&from.$field),
            words: $words,
            report: $report,
        })
    };
}

macro_rules! private {
    ($field:ident, $words:expr) => {
        plain!($field, $words, |_| None)
    };
}

macro_rules! user_data {
    ($($field:ident),+) => {
        Holds::UserData(|s, d| $(s.$field != d.$field)||+)
    };
}

macro_rules! on_off {
    ($field:ident) => {
        plain!($field, |s| on_off(s.$field))
    };
}

macro_rules! home_part {
    ($part:expr) => {
        Holds::Value(Value {
            differs: |s, d| s.home_own_hidden($part) != d.home_own_hidden($part),
            copy: |to, from| to.set_home_own_hidden($part, from.home_own_hidden($part)),
            words: |s| on_off(!s.home_own_hidden($part)),
            report: |s| Some(said(!s.home_own_hidden($part))),
        })
    };
}

fn said<T: Copy + std::fmt::Debug>(value: T) -> String {
    format!("{value:?}")
}

pub(super) fn on_off(on: bool) -> Cow<'static, str> {
    if on {
        t!("onboarding.on")
    } else {
        t!("onboarding.off")
    }
}

pub(super) fn label_of<T: PartialEq>(
    options: &[(T, Cow<'static, str>)],
    value: &T,
) -> Cow<'static, str> {
    options
        .iter()
        .find(|(v, _)| v == value)
        .map_or(Cow::Borrowed(""), |(_, label)| label.clone())
}

fn command_words(line: &str) -> Cow<'static, str> {
    if line.is_empty() {
        t!("settings.value_none")
    } else {
        Cow::Owned(line.to_owned())
    }
}

pub(super) static ROWS: &[Row] = &[
    #[cfg(not(target_os = "macos"))]
    Row::new(
        (P::General, G::GeneralNote, 10),
        "portable-general",
        "settings.portable",
        general::portable_note,
    )
    .when(|_| crate::paths::is_portable()),
    #[cfg(marke_intents)]
    Row::new(
        (P::General, G::MacService, 5),
        "mac-service",
        "settings.mac_service_status",
        startup::mac_service,
    )
    .words(&[
        "background",
        "service",
        "start",
        "stop",
        "restart",
        "running",
    ]),
    #[cfg(marke_intents)]
    Row::new(
        (P::General, G::MacService, 10),
        "mac-login",
        "settings.mac_login",
        startup::mac_login,
    )
    .words(&[
        "start at login",
        "service",
        "background",
        "quick search",
        "startup",
        "autostart",
    ]),
    #[cfg(marke_intents)]
    Row::new(
        (P::General, G::MacKeyboard, 15),
        "mac-keyboard",
        "settings.mac_keyboard",
        general::keyboard,
    )
    .words(&["keyboard", "remap", "ctrl", "shortcuts", "karabiner"]),
    #[cfg(marke_intents)]
    Row::new(
        (P::General, G::MacSwitcher, 20),
        "mac-window-switcher",
        "settings.mac_window_switcher",
        general::window_switcher,
    )
    .words(&[
        "alt tab",
        "alt-tab",
        "option tab",
        "option-tab",
        "previews",
        "switcher",
    ])
    .holds(plain!(mac_window_switcher, |s| label_of(
        &general::window_switcher_mode_options(),
        &s.mac_window_switcher
    ))),
    #[cfg(marke_intents)]
    Row::new(
        (P::General, G::MacSwitcher, 22),
        "mac-window-switcher-mode",
        "settings.mac_window_switcher_mode",
        general::window_switcher_mode,
    )
    .when(|p| p.s.mac_window_switcher.is_enabled())
    .sub()
    .words(&[
        "alt tab",
        "option tab",
        "foreground",
        "background",
        "active",
        "switcher",
    ]),
    #[cfg(marke_intents)]
    Row::new(
        (P::General, G::MacSwitcher, 24),
        "mac-window-previews",
        "settings.mac_window_previews",
        general::window_switcher_previews,
    )
    .when(|p| p.s.mac_window_switcher.is_enabled())
    .sub()
    .words(&[
        "alt tab",
        "option tab",
        "previews",
        "screen recording",
        "switcher",
    ])
    .holds(on_off!(mac_window_previews)),
    #[cfg(marke_intents)]
    Row::new(
        (P::General, G::GeneralQuickSearch, 10),
        "mac-quick-enabled-general",
        "settings.mac_quick_enabled",
        general::quick_search_enabled,
    )
    .words(&[
        "quick search",
        "universal search",
        "search bar",
        "shortcut",
        "spotlight",
        "background",
    ]),
    #[cfg(marke_intents)]
    Row::new(
        (P::General, G::GeneralQuickSearch, 20),
        "mac-quick-key-general",
        "settings.mac_quick_key",
        general::quick_search_key,
    )
    .sub()
    .words(&["quick search", "universal search", "search bar", "shortcut"]),
    #[cfg(marke_intents)]
    Row::new(
        (P::General, G::GeneralQuickSearch, 30),
        "mac-quick-glass-style",
        "Quick Search appearance",
        general::quick_search_glass_style,
    )
    .sub()
    .words(&[
        "glass",
        "liquid",
        "ui",
        "theme",
        "appearance",
        "pill",
        "quick search",
    ]),
    #[cfg(marke_intents)]
    Row::new(
        (P::General, G::GeneralQuickSearch, 35),
        "mac-quick-layout",
        "Quick Search layout",
        general::quick_search_layout,
    )
    .sub()
    .words(&["quick search", "list", "tiles", "grid", "layout", "preview"]),
    #[cfg(marke_intents)]
    Row::new(
        (P::General, G::GeneralQuickSearch, 40),
        "mac-quick-compact-empty",
        "Hide empty results panel",
        general::quick_search_compact_empty,
    )
    .sub()
    .words(&["empty", "compact", "hide", "nothing", "quick search"]),
    #[cfg(marke_intents)]
    Row::new(
        (P::General, G::GeneralQuickSearch, 45),
        "mac-quick-previews",
        "Show image & video thumbnails in Quick Search",
        general::quick_search_previews,
    )
    .sub()
    .words(&["thumbnail", "preview", "image", "video", "quick search"])
    .holds(on_off!(mac_quick_previews)),
    #[cfg(marke_intents)]
    Row::new(
        (P::General, G::MacClipboard, 10),
        "mac-clipboard-enabled",
        "Clipboard history & CopyQ search",
        general::quick_search_clipboard_enabled,
    )
    .words(&[
        "clipboard",
        "copyq",
        "history",
        "paste",
        "pin",
        "quick search",
    ])
    .holds(on_off!(mac_clipboard_enabled)),
    #[cfg(marke_intents)]
    Row::new(
        (P::General, G::MacClipboard, 20),
        "mac-clipboard-limit",
        "Clipboard history limit",
        general::quick_search_clipboard_limit,
    )
    .sub()
    .words(&["clipboard", "limit", "history", "max", "items"]),
    #[cfg(marke_intents)]
    Row::new(
        (P::General, G::MacIntegration, 10),
        "mac-win-e-enabled",
        "Open Marke with ⌘E (Win+E)",
        general::quick_search_win_e,
    )
    .words(&["win+e", "windows+e", "cmd+e", "finder", "open", "shortcut"])
    .holds(on_off!(mac_win_e_enabled)),
    #[cfg(marke_intents)]
    Row::new(
        (P::General, G::MacIntegration, 15),
        "mac-file-viewer",
        "settings.mac_viewer",
        startup::mac_viewer,
    )
    .words(&[
        "show in folder",
        "browser",
        "downloads",
        "finder",
        "reveal",
        "file viewer",
    ]),
    Row::new(
        (P::General, G::GeneralTop, 10),
        "language",
        "settings.language",
        general::language,
    )
    .words(&["locale", "translation"])
    .holds(plain!(
        language,
        |s| label_of(&general::language_options(), &s.language),
        |s| Some(match s.language {
            Language::System => "System".to_owned(),
            Language::Is(lang) => lang.code.to_owned(),
        })
    )),
    #[cfg(not(target_os = "macos"))]
    Row::new(
        (P::General, G::Startup, 10),
        "autostart",
        startup::AUTOSTART_TITLE,
        startup::autostart,
    )
    .windows()
    .holds(on_off!(autostart)),
    #[cfg(not(target_os = "macos"))]
    Row::new(
        (P::General, G::Startup, 20),
        "tray-icon",
        "settings.tray",
        startup::tray_icon,
    )
    .words(&["notification area", "system tray"])
    .holds(on_off!(tray_icon)),
    #[cfg(not(target_os = "macos"))]
    Row::new(
        (P::General, G::Startup, 30),
        "keep-running",
        "settings.keep_running",
        startup::keep_running,
    )
    .words(&["background"])
    .windows()
    .holds(on_off!(keep_running)),
    Row::new(
        (P::General, G::Data, 10),
        "backup",
        "backup.title",
        general::backup,
    )
    .words(&["export", "import"]),
    Row::new(
        (P::General, G::Data, 20),
        "reset-all",
        "settings.reset_all",
        reset::reset_all_row,
    )
    .words(&["defaults", "factory"]),
    Row::new(
        (P::Appearance, G::Colors, 10),
        "theme",
        "settings.theme",
        appearance::theme,
    )
    .words(&["dark mode", "light mode"])
    .holds(plain!(theme, |s| appearance::theme_label(s.theme))),
    Row::new(
        (P::Appearance, G::Colors, 20),
        "dark-style",
        "settings.dark_style",
        appearance::dark_style,
    )
    .sub()
    .words(&["dark gray", "pure black", "oled"])
    .holds(plain!(dark_shade, |s| label_of(
        &appearance::dark_style_options(),
        &s.dark_shade
    ))),
    Row::new(
        (P::Appearance, G::Colors, 30),
        "accent",
        "settings.accent",
        appearance::accent,
    )
    .words(&["color", "colour", "custom"])
    .holds(plain!(accent, |s| Cow::Owned(appearance::accent_label(
        s.accent
    )))),
    Row::new(
        (P::Appearance, G::Colors, 40),
        "material",
        "settings.material",
        appearance::material,
    )
    .when(appearance::material_shown)
    .words(&["mica", "acrylic", "material", "transparency"])
    .holds(plain!(material, |s| label_of(
        &appearance::material_options(),
        &s.material
    ))),
    Row::new(
        (P::Appearance, G::Colors, 50),
        "tint",
        "settings.tint",
        appearance::tint,
    )
    .sub()
    .words(&["sidebar color"])
    .holds(plain!(tint, |s| Cow::Owned(appearance::tint_label(s.tint)))),
    Row::new(
        (P::Appearance, G::Colors, 60),
        "background",
        "settings.background",
        appearance::background,
    )
    .words(&["wallpaper", "opacity"])
    .holds(Holds::Value(Value {
        differs: |s, d| {
            s.background_image != d.background_image || s.background_opacity != d.background_opacity
        },
        copy: |to, from| {
            to.background_image.clone_from(&from.background_image);
            to.background_opacity = from.background_opacity;
        },
        words: |s| {
            s.background_image
                .as_ref()
                .and_then(|p| p.file_name())
                .map_or_else(
                    || t!("settings.background_none"),
                    |name| Cow::Owned(name.to_string_lossy().into_owned()),
                )
        },
        report: |_| None,
    })),
    Row::new(
        (P::Appearance, G::Colors, 70),
        "file-icons",
        "settings.file_icons",
        appearance::file_icons,
    )
    .words(&["icon theme", "folder icons", "explorer icons", "app icons"])
    .holds(plain!(file_icons, |s| label_of(
        &appearance::file_icons_options(),
        &s.file_icons
    ))),
    Row::new(
        (P::Appearance, G::Type, 10),
        "font",
        "settings.font",
        appearance::font,
    )
    .holds(private!(font, |s| if s.font.is_empty() {
        t!("settings.font_default")
    } else {
        Cow::Owned(s.font.clone())
    })),
    Row::new(
        (P::Appearance, G::Type, 11),
        "font-weight",
        "settings.font_weight",
        appearance::font_weight,
    )
    .sub()
    .when(appearance::has_text_weights)
    .words(&["bold", "semibold", "light", "thickness"])
    .holds(plain!(font_weight, |s| Cow::Owned(
        s.font_weight.to_string()
    ))),
    Row::new(
        (P::Appearance, G::Type, 12),
        "text-size",
        "settings.text_size",
        appearance::text_size,
    )
    .sub()
    .words(&["font size", "bigger text", "larger"])
    .holds(plain!(text_size, |s| s.text_size.map_or_else(
        || t!(
            "settings.text_size_system",
            percent = theme::system_text_size_pct()
        ),
        |pct| Cow::Owned(format!("{pct}%"))
    ))),
    Row::new(
        (P::Appearance, G::Type, 20),
        "ui-scale",
        "settings.ui_scale",
        appearance::ui_scale,
    )
    .words(&["zoom", "size"])
    .holds(plain!(ui_scale, |s| Cow::Owned(format!("{}%", s.ui_scale)))),
    Row::new(
        (P::Appearance, G::Type, 30),
        "density",
        "settings.list_density",
        appearance::density,
    )
    .sub()
    .holds(plain!(density, |s| label_of(
        &appearance::density_options(),
        &s.density
    ))),
    Row::new(
        (P::Appearance, G::Type, 40),
        "layout",
        "settings.layout",
        arrangement::layout_row,
    )
    .sub()
    .words(&[
        "edit layout",
        "reset layout",
        "hidden items",
        "arrange",
        "customize",
    ]),
    Row::new(
        (P::Browsing, G::Shown, 10),
        "show-hidden",
        "settings.show_hidden",
        files::show_hidden,
    )
    .holds(on_off!(show_hidden)),
    Row::new(
        (P::Browsing, G::Shown, 20),
        "hide-dotfiles",
        "settings.hide_dotfiles",
        files::hide_dotfiles,
    )
    .sub()
    .holds(on_off!(hide_dotfiles)),
    Row::new(
        (P::Browsing, G::Shown, 30),
        "show-protected",
        "settings.show_protected",
        files::show_protected,
    )
    .sub()
    .words(&["system files"])
    .holds(on_off!(show_protected)),
    Row::new(
        (P::Browsing, G::Shown, 40),
        "show-extensions",
        "settings.show_extensions",
        files::show_extensions,
    )
    .holds(on_off!(show_extensions)),
    Row::new(
        (P::Browsing, G::Shown, 50),
        "show-thumbnails",
        "settings.show_thumbnails",
        files::thumbnails,
    )
    .words(&["cache"])
    .holds(on_off!(show_thumbnails)),
    Row::new(
        (P::Browsing, G::Shown, 60),
        "network-thumbnails",
        "settings.network_thumbnails",
        files::network_thumbnails,
    )
    .sub()
    .words(&["settings.network_thumbnails_words"])
    .holds(on_off!(network_thumbnails)),
    Row::new(
        (P::Browsing, G::Shown, 65),
        "status-marks",
        "settings.status_marks",
        files::status_marks,
    )
    .words(&[
        "git",
        "svn",
        "tortoise",
        "version control",
        "overlay",
        "badge",
        "google drive",
    ])
    .holds(on_off!(status_marks)),
    Row::new((P::Browsing, G::Shown, 67), "tags", "tag.list", files::tags)
        .words(&["label", "bookmark", "color", "tag.turn_off"])
        .holds(on_off!(tags_on)),
    Row::new(
        (P::Browsing, G::Shown, 70),
        "folder-sizes",
        "settings.folder_sizes",
        files::folder_sizes,
    )
    .holds(on_off!(folder_sizes)),
    Row::new(
        (P::Browsing, G::Clicking, 10),
        "single-click",
        "settings.single_click",
        files::single_click,
    )
    .holds(on_off!(single_click)),
    Row::new(
        (P::Browsing, G::Clicking, 20),
        "point-to-select",
        "settings.point_to_select",
        files::point_to_select,
    )
    .when(|p| p.s.single_click)
    .sub()
    .holds(on_off!(point_to_select)),
    Row::new(
        (P::Browsing, G::Clicking, 25),
        "archives-as-folders",
        "settings.archives_as_folders",
        files::archives_as_folders,
    )
    .words(&[
        "zip",
        "rar",
        "7z",
        "winrar",
        "double click",
        "default program",
    ])
    .holds(on_off!(archives_as_folders)),
    Row::new(
        (P::Browsing, G::Clicking, 30),
        "show-checkboxes",
        "settings.checkboxes",
        files::selection_boxes,
    )
    .holds(on_off!(show_checkboxes)),
    Row::new(
        (P::Browsing, G::Clicking, 40),
        "status-chip",
        "settings.status_chip",
        files::status_chip,
    )
    .holds(on_off!(status_chip)),
    Row::new(
        (P::Browsing, G::Clicking, 50),
        "double-click-up",
        "settings.double_click_up",
        files::double_click_up,
    )
    .holds(on_off!(double_click_up)),
    Row::new(
        (P::Browsing, G::Clicking, 60),
        "nav-scope",
        "settings.nav_scope",
        files::nav_scope,
    )
    .words(&["back", "forward", "history"])
    .holds(plain!(nav_scope, |s| label_of(
        &files::nav_scope_options(),
        &s.nav_scope
    ))),
    Row::new(
        (P::Browsing, G::Clicking, 70),
        "swipe-nav",
        "settings.swipe_nav",
        files::swipe_nav,
    )
    .sub()
    .words(&["touchpad", "gesture"])
    .holds(on_off!(swipe_nav)),
    Row::new(
        (P::Browsing, G::Clicking, 80),
        "preview",
        "settings.preview",
        files::preview_pane,
    )
    .holds(on_off!(preview_pane)),
    Row::new(
        (P::Browsing, G::ViewSort, 10),
        "default-view",
        "settings.default_view",
        sorting::default_view,
    )
    .words(&[
        "details",
        "list",
        "icons",
        "columns",
        "photos",
        "icon size",
        "picture size",
    ])
    .holds(Holds::Value(Value {
        differs: |s, d| {
            let view = sorting::DefaultView::of(s);
            view != sorting::DefaultView::of(d)
                || (view.sized() && s.default_icon_size != d.default_icon_size)
        },
        copy: |to, from| {
            to.default_view = from.default_view;
            to.default_icon_size = from.default_icon_size;
        },
        words: |s| {
            let view = sorting::DefaultView::of(s);
            let words = label_of(&sorting::default_view_options(), &view);
            if view.sized() {
                Cow::Owned(format!("{words}, {}", sorting::default_size_label(s)))
            } else {
                words
            }
        },
        report: |s| {
            let view = said(s.default_view);
            let size = sorting::DefaultView::of(s)
                .sized()
                .then(|| format!(" {:?}", s.default_icon_size));
            Some(view + size.as_deref().unwrap_or_default())
        },
    })),
    Row::new(
        (P::Browsing, G::ViewSort, 20),
        "sort-by",
        "settings.sort_by",
        sorting::sort_by,
    )
    .holds(plain!(sort_by, |s| label_of(
        &sorting::sort_by_options(),
        &s.sort_by
    ))),
    Row::new(
        (P::Browsing, G::ViewSort, 30),
        "sort-direction",
        "settings.sort_direction",
        sorting::sort_direction,
    )
    .sub()
    .holds(plain!(sort_descending, |s| label_of(
        &sorting::direction_options(),
        &s.sort_descending
    ))),
    Row::new(
        (P::Browsing, G::ViewSort, 40),
        "folders",
        "settings.folders",
        sorting::folder_order,
    )
    .sub()
    .holds(plain!(folders, |s| label_of(
        &sorting::folder_order_options(),
        &s.folders
    ))),
    Row::new(
        (P::Browsing, G::ViewSort, 50),
        "folder-views",
        "settings.folder_views",
        sorting::folder_views,
    )
    .holds(on_off!(remember_folder_views)),
    Row::new(
        (P::Browsing, G::Details, 10),
        "columns",
        "settings.columns",
        sorting::columns,
    )
    .holds(Holds::Value(Value {
        differs: |s, d| {
            crate::prefs::Col::MOVABLE
                .iter()
                .any(|c| c.enabled_in(s) != c.enabled_in(d))
                || crate::prefs::parse_order(&s.column_order)
                    != crate::prefs::parse_order(&d.column_order)
        },
        copy: |to, from| {
            for col in crate::prefs::Col::MOVABLE {
                let on = col.enabled_in(from);
                if let Some(shown) = col.setting(to) {
                    *shown = on;
                }
            }
            to.column_order.clone_from(&from.column_order);
        },
        words: |s| {
            Cow::Owned(
                crate::prefs::parse_order(&s.column_order)
                    .iter()
                    .filter(|c| c.enabled_in(s))
                    .map(|c| c.label().into_owned())
                    .collect::<Vec<_>>()
                    .join(", "),
            )
        },
        report: |s| {
            let shown = crate::prefs::parse_order(&s.column_order)
                .into_iter()
                .filter(|c| c.enabled_in(s))
                .map(said);
            Some(shown.collect::<Vec<_>>().join(" "))
        },
    })),
    Row::new(
        (P::Browsing, G::Details, 20),
        "dates",
        "settings.dates",
        sorting::dates,
    )
    .holds(plain!(full_dates, |s| label_of(
        &sorting::dates_options(),
        &s.full_dates
    ))),
    Row::new(
        (P::Browsing, G::Details, 30),
        "size-units",
        "settings.size_units",
        sorting::size_units,
    )
    .words(&["kb", "bytes"])
    .holds(plain!(decimal_sizes, |s| label_of(
        &sorting::size_units_options(),
        &s.decimal_sizes
    ))),
    Row::new(
        (P::Browsing, G::Details, 35),
        "kb-sizes",
        "settings.kb_sizes",
        sorting::kb_sizes,
    )
    .words(&["kb", "kilobytes", "explorer"])
    .holds(on_off!(kb_sizes)),
    Row::new(
        (P::Browsing, G::Details, 40),
        "group-rows",
        "settings.group_rows",
        sorting::group_rows,
    )
    .holds(Holds::Value(Value {
        differs: |s, d| {
            sorting::group_pick_of(s) != sorting::group_pick_of(d)
                || s.group_folders_own != d.group_folders_own
        },
        copy: |to, from| {
            to.group_rows = from.group_rows;
            to.group_by = from.group_by;
            to.group_folders_own = from.group_folders_own;
        },
        words: |s| {
            let mut words = label_of(&sorting::group_options(), &sorting::group_pick_of(s));
            if s.group_folders_own {
                words = Cow::Owned(format!(
                    "{words}, {}",
                    crate::explorer::GroupPick::FoldersOwn.label()
                ));
            }
            words
        },
        report: |s| {
            let own = if s.group_folders_own {
                " FoldersOwn"
            } else {
                ""
            };
            Some(said(sorting::group_pick_of(s)) + own)
        },
    })),
    Row::new(
        (P::Browsing, G::Details, 50),
        "details-tree",
        "settings.details_tree",
        sorting::details_tree,
    )
    .words(&["expand", "tree"])
    .holds(on_off!(details_tree)),
    Row::new(
        (P::TabsWindows, G::Tabs, 10),
        "tabs",
        "settings.tabs",
        tabs_sidebar::tab_layout,
    )
    .words(&["vertical", "horizontal", "top", "side"])
    .holds(plain!(tab_layout, |s| label_of(
        &tabs_sidebar::tab_layout_options(),
        &s.tab_layout
    ))),
    Row::new(
        (P::TabsWindows, G::Tabs, 15),
        "double-click-closes-tab",
        "settings.double_click_closes_tab",
        tabs_sidebar::tab_double_click,
    )
    .sub()
    .words(&["close", "double click"])
    .holds(on_off!(double_click_closes_tab)),
    Row::new(
        (P::TabsWindows, G::Tabs, 20),
        "one-tab-per-folder",
        "settings.one_tab_per_folder",
        tabs_sidebar::one_tab_per_folder,
    )
    .holds(on_off!(one_tab_per_folder)),
    Row::new(
        (P::TabsWindows, G::Tabs, 30),
        "new-tab",
        "settings.new_tab",
        tabs_sidebar::new_tab,
    )
    .words(&["ctrl+t"])
    .holds(plain!(new_tab, |s| label_of(
        &tabs_sidebar::new_tab_options(s.home_on()),
        &s.new_tab
    ))),
    Row::new(
        (P::TabsWindows, G::Tabs, 31),
        "new-tab-folder",
        "settings.folder_to_open",
        tabs_sidebar::new_tab_folder,
    )
    .sub()
    .when(|p| p.s.new_tab == NewTabAction::Folder),
    Row::new(
        (P::TabsWindows, G::Tabs, 40),
        "last-tab",
        "settings.last_tab",
        tabs_sidebar::last_tab,
    )
    .holds(plain!(last_tab, |s| label_of(
        &tabs_sidebar::last_tab_options(s.home_on()),
        &s.last_tab
    ))),
    Row::new(
        (P::TabsWindows, G::Windows, 10),
        "start",
        "settings.start",
        startup::start_location,
    )
    .words(&["startup", "session", "settings.start_words"])
    .holds(plain!(start_location, |s| label_of(
        &startup::start_options(s.home_on()),
        &startup::start_shown(s)
    ))),
    Row::new(
        (P::TabsWindows, G::Windows, 11),
        "start-folder",
        "settings.folder_to_open",
        startup::start_folder,
    )
    .sub()
    .when(|p| p.s.start_location == StartLocation::Folder),
    Row::new(
        (P::TabsWindows, G::Windows, 20),
        "single-window",
        "settings.single_window",
        startup::single_window,
    )
    .holds(on_off!(single_window)),
    Row::new(
        (P::SidebarHome, G::Sidebar, 10),
        "sidebar-peek",
        "settings.sidebar_peek",
        tabs_sidebar::sidebar_peek,
    )
    .words(&["hover", "edge"])
    .holds(Holds::Value(Value {
        differs: |s, d| s.peek_at() != d.peek_at(),
        copy: |to, from| to.set_peek_at(from.peek_at()),
        words: |s| label_of(&tabs_sidebar::sidebar_peek_options(), &s.peek_at()),
        report: |s| Some(said(s.peek_at())),
    })),
    Row::new(
        (P::SidebarHome, G::Sidebar, 20),
        "sidebar-follow",
        "settings.sidebar_follow",
        tabs_sidebar::sidebar_follow,
    )
    .words(&["this pc", "expand", "collapse", "tree", "navigation"])
    .holds(on_off!(sidebar_follow)),
    #[cfg(target_os = "macos")]
    Row::new(
        (P::SidebarHome, G::Sidebar, 25),
        "mac-shared",
        "settings.mac_shared",
        tabs_sidebar::shared,
    )
    .words(&["shared", "public", "users", "permissions"])
    .holds(on_off!(mac_shared)),
    #[cfg(target_os = "macos")]
    Row::new(
        (P::SidebarHome, G::Sidebar, 30),
        "mac-external",
        "settings.mac_external",
        tabs_sidebar::external,
    )
    .words(&["external", "disk", "usb", "volumes", "media"])
    .holds(on_off!(mac_external)),
    Row::new(
        (P::SidebarHome, G::Sidebar, 40),
        "recycle-pinned",
        "settings.recycle_pinned",
        tabs_sidebar::recycle_pinned,
    )
    .when(|_| !cfg!(target_os = "macos"))
    .words(&["recycle bin", "favorites"])
    .holds(on_off!(recycle_pinned)),
    Row::new(
        (P::SidebarHome, G::Sidebar, 42),
        "home-shown",
        "home.title",
        tabs_sidebar::home_shown,
    )
    .words(&["home", "hide", "sections"]),
    Row::new(
        (P::SidebarHome, G::Sidebar, 44),
        "home-favorites",
        "sidebar.favorites",
        tabs_sidebar::home_favorites,
    )
    .sub()
    .words(&["home", "hide"])
    .holds(home_part!(HomePart::Favorites)),
    Row::new(
        (P::SidebarHome, G::Sidebar, 46),
        "home-drives",
        "home.drives",
        tabs_sidebar::home_drives,
    )
    .sub()
    .words(&["home", "hide", "disks"])
    .holds(home_part!(HomePart::Drives)),
    Row::new(
        (P::SidebarHome, G::Sidebar, 48),
        "home-network",
        "home.network",
        tabs_sidebar::home_network,
    )
    .sub()
    .words(&["home", "hide", "shares"])
    .holds(home_part!(HomePart::Network)),
    Row::new(
        (P::SidebarHome, G::Sidebar, 50),
        "home-recent-files",
        "home.recent",
        tabs_sidebar::home_recent_files,
    )
    .sub()
    .words(&["home", "hide", "history", "privacy"])
    .holds(on_off!(home_recent_files)),
    #[cfg(target_os = "macos")]
    Row::new(
        (P::FileOps, G::Copy, 5),
        "mac-disk-access",
        "settings.mac_disk_access",
        files::disk_access,
    )
    .words(&[
        "macOS",
        "privacy",
        "permissions",
        "filesystem",
        "protected folders",
    ]),
    Row::new(
        (P::FileOps, G::Copy, 10),
        "drag-default",
        "settings.drag_default",
        files::drag_default,
    )
    .words(&["drag", "drop", "move"])
    .holds(plain!(drag_default, |s| label_of(
        &files::drag_default_options(),
        &s.drag_default
    ))),
    Row::new(
        (P::FileOps, G::Copy, 20),
        "fast-copy",
        "settings.fast_copy",
        files::fast_copy,
    )
    .when(|_| cfg!(windows))
    .holds(on_off!(fast_copy)),
    Row::new(
        (P::FileOps, G::Copy, 30),
        "queue-same-drive",
        "settings.queue_same_drive",
        files::queue_same_drive,
    )
    .holds(on_off!(queue_same_drive)),
    Row::new(
        (P::FileOps, G::Copy, 40),
        "verify-copies",
        "settings.verify_copies",
        files::verify_copies,
    )
    .holds(on_off!(verify_copies)),
    Row::new(
        (P::FileOps, G::Delete, 10),
        "fast-recycle",
        "settings.fast_recycle",
        files::fast_recycle,
    )
    .words(&["recycle bin", "delete"])
    .when(|_| cfg!(windows))
    .holds(on_off!(fast_recycle)),
    Row::new(
        (P::FileOps, G::Delete, 20),
        "confirm-recycle",
        "settings.confirm_recycle",
        files::confirm_recycle,
    )
    .words(&["delete"])
    .holds(on_off!(confirm_recycle)),
    Row::new(
        (P::FileOps, G::Delete, 30),
        "warn-extension",
        "settings.warn_extension",
        files::warn_extension,
    )
    .words(&["rename"])
    .holds(on_off!(warn_extension_change)),
    Row::new(
        (P::Search, G::SearchTop, 10),
        "global-search",
        "settings.global_search",
        search_page::global_search,
    )
    .words(&["index", "this pc"])
    .holds(on_off!(global_search)),
    Row::new(
        (P::Search, G::SearchTop, 20),
        "search-default",
        "settings.search_default",
        search_page::search_default,
    )
    .sub()
    .words(&["ctrl+f"])
    .holds(plain!(search_default, |s| s.search_default.label())),
    #[cfg(marke_intents)]
    Row::new(
        (P::Search, G::QuickSearch, 10),
        "mac-quick-enabled",
        "settings.mac_quick_enabled",
        search_page::mac_quick_enabled,
    )
    .words(&["quick search", "shortcut", "spotlight", "background"])
    .holds(on_off!(mac_quick_enabled)),
    #[cfg(marke_intents)]
    Row::new(
        (P::Search, G::QuickSearch, 20),
        "mac-quick-key",
        "settings.mac_quick_key",
        search_page::mac_quick_key,
    )
    .sub()
    .words(&["quick search", "shortcut", "spotlight", "background"])
    .holds(plain!(
        mac_quick_key,
        |s| Cow::Owned(s.mac_quick_key.clone()),
        |_| None
    )),
    #[cfg(marke_intents)]
    Row::new(
        (P::Search, G::QuickSearch, 30),
        "mac-quick-files",
        "settings.mac_quick_files",
        search_page::mac_quick_files,
    )
    .sub()
    .words(&["quick search", "shortcut", "spotlight", "background"])
    .holds(on_off!(mac_quick_files)),
    #[cfg(marke_intents)]
    Row::new(
        (P::Search, G::QuickSearch, 40),
        "mac-quick-folders",
        "settings.mac_quick_folders",
        search_page::mac_quick_folders,
    )
    .sub()
    .words(&["quick search", "shortcut", "spotlight", "background"])
    .holds(on_off!(mac_quick_folders)),
    #[cfg(marke_intents)]
    Row::new(
        (P::Search, G::QuickSearch, 50),
        "mac-quick-volumes",
        "settings.mac_quick_volumes",
        search_page::mac_quick_volumes,
    )
    .sub()
    .words(&["quick search", "shortcut", "spotlight", "background"])
    .holds(on_off!(mac_quick_volumes)),
    Row::new(
        (P::Search, G::Index, 5),
        "index-status",
        "settings.index_status",
        search_page::index_status,
    )
    .words(&["items", "busy", "changes", "folders", "exclude", "hot"]),
    Row::new(
        (P::Search, G::Index, 10),
        "search-skip-build",
        "settings.skip_build_dirs",
        search_page::skip_build,
    )
    .words(&["node_modules", "target"])
    .holds(on_off!(search_skip_build_dirs)),
    Row::new(
        (P::Search, G::Index, 20),
        "search-service",
        "settings.service",
        search_page::service,
    )
    .when(|_| cfg!(windows) || cfg!(target_os = "linux"))
    .words(&["live updates", "usn", "fanotify"]),
    Row::new(
        (P::Search, G::Scope, 10),
        "search-drives",
        "settings.search_scope",
        search_page::drives,
    )
    .words(&["exclude", "drives", "default", "temp", "cache", "winsxs"])
    .holds(user_data!(
        search_skipped_drives,
        search_excluded,
        search_defaults_added_back
    )),
    Row::new(
        (P::Search, G::Network, 10),
        "search-net-auto",
        "settings.search_network_auto",
        search_page::network_auto,
    )
    .when(|_| !cfg!(target_os = "macos"))
    .holds(on_off!(search_network_auto)),
    Row::new(
        (P::Search, G::Network, 20),
        "search-net-places",
        "settings.search_network",
        search_page::network_places,
    )
    .when(|_| !cfg!(target_os = "macos"))
    .holds(user_data!(search_network, search_network_excluded)),
    Row::new(
        (P::Search, G::Ranking, 10),
        "search-history",
        "settings.search_history",
        search_page::history,
    )
    .holds(on_off!(search_history)),
    Row::new(
        (P::Search, G::Ranking, 20),
        "remember-folders",
        "settings.remember_folders",
        search_page::remember_folders,
    )
    .sub()
    .words(&["history", "recent", "privacy"])
    .holds(on_off!(remember_folders)),
    Row::new(
        (P::Search, G::Ranking, 30),
        "remember-commands",
        "settings.remember_commands",
        search_page::remember_commands,
    )
    .sub()
    .words(&["history", "recent", "palette", "privacy"])
    .holds(on_off!(remember_commands)),
    #[cfg(not(target_os = "macos"))]
    Row::new(
        (P::ContextMenu, G::Menu, 5),
        "expand-more-options",
        "settings.expand_more_options",
        context_menu::expand_more,
    )
    .words(&[
        "more options",
        "show more options",
        "windows menu",
        "third party",
    ])
    .when(|p| !p.s.menu_hidden.iter().any(|k| k == "more_options"))
    .holds(on_off!(expand_more_options)),
    Row::new(
        (P::ContextMenu, G::Menu, 7),
        "copy-path-style",
        "settings.copy_path_style",
        context_menu::copy_path_style,
    )
    .words(&["copy as path", "quotes", "slash", "backslash"])
    .holds(plain!(copy_path_style, |s| label_of(
        &context_menu::copy_path_options(),
        &s.copy_path_style
    ))),
    Row::new(
        (P::ContextMenu, G::Menu, 8),
        "menu-order",
        "menuorder.title",
        context_menu::customize,
    )
    .words(&["order", "separator", "hide", "reorder", "icons"])
    .holds(user_data!(menu_layout, menu_hidden, menu_pinned)),
    Row::new(
        (P::ContextMenu, G::OwnCommands, 10),
        "own-commands",
        "owncmd.title",
        own_commands::draw,
    )
    .words(&["script", "program", "run", "arguments", "command line"])
    .holds(user_data!(commands)),
    Row::new(
        (P::ContextMenu, G::OpenWith, 10),
        "context-menu",
        "settings.context_menu",
        context_menu::draw,
    )
    .holds(user_data!(open_with_extra)),
    Row::new(
        (P::Shortcuts, G::Keys, 10),
        "shortcuts",
        "settings.shortcuts",
        shortcuts::draw,
    )
    .holds(user_data!(shortcuts)),
    #[cfg(not(target_os = "macos"))]
    Row::new(
        (P::Integration, G::IntegrationNote, 10),
        "portable-integration",
        "settings.portable",
        general::portable_note,
    )
    .when(|_| crate::paths::is_portable()),
    #[cfg(not(target_os = "macos"))]
    Row::new(
        (P::Integration, G::WindowsShell, 10),
        "takeover",
        "settings.takeover",
        startup::takeover,
    )
    .words(&["file explorer", "default"])
    .windows()
    .holds(on_off!(open_folders_in_arke)),
    #[cfg(not(target_os = "macos"))]
    Row::new(
        (P::Integration, G::WindowsShell, 20),
        "win-e",
        "settings.win_e",
        startup::win_e,
    )
    .sub()
    .windows()
    .when(|_| cfg!(windows))
    .holds(on_off!(win_e_opens_arke)),
    #[cfg(not(target_os = "macos"))]
    Row::new(
        (P::Integration, G::WindowsShell, 30),
        "start-menu",
        startup::START_MENU_TITLE,
        startup::start_menu,
    )
    .when(|_| !crate::update::installed_by_setup())
    .windows()
    .holds(on_off!(start_menu)),
    Row::new(
        (P::Integration, G::Programs, 10),
        "external-preview",
        "settings.external_preview",
        files::external_preview,
    )
    .words(&["space", "quick look", "quicklook", "peek"])
    .holds(private!(external_preview, |s| command_words(
        &s.external_preview
    ))),
    #[cfg(not(target_os = "macos"))]
    Row::new(
        (P::Integration, G::Programs, 15),
        "external-preview-switch",
        "settings.external_preview_switch",
        files::external_preview_switch,
    )
    .sub()
    .when(|_| cfg!(windows))
    .holds(private!(external_preview_switch, |s| command_words(
        &s.external_preview_switch
    ))),
    Row::new(
        (P::Integration, G::Programs, 20),
        "external-copy",
        "settings.external_copy",
        files::external_copy,
    )
    .holds(private!(external_copy, |s| command_words(&s.external_copy))),
    Row::new(
        (P::About, G::AboutHead, 10),
        "about-header",
        "settings.about",
        about::header,
    ),
    #[cfg(not(target_os = "macos"))]
    Row::new(
        (P::About, G::AboutRows, 10),
        "update",
        "update.title",
        about::update,
    ),
    Row::new(
        (P::About, G::AboutRows, 20),
        "whats-new",
        "whats_new.link",
        about::whats_new,
    )
    .sub(),
    Row::new(
        (P::About, G::AboutRows, 30),
        "whats-new-auto",
        "whats_new.auto",
        about::whats_new_auto,
    )
    .sub()
    .holds(on_off!(whats_new_auto)),
    Row::new(
        (P::About, G::AboutRows, 40),
        "setup-guide",
        "onboarding.settings_title",
        about::setup_guide,
    ),
    Row::new(
        (P::About, G::AboutRows, 50),
        "report",
        "report.title",
        about::report,
    ),
    #[cfg(not(target_os = "macos"))]
    Row::new(
        (P::About, G::AboutAdvanced, 10),
        "update-route",
        "update.route",
        about::update_route,
    )
    .when(|_| crate::update::package_manager().is_none()),
    Row::new(
        (P::About, G::AboutAdvanced, 20),
        "settings-file",
        "settings.settings_file",
        about::settings_file,
    ),
    #[cfg(not(target_os = "macos"))]
    Row::new(
        (P::About, G::AboutAdvanced, 30),
        "uninstall",
        "uninstall.title",
        about::uninstall,
    )
    .when(|_| cfg!(windows) && !crate::paths::is_portable()),
];

thread_local! {
    static DEFAULTS: Settings = Settings::default();
}

pub(super) fn with_defaults<R>(f: impl FnOnce(&Settings) -> R) -> R {
    DEFAULTS.with(f)
}

pub(super) fn find(key: &str) -> Option<&'static Row> {
    ROWS.iter().find(|r| r.key == key)
}

pub(super) fn changed(s: &Settings, page: Option<PageId>) -> Vec<&'static Row> {
    with_defaults(|d| {
        ROWS.iter()
            .filter(|r| page.map_or(!r.windows, |p| r.page == p))
            .filter(|r| r.value().is_some_and(|v| (v.differs)(s, d)))
            .collect()
    })
}

const IN_EVERY_REPORT: &[&str] = &[
    "language",
    "theme",
    "material",
    "file-icons",
    "density",
    "default-view",
    "sort-by",
    "sort-direction",
    "folders",
    "group-rows",
    "folder-views",
    "tabs",
    "start",
    "global-search",
];

pub(in crate::workspace) fn report_summary(s: &Settings) -> String {
    let mut always = Vec::new();
    let mut changed = Vec::new();
    with_defaults(|d| {
        for row in ROWS {
            let value = match row.holds {
                Holds::Value(value) => value,
                Holds::UserData(differs) => {
                    if differs(s, d) {
                        changed.push(format!("{} (value left out)", row.key));
                    }
                    continue;
                }
                Holds::Nothing => continue,
            };
            let to = if IN_EVERY_REPORT.contains(&row.key) {
                &mut always
            } else if (value.differs)(s, d) {
                &mut changed
            } else {
                continue;
            };
            to.push(match (value.report)(s) {
                Some(said) => format!("{} {said}", row.key),
                None => format!("{} (value left out)", row.key),
            });
        }
    });
    if changed.is_empty() {
        changed.push("nothing".to_owned());
    }
    format!(
        "- {}\n- changed from the defaults: {}\n",
        always.join(", "),
        changed.join(", ")
    )
}

pub(super) fn copy_rows(rows: &[&'static Row], to: &mut Settings, from: &Settings) {
    for row in rows {
        if let Some(value) = row.value() {
            (value.copy)(to, from);
        }
    }
}

fn into_cards<T>(rows: impl IntoIterator<Item = (bool, Option<T>)>) -> Vec<Vec<T>> {
    let mut cards: Vec<Vec<T>> = Vec::new();
    let mut joins = false;
    for (sub, drawn) in rows {
        let Some(drawn) = drawn else {
            if !sub {
                joins = false;
            }
            continue;
        };
        match cards.last_mut() {
            Some(card) if sub && joins => card.push(drawn),
            _ => cards.push(vec![drawn]),
        }
        joins = true;
    }
    cards
}

pub(super) fn draw_page(
    page: PageId,
    p: &Page<'_>,
    cx: &mut Context<SettingsPanel>,
) -> Vec<AnyElement> {
    let mut out = Vec::new();
    for group in GROUPS.iter().filter(|g| g.page == page) {
        let mut members: Vec<&'static Row> = ROWS.iter().filter(|r| r.group == group.id).collect();
        members.sort_by_key(|r| r.order);
        let cards = into_cards(
            members
                .into_iter()
                .map(|row| (row.sub, draw_row(row, p, cx))),
        );
        if cards.is_empty() {
            continue;
        }
        let rows: Vec<AnyElement> = cards
            .into_iter()
            .map(|parts| div().flex().flex_col().children(parts).into_any_element())
            .collect();
        let section = match group.look {
            Look::Boxed => group_with(group.title.map(|k| t!(k)), group.note.map(|k| t!(k)), rows),
            Look::Bare => div()
                .flex()
                .flex_col()
                .gap(theme::s_8())
                .children(rows)
                .into_any_element(),
        };
        out.push(match group.needs {
            Some(on) => needs(on(p.s), section),
            None => section,
        });
    }
    out
}

fn draw_row(
    row: &'static Row,
    p: &Page<'_>,
    cx: &mut Context<SettingsPanel>,
) -> Option<AnyElement> {
    if row.shown.is_some_and(|shown| !shown(p)) {
        return None;
    }
    let mark = row
        .value()
        .map(|_| reset::Mark::new(row, row.modified(p.s), p.panel, cx));
    search::keywords(row.keywords);
    reset::begin(mark.clone());
    rows::begin_texts(row.key);
    let drawn = (row.draw)(p, cx);
    rows::end_texts();
    reset::end();
    search::keywords(&[]);
    Some(match mark {
        Some(mark) => reset::wrap(drawn, &mark, p.panel, cx),
        None => drawn,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group_of(id: GroupId) -> &'static GroupDef {
        GROUPS
            .iter()
            .find(|g| g.id == id)
            .expect("every group is listed")
    }

    #[test]
    fn pages_are_in_their_order() {
        for (ix, page) in PAGES.iter().enumerate() {
            assert_eq!(page.id.ix(), ix);
        }
        assert_eq!(PAGES[PAGES.len() - 1].id, PageId::About);
    }

    #[test]
    fn rows_are_declared_in_the_order_drawn() {
        let group_at = |id: GroupId| GROUPS.iter().position(|g| g.id == id).unwrap_or(usize::MAX);
        let mut keys = std::collections::HashSet::new();
        let mut last: Option<(usize, usize, u16)> = None;
        for row in ROWS {
            assert!(keys.insert(row.key), "{} is used twice", row.key);
            let group = group_of(row.group);
            assert_eq!(group.page, row.page, "{} is on its group's page", row.key);
            let at = (row.page.ix(), group_at(row.group), row.order);
            if let Some(before) = last {
                assert!(before < at, "{} comes after the row before it", row.key);
            }
            last = Some(at);
        }
        let pages: Vec<usize> = GROUPS.iter().map(|g| g.page.ix()).collect();
        assert!(pages.is_sorted(), "{pages:?}");
    }

    #[test]
    fn rows_that_read_as_options_of_another_are_placed_on_purpose() {
        let by_key = |key: &str| find(key).expect("the row exists");
        assert!(!by_key("status-chip").sub);
        assert_eq!(by_key("status-chip").group, by_key("show-checkboxes").group);
        assert!(by_key("whats-new").sub && by_key("whats-new-auto").sub);
        #[cfg(not(target_os = "macos"))]
        assert_eq!(by_key("whats-new").group, by_key("update").group);
        #[cfg(target_os = "macos")]
        assert_eq!(by_key("whats-new").group, GroupId::AboutRows);
        for key in ["update-route", "settings-file", "uninstall"] {
            if cfg!(target_os = "macos") && key != "settings-file" {
                assert!(find(key).is_none());
                continue;
            }
            assert_eq!(by_key(key).group, GroupId::AboutAdvanced, "{key}");
            assert!(!by_key(key).sub, "{key}");
        }
    }

    #[test]
    fn a_reset_puts_every_value_back() {
        let defaults = Settings::default();
        assert!(changed(&defaults, None).is_empty());
        let mut s = Settings {
            show_hidden: true,
            sort_by: arke_core::SortColumn::Size,
            theme: crate::settings::ThemeMode::Dark,
            show_created: true,
            external_copy: "copy.exe".to_owned(),
            ..Settings::default()
        };
        let rows = changed(&s, None);
        let keys: Vec<&str> = rows.iter().map(|r| r.key).collect();
        assert_eq!(
            keys,
            [
                "theme",
                "show-hidden",
                "sort-by",
                "columns",
                "external-copy"
            ]
        );
        assert_eq!(
            changed(&s, Some(PageId::Browsing))
                .iter()
                .map(|r| r.key)
                .collect::<Vec<_>>(),
            ["show-hidden", "sort-by", "columns"]
        );
        copy_rows(&rows, &mut s, &defaults);
        assert!(changed(&s, None).is_empty());
    }

    #[test]
    fn a_report_has_what_was_changed() {
        let report = report_summary(&Settings::default());
        for key in IN_EVERY_REPORT {
            let row = find(key).expect("the row exists");
            let value = row.value().expect("it holds a setting");
            let said = with_defaults(|d| (value.report)(d)).expect("its value isn't private");
            assert!(report.contains(&format!("{key} {said}")), "{key}: {report}");
        }
        assert!(report.ends_with("\n- changed from the defaults: nothing\n"));

        let s = Settings {
            show_hidden: true,
            text_size: Some(125),
            default_view: crate::explorer::ViewMode::Icons,
            show_created: true,
            language: Language::of("zh-TW").expect("a language"),
            ..Settings::default()
        };
        let report = report_summary(&s);
        for said in [
            "- language zh-TW, theme System,",
            ", default-view Icons ",
            "- changed from the defaults: text-size Some(125), show-hidden true, columns ",
        ] {
            assert!(report.contains(said), "{said}: {report}");
        }
        assert!(report.contains(" Created"), "the columns shown: {report}");
        assert!(!report.contains("show-extensions"), "as it was: {report}");
    }

    #[test]
    fn theme_and_dark_style_reset_apart() {
        use crate::settings::{DarkShade, ThemeMode};
        let defaults = Settings::default();
        let mut s = Settings {
            theme: ThemeMode::Dark,
            dark_shade: DarkShade::Gray,
            ..Settings::default()
        };
        let keys = |s: &Settings| {
            changed(s, Some(PageId::Appearance))
                .iter()
                .map(|r| r.key)
                .collect::<Vec<_>>()
        };
        assert_eq!(keys(&s), ["theme", "dark-style"]);
        let dark_style = find("dark-style").expect("the dark style is a row");
        copy_rows(&[dark_style], &mut s, &defaults);
        assert_eq!(s.theme, ThemeMode::Dark, "the theme stays");
        assert_eq!(s.dark_shade, DarkShade::Black);
        assert_eq!(keys(&s), ["theme"]);
    }

    #[test]
    fn home_parts_reset_on_their_own() {
        let defaults = Settings::default();
        let mut s = Settings::default();
        s.set_home_shows(HomePart::Drives, false);
        s.set_home_shows(HomePart::Recent, false);
        s.set_hidden(crate::settings::SidebarSection::Favorites, true);
        let keys = |s: &Settings| {
            changed(s, Some(PageId::SidebarHome))
                .iter()
                .map(|r| r.key)
                .collect::<Vec<_>>()
        };
        assert_eq!(keys(&s), ["home-drives", "home-recent-files"]);
        let drives = find("home-drives").expect("a row");
        copy_rows(&[drives], &mut s, &defaults);
        assert!(s.home_shows(HomePart::Drives));
        assert!(!s.home_recent_files, "the recent files stay off");
        assert_eq!(keys(&s), ["home-recent-files"]);
        let heading = find("home-shown").expect("a row");
        assert!(!heading.sub && find("home-favorites").is_some_and(|r| r.sub));
    }

    #[test]
    fn a_sub_row_of_a_hidden_row_starts_a_card() {
        assert_eq!(
            into_cards([(false, Some(1)), (true, Some(2)), (false, Some(3))]),
            [vec![1, 2], vec![3]]
        );
        assert_eq!(
            into_cards([
                (false, Some(1)),
                (false, None),
                (true, Some(2)),
                (true, Some(3))
            ]),
            [vec![1], vec![2, 3]]
        );
        assert_eq!(
            into_cards([(false, Some(1)), (true, None), (true, Some(2))]),
            [vec![1, 2]]
        );
    }

    #[test]
    fn reset_all_leaves_windows_integration() {
        let defaults = Settings::default();
        let s = Settings {
            open_folders_in_arke: !defaults.open_folders_in_arke,
            win_e_opens_arke: !defaults.win_e_opens_arke,
            start_menu: !defaults.start_menu,
            autostart: !defaults.autostart,
            keep_running: !defaults.keep_running,
            show_hidden: !defaults.show_hidden,
            ..Settings::default()
        };
        let keys = |rows: Vec<&'static Row>| rows.iter().map(|r| r.key).collect::<Vec<_>>();
        assert_eq!(keys(changed(&s, None)), ["show-hidden"]);
        #[cfg(target_os = "macos")]
        assert!(changed(&s, Some(PageId::Integration)).is_empty());
        #[cfg(not(target_os = "macos"))]
        assert_eq!(
            keys(changed(&s, Some(PageId::Integration))),
            ["takeover", "win-e", "start-menu"]
        );
    }

    #[test]
    fn user_data_is_no_setting() {
        let defaults = Settings::default();
        let mut s = Settings {
            favorites: Some(vec![std::path::PathBuf::from(r"C:\w")]),
            menu_hidden: vec!["copy-path".to_owned()],
            search_excluded: vec![std::path::PathBuf::from(r"C:\big")],
            show_hidden: true,
            hidden_sections: vec![crate::settings::SidebarSection::Network],
            sidebar_order: vec!["tabs".to_owned()],
            pane_bar_order: vec!["delete".to_owned()],
            pane_bar_hidden: vec!["cut".to_owned()],
            nav_hidden: vec!["refresh".to_owned()],
            ..Settings::default()
        };
        s.shortcuts
            .insert("go_up".to_owned(), vec!["alt-u".to_owned()]);
        let before = s.clone();
        copy_rows(&changed(&s, None), &mut s, &defaults);
        assert!(!s.show_hidden);
        assert_eq!(s.favorites, before.favorites);
        assert_eq!(s.menu_hidden, before.menu_hidden);
        assert_eq!(s.shortcuts, before.shortcuts);
        assert_eq!(s.search_excluded, before.search_excluded);
        assert_eq!(s.hidden_sections, before.hidden_sections);
        assert_eq!(s.sidebar_order, before.sidebar_order);
        assert_eq!(s.pane_bar_order, before.pane_bar_order);
        assert_eq!(s.pane_bar_hidden, before.pane_bar_hidden);
        assert_eq!(s.nav_hidden, before.nav_hidden);
    }

    #[cfg(marke_intents)]
    #[test]
    fn quick_search_round_trip_and_reset() {
        let settings = Settings {
            mac_quick_enabled: true,
            mac_quick_key: "⌃⌥J".into(),
            mac_quick_folders: false,
            mac_quick_volumes: false,
            ..Settings::default()
        };
        let mut restored: Settings =
            serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        let rows = changed(&restored, Some(PageId::Search));
        assert_eq!(rows.len(), 4);
        assert_eq!(restored.mac_quick_key, "⌃⌥J");
        assert!(rows.iter().all(|row| row.group == GroupId::QuickSearch));
        copy_rows(&rows, &mut restored, &Settings::default());
        assert!(changed(&restored, Some(PageId::Search)).is_empty());
    }

    #[test]
    fn every_default_has_words() {
        with_defaults(|d| {
            for row in ROWS {
                if let Some(value) = row.value() {
                    let words = (value.words)(d);
                    assert!(
                        !words.is_empty(),
                        "{} has no words for its default",
                        row.key
                    );
                }
            }
        });
    }
}
