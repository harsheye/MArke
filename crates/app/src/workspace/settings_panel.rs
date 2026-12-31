// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnimationExt as _, AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable as _,
    KeyBinding, Pixels, ScrollHandle, SharedString, Subscription, UniformListScrollHandle,
    WeakEntity, Window, actions, div, point, prelude::*, px, svg,
};

use super::Workspace;
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::keynav::KeyStop as _;
use crate::redraw::Stores;
use crate::scrollbar::ScrollbarDrag;
use crate::settings::{Accent, NewTabAction, Settings, SettingsStore, StartLocation};
use crate::text_input::TextInput;
use crate::theme;

mod about;
mod appearance;
mod arrangement;
mod backup;
mod context_menu;
mod exclude_box;
mod files;
mod general;
mod own_commands;
mod registry;
mod reset;
mod rows;
mod search;
mod search_page;
mod shortcuts;
mod sorting;
mod startup;
mod tabs_sidebar;
mod tiles;

use registry::{PAGES, PageDef};

pub(in crate::workspace) use registry::report_summary;

pub(crate) use rows::flyout_switch;
#[cfg(windows)]
pub(in crate::workspace) use rows::card;
pub(in crate::workspace) use rows::{
    Ui, card_min_h, choice_with, expander, expander_spoken, group, read_row, readable, row_control,
    row_icon, row_text, set, text_button, text_column,
};
pub(in crate::workspace) use startup::{AUTOSTART_TITLE, START_MENU_TITLE};
pub(in crate::workspace) use tiles::{Held, OnPick, TileLook, radio_group_with};

actions!(
    workspace,
    [
        OpenSettings,
        CloseSettings,
        DropdownUp,
        DropdownDown,
        DropdownAccept,
        NextControl,
        PrevControl,
        OtherArea
    ]
);

fn page_max_w() -> gpui::Pixels {
    crate::theme::scaled_px(1000.)
}

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-,", OpenSettings, Some("Workspace")),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-,", OpenSettings, Some("Workspace")),
        KeyBinding::new("escape", CloseSettings, Some("SettingsPage")),
        KeyBinding::new("up", DropdownUp, Some("SettingsPage")),
        KeyBinding::new("down", DropdownDown, Some("SettingsPage")),
        KeyBinding::new("enter", DropdownAccept, Some("SettingsPage")),
        KeyBinding::new("tab", NextControl, Some("SettingsPage")),
        KeyBinding::new("shift-tab", PrevControl, Some("SettingsPage")),
        KeyBinding::new("f6", OtherArea, Some("SettingsPage")),
        KeyBinding::new("shift-f6", OtherArea, Some("SettingsPage")),
    ]);
    reset::bind_keys(cx);
    sorting::bind_keys(cx);
}

pub(super) struct SettingsPage {
    pub(super) owner: super::pages::Owner,
    pub(super) panel: Entity<SettingsPanel>,
    pub(super) focus: FocusHandle,
    _events: Subscription,
}

pub(super) enum SettingsEvent {
    Close,
    Reveal(PathBuf),
    Browse(Browse),
    WhatsNew(super::whats_new_page::Mode),
    Export,
    Report(super::report_page::ReportAction),
    EditLayout,
}

impl gpui::EventEmitter<SettingsEvent> for SettingsPanel {}

pub(crate) struct SettingsPanel {
    workspace: WeakEntity<Workspace>,
    fs: Arc<dyn arke_core::Fs>,
    shell: Arc<dyn crate::shell::Shell>,
    pub(super) focus: FocusHandle,
    nav_focus: FocusHandle,
    nav_flyout: NavFlyout,
    radios: [FocusHandle; 2],
    scroll: ScrollHandle,
    scrollbar_drag: ScrollbarDrag,
    report_scroll: ScrollHandle,
    report_scrollbar: ScrollbarDrag,
    accent_input: Entity<TextInput>,
    expanded: HashSet<&'static str>,
    image_input: Entity<TextInput>,
    fonts: Rc<Vec<SharedString>>,
    font_weights: (SharedString, Rc<Vec<(u16, String)>>),
    category: usize,
    index_watch: Option<gpui::Task<()>>,
    #[cfg(marke_intents)]
    keyboard_watch: Option<gpui::Task<()>>,
    hot_shown: RefCell<Vec<(std::path::PathBuf, u32)>>,
    hot_checked: RefCell<Vec<std::path::PathBuf>>,
    defaults_open: std::cell::Cell<bool>,
    exclude_box: exclude_box::ExcludeBox,
    import_input: Entity<TextInput>,
    app_input: Entity<TextInput>,
    menu_rows: super::menuprefs::RowKeys,
    own_commands: own_commands::OwnCommands,
    pub(super) menu_editor: Option<super::menu_editor::Editor>,
    route_input: Entity<TextInput>,
    copy_input: Entity<TextInput>,
    preview_input: Entity<TextInput>,
    switch_input: Entity<TextInput>,
    boxes_language: crate::settings::Language,
    shortcuts: shortcuts::Page,
    backup: Option<backup::BackupNote>,
    dropdown: Option<rows::Dropdown>,
    list_scroll: UniformListScrollHandle,
    list_scrollbar: ScrollbarDrag,
    dropdown_panel: Rc<RefCell<Option<rows::PanelBuilder>>>,
    dropdown_shown: Rc<Cell<u64>>,
    dropdown_buttons: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    dropdown_window: Rc<Cell<Option<gpui::AnyWindowHandle>>>,
    backdrop: Option<appearance::BackdropThumb>,
    slider_drag: Rc<Cell<bool>>,
    column_moves: sorting::ColumnMoves,
    #[cfg(windows)]
    pub(super) uninstall: Option<super::uninstall_page::UninstallAsk>,
    #[cfg(windows)]
    pub(super) uninstall_closing:
        Option<crate::motion::Leaving<super::uninstall_page::UninstallAsk>>,
    pub(super) direct_launch: bool,
    search: search::Search,
    reset_keys: RefCell<HashMap<&'static str, FocusHandle>>,
    row_bounds: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    row_menu: Option<&'static registry::Row>,
    reset_all_focus: FocusHandle,
    page_reset_focus: FocusHandle,
    undo_focus: FocusHandle,
    reset_ask: Option<reset::ResetAsk>,
    reset_closing: Option<crate::motion::Leaving<reset::ResetAsk>>,
    reset_note: Option<reset::ResetNote>,
    layout_undo: Option<crate::layout::Snapshot>,
    layout_edit_focus: FocusHandle,
    layout_reset_focus: FocusHandle,
    layout_undo_focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Browse {
    BackgroundImage,
    OpenWithProgram,
    CommandProgram,
    ImportSettings,
    StartFolder,
    NewTabFolder,
}

impl Browse {
    fn request(self, s: &Settings, downloads: Option<PathBuf>) -> crate::shell::PickRequest {
        let folder_request = |folder: &Option<PathBuf>| crate::shell::PickRequest {
            folders: true,
            title: t!("settings.folder_to_open").into_owned(),
            folder: folder.clone(),
            ..Default::default()
        };
        let (title, filter_name, patterns, folder) = match self {
            Self::StartFolder => return folder_request(&s.start_folder),
            Self::NewTabFolder => return folder_request(&s.new_tab_folder),
            Self::BackgroundImage => (
                t!("settings.background_pick_title"),
                t!("settings.filter_images"),
                "*.png;*.jpg;*.jpeg;*.jfif;*.gif;*.bmp;*.webp;*.tif;*.tiff",
                s.background_image
                    .as_deref()
                    .and_then(std::path::Path::parent)
                    .map(PathBuf::from),
            ),
            Self::OpenWithProgram => (
                t!("openwith.pick_title"),
                t!("openwith.filter"),
                "*.exe",
                None,
            ),
            Self::CommandProgram => (
                t!("openwith.pick_title"),
                t!("owncmd.filter"),
                "*.exe;*.bat;*.cmd;*.ps1",
                None,
            ),
            Self::ImportSettings => (
                t!("backup.pick_title"),
                t!("backup.filter"),
                "*.json",
                downloads,
            ),
        };
        crate::shell::PickRequest {
            folders: false,
            title: title.into_owned(),
            filter_name: filter_name.into_owned(),
            patterns: patterns.to_owned(),
            folder,
        }
    }
}

fn nav_compact_below() -> gpui::Pixels {
    crate::theme::width_for_text(1040.)
}
fn nav_w() -> gpui::Pixels {
    crate::theme::width_for_text(208.)
}
fn nav_w_compact() -> gpui::Pixels {
    crate::theme::scaled_px(56.)
}

fn nav_line() -> AnyElement {
    div()
        .flex_none()
        .h(px(1.))
        .mx(theme::s_12())
        .my(theme::s_4())
        .bg(theme::line())
        .into_any_element()
}

#[derive(Default)]
struct NavFlyout {
    open: bool,
    rest: u64,
    closing: bool,
    close: u64,
}

#[derive(Clone, Copy)]
enum NavLook {
    List {
        compact: bool,
        held: bool,
        ring: bool,
    },
    Flyout,
}

fn nav_column(column: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    column
        .h_full()
        .p(theme::s_8())
        .flex()
        .flex_col()
        .gap(theme::s_2())
}

fn nav_category(
    ix: usize,
    def: &PageDef,
    on: bool,
    look: NavLook,
    cx: &mut Context<SettingsPanel>,
) -> AnyElement {
    let title = page_title(def);
    let (compact, flyout, held, ring) = match look {
        NavLook::List {
            compact,
            held,
            ring,
        } => (compact, false, held, ring),
        NavLook::Flyout => (false, true, false, false),
    };
    let id = if flyout {
        ("settings-category-flyout", ix)
    } else {
        ("settings-category", ix)
    };
    div()
        .id(id)
        .when(!flyout, |d| {
            d.a11y_lazy(gpui::Role::Tab, {
                let title = title.clone();
                move || title.to_string()
            })
            .aria_selected(on)
            .when(
                on && held,
                gpui::StatefulInteractiveElement::aria_active_descendant,
            )
        })
        .when(on && ring, |d| d.shadow(theme::focus_ring()))
        .relative()
        .h(theme::h_row_side())
        .px(theme::s_12())
        .flex()
        .items_center()
        .gap(theme::s_8())
        .rounded(theme::r_8())
        .cursor_pointer()
        .when(on, |d| d.bg(theme::selection()).text_color(theme::text()))
        .when(!on, |d| {
            d.text_color(theme::text_muted())
                .hover(|s| s.bg(theme::wash()).text_color(theme::text()))
        })
        .when(compact, |d| d.tooltip(super::tooltip(title.clone())))
        .child(
            svg()
                .path(def.icon.path())
                .flex_none()
                .size(theme::icon())
                .text_color(if on {
                    theme::text()
                } else {
                    theme::text_subtle()
                }),
        )
        .when(!compact, |d| {
            d.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(title),
            )
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            this.show_category(ix, cx);
        }))
        .into_any_element()
}

fn stop_handle(cx: &mut App) -> FocusHandle {
    cx.focus_handle().tab_index(0).tab_stop(true)
}

pub(super) struct Page<'a> {
    pub(super) s: &'a Settings,
    pub(super) panel: &'a SettingsPanel,
    pub(super) ui: &'a Ui,
    pub(super) window: &'a Window,
}

pub(super) const GENERAL: usize = 0;

fn page_title(def: &PageDef) -> SharedString {
    SharedString::from(t!(def.title).into_owned())
}

impl Workspace {
    pub(super) fn open_settings(
        &mut self,
        _: &OpenSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = self.pages.settings.as_ref().map(|p| p.owner.clone());
        if self.go_to_page(existing.as_ref(), window, cx) {
            return;
        }
        self.open_page_tab(window, cx);
        self.show_settings(window, cx);
    }

    pub(super) fn update_card_shown(&self, cx: &App) -> bool {
        self.settings_open()
            && self
                .pages
                .settings
                .as_ref()
                .is_some_and(|page| page.panel.read(cx).category == registry::PageId::About.ix())
    }

    pub(super) fn open_settings_for_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_on(registry::PageId::SidebarHome, window, cx);
    }

    pub(super) fn open_settings_for_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_on(registry::PageId::ContextMenu, window, cx);
    }

    fn open_settings_on(
        &mut self,
        category: registry::PageId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings(&OpenSettings, window, cx);
        if let Some(page) = &self.pages.settings {
            page.panel
                .update(cx, |panel, cx| panel.show_category(category.ix(), cx));
        }
    }

    pub(super) fn show_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = cx.entity().downgrade();
        let fs = Arc::clone(&self.services.fs);
        let shell = Arc::clone(&self.services.shell);
        let popup = Rc::clone(&self.dropdown_window);
        let panel = cx.new(|cx| SettingsPanel::new(workspace, (fs, shell), popup, window, cx));
        let focus = panel.read(cx).focus.clone();
        window.focus(&focus, cx);
        let owner = self.owner_here(true, cx);
        let events = cx.subscribe_in(&panel, window, Self::on_settings_event);
        self.pages.settings = Some(SettingsPage {
            owner,
            panel,
            focus,
            _events: events,
        });
        cx.notify();
    }

    fn on_settings_event(
        &mut self,
        _: &Entity<SettingsPanel>,
        event: &SettingsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SettingsEvent::Close => self.close_settings(&CloseSettings, window, cx),
            SettingsEvent::Reveal(path) => self.reveal_in_tab(path, window, cx),
            SettingsEvent::Browse(what) => self.browse(*what, window, cx),
            SettingsEvent::WhatsNew(mode) => self.open_whats_new(mode.clone(), window, cx),
            SettingsEvent::Export => self.export_settings(cx),
            SettingsEvent::Report(action) => self.report(*action, cx),
            SettingsEvent::EditLayout => {
                if let Some(page) = self.pages.settings.take() {
                    self.dismiss_page(&page.owner, window, cx);
                }
                self.open_layout_editor(window, cx);
            }
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn browse(&mut self, what: Browse, _: &mut Window, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = picker.await
                && let Some(path) = paths.pop()
            {
                let _ = this.update(cx, |this, cx| this.picked(what, path, cx));
            }
        })
        .detach();
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn browse(&mut self, what: Browse, window: &mut Window, cx: &mut Context<Self>) {
        let settings = SettingsStore::global(cx).read(cx).settings.clone();
        let downloads = self
            .active_view()
            .read(cx)
            .places
            .iter()
            .find(|p| {
                matches!(
                    p.kind,
                    crate::shell::PlaceKind::Folder(crate::shell::KnownFolder::Downloads)
                )
            })
            .map(|p| p.path.clone());
        let request = what.request(&settings, downloads);
        let shell = &self.services.shell;
        crate::pick_file::pick_file(shell, request, window, cx, move |this, path, cx| {
            this.picked(what, path, cx);
        });
    }

    fn picked(&self, what: Browse, path: PathBuf, cx: &mut Context<Self>) {
        match what {
            Browse::BackgroundImage => set(cx, |s| s.background_image = Some(path)),
            Browse::OpenWithProgram => set(cx, |s| {
                if !s.open_with_extra.contains(&path) {
                    s.open_with_extra.push(path);
                }
            }),
            Browse::CommandProgram => {
                if let Some(panel) = self.settings_view() {
                    let _ = panel.update(cx, |panel, cx| panel.command_program(&path, cx));
                }
            }
            Browse::StartFolder => set(cx, |s| {
                s.start_folder = Some(path);
                s.start_location = StartLocation::Folder;
            }),
            Browse::NewTabFolder => set(cx, |s| {
                s.new_tab_folder = Some(path);
                s.new_tab = NewTabAction::Folder;
            }),
            Browse::ImportSettings => backup::import_settings(path, self.settings_view(), cx),
        }
        cx.notify();
    }

    fn settings_view(&self) -> Option<WeakEntity<SettingsPanel>> {
        self.pages.settings.as_ref().map(|p| p.panel.downgrade())
    }

    pub(super) fn close_settings(
        &mut self,
        _: &CloseSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(page) = &self.pages.settings
            && page.panel.update(cx, SettingsPanel::close_dropdown)
        {
            return;
        }
        if let Some(page) = self.pages.settings.take() {
            self.dismiss_page(&page.owner, window, cx);
        }
    }

    fn reveal_in_tab(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some((folder, name)) = arke_core::path::folder_and_name(path) else {
            return;
        };
        self.open_external(
            arke_core::takeover::Target::Folder(folder),
            vec![Arc::from(name)],
            window,
            cx,
        );
    }

    pub(super) fn settings_open(&self) -> bool {
        self.pages
            .settings
            .as_ref()
            .is_some_and(|p| self.shows(&p.owner))
    }

    pub(super) fn settings_follow_navigation(&mut self, cx: &App) {
        let Some(page) = &self.pages.settings else {
            return;
        };
        if !self.owner_alive(&page.owner, cx) {
            self.pages.settings = None;
        }
    }

    pub(super) fn render_settings_page(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let panel = self
            .pages
            .settings
            .as_ref()
            .filter(|p| self.shows(&p.owner))?
            .panel
            .clone();
        let strip = self.tab_strip_under_bar(window, cx).map(|strip| {
            div()
                .absolute()
                .top(theme::h_bar())
                .left_0()
                .right_0()
                .child(strip)
        });
        Some(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .child(panel)
                .children(strip)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
impl Workspace {
    pub(crate) fn settings_panel_for_test(&self) -> Option<Entity<SettingsPanel>> {
        self.pages.settings.as_ref().map(|p| p.panel.clone())
    }
}

impl SettingsPanel {
    #[expect(
        clippy::too_many_lines,
        reason = "the page's whole state is made here, field by field"
    )]
    fn new(
        workspace: WeakEntity<Workspace>,
        (fs, shell): (Arc<dyn arke_core::Fs>, Arc<dyn crate::shell::Shell>),
        dropdown_window: Rc<Cell<Option<gpui::AnyWindowHandle>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::components::Switch::settle();
        let settings = SettingsStore::global(cx).read(cx).settings.clone();
        let mut subscriptions = Vec::new();
        let accent_input = cx.new(|cx| {
            let mut input = TextInput::new("#RRGGBB", cx).key_stop();
            input.set_text(Accent::hex(appearance::accent_color(settings.accent)), cx);
            input
        });
        subscriptions.push(cx.subscribe_in(&accent_input, window, Self::on_accent_input));
        let image_input = cx.new(|cx| {
            let mut input =
                TextInput::new(t!("settings.background_path").to_string(), cx).key_stop();
            input.set_text(
                settings
                    .background_image
                    .as_ref()
                    .map_or_default(|p| p.display().to_string()),
                cx,
            );
            input
        });
        subscriptions.push(cx.subscribe_in(&image_input, window, Self::on_image_input));
        let import_input =
            cx.new(|cx| TextInput::new(t!("backup.import_placeholder").to_string(), cx).key_stop());
        subscriptions.push(cx.subscribe_in(&import_input, window, Self::on_import_input));
        let app_input =
            cx.new(|cx| TextInput::new(t!("openwith.placeholder").to_string(), cx).key_stop());
        subscriptions.push(cx.subscribe_in(&app_input, window, Self::on_app_input));
        let route_input = cx.new(|cx| {
            let mut input =
                TextInput::new(t!("update.route_placeholder").to_string(), cx).key_stop();
            input.set_text(settings.update_route.clone(), cx);
            input
        });
        subscriptions.push(cx.subscribe_in(&route_input, window, Self::on_route_input));
        let copy_input = cx.new(|cx| {
            let mut input = TextInput::new(files::COPY_PLACEHOLDER.to_owned(), cx).key_stop();
            input.set_text(settings.external_copy.clone(), cx);
            input
        });
        subscriptions.push(cx.subscribe_in(
            &copy_input,
            window,
            |this, input, event, window, cx| {
                this.on_command_input(input, event, |s| &mut s.external_copy, window, cx);
            },
        ));
        let preview_input = cx.new(|cx| {
            let mut input = TextInput::new(files::PREVIEW_PLACEHOLDER.to_owned(), cx).key_stop();
            input.set_text(settings.external_preview.clone(), cx);
            input
        });
        subscriptions.push(cx.subscribe_in(
            &preview_input,
            window,
            |this, input, event, window, cx| {
                this.on_command_input(input, event, |s| &mut s.external_preview, window, cx);
            },
        ));
        let switch_input = cx.new(|cx| {
            let mut input = TextInput::new(files::SWITCH_PLACEHOLDER.to_owned(), cx).key_stop();
            input.set_text(settings.external_preview_switch.clone(), cx);
            input
        });
        subscriptions.push(cx.subscribe_in(
            &switch_input,
            window,
            |this, input, event, window, cx| {
                this.on_command_input(input, event, |s| &mut s.external_preview_switch, window, cx);
            },
        ));
        let store = SettingsStore::global(cx);
        subscriptions.push(cx.observe_in(&store, window, |this, _, window, cx| {
            this.sync_accent_input(window, cx);
            this.read_font_weights(cx);
            this.translate_boxes(cx);
            this.sync_text_boxes(window, cx);
            this.sync_exclude_box(window, cx);
            cx.notify();
        }));
        subscriptions.extend(crate::redraw::follow(
            Stores::UPDATE
                | Stores::REPORT
                | Stores::HOTKEY
                | Stores::SEARCH_HISTORY
                | Stores::GLOBAL_SEARCH
                | Stores::FOLDER_VIEWS,
            cx,
        ));
        let shortcuts = shortcuts::Page::new(window, cx);
        let search = search::Search::new(window, cx);
        let text_system = Arc::clone(cx.text_system());
        cx.spawn(async move |this, cx| {
            let names = cx
                .background_executor()
                .spawn(async move { text_system.all_font_names() })
                .await;
            let fonts: Vec<SharedString> = names
                .into_iter()
                .filter(|name| !name.starts_with('@'))
                .map(SharedString::from)
                .collect();
            let _ = this.update(cx, |this, cx| {
                this.fonts = Rc::new(fonts);
                cx.notify();
            });
        })
        .detach();
        let mut this = Self {
            workspace,
            fs,
            shell,
            focus: cx.focus_handle(),
            nav_focus: stop_handle(cx),
            nav_flyout: NavFlyout::default(),
            radios: std::array::from_fn(|_| stop_handle(cx)),
            scroll: ScrollHandle::new(),
            scrollbar_drag: ScrollbarDrag::default(),
            report_scroll: ScrollHandle::new(),
            report_scrollbar: ScrollbarDrag::default(),
            accent_input,
            expanded: if appearance::custom_accent(settings.accent) {
                HashSet::from([appearance::CUSTOM])
            } else {
                HashSet::new()
            },
            image_input,
            fonts: Rc::default(),
            font_weights: Default::default(),
            category: 0,
            index_watch: None,
            #[cfg(marke_intents)]
            keyboard_watch: None,
            hot_shown: RefCell::default(),
            hot_checked: RefCell::default(),
            defaults_open: std::cell::Cell::new(false),
            exclude_box: exclude_box::ExcludeBox::new(window, cx),
            import_input,
            app_input,
            menu_rows: super::menuprefs::RowKeys::default(),
            own_commands: own_commands::OwnCommands::new(cx),
            menu_editor: None,
            route_input,
            copy_input,
            preview_input,
            switch_input,
            boxes_language: settings.language,
            shortcuts,
            backup: None,
            dropdown: None,
            list_scroll: UniformListScrollHandle::new(),
            list_scrollbar: ScrollbarDrag::default(),
            dropdown_panel: Rc::default(),
            dropdown_shown: Rc::default(),
            dropdown_buttons: Rc::default(),
            dropdown_window,
            backdrop: None,
            slider_drag: Rc::default(),
            column_moves: sorting::ColumnMoves::default(),
            #[cfg(windows)]
            uninstall: None,
            #[cfg(windows)]
            uninstall_closing: None,
            direct_launch: crate::platform::takeover::icon_skips_handler(cx),
            search,
            reset_keys: RefCell::default(),
            row_bounds: Rc::default(),
            row_menu: None,
            reset_all_focus: stop_handle(cx),
            page_reset_focus: stop_handle(cx),
            undo_focus: stop_handle(cx),
            reset_ask: None,
            reset_closing: None,
            reset_note: None,
            layout_undo: None,
            layout_edit_focus: stop_handle(cx),
            layout_reset_focus: stop_handle(cx),
            layout_undo_focus: stop_handle(cx),
            _subscriptions: subscriptions,
        };
        this.sync_backdrop_thumb(cx);
        this.read_font_weights(cx);
        this
    }

    fn read_font_weights(&mut self, cx: &mut Context<Self>) {
        let chosen = &SettingsStore::global(cx).read(cx).settings.font;
        let family = if chosen.is_empty() {
            theme::default_ui_font()
        } else {
            SharedString::from(chosen.clone())
        };
        if self.font_weights.0 == family {
            return;
        }
        self.font_weights = (family.clone(), Rc::default());
        let shell = Arc::clone(&self.shell);
        let locale = rust_i18n::locale().to_string();
        let asked = family.clone();
        let weights =
            crate::ask::on_thread("font-weights", move || shell.font_weights(&asked, &locale));
        cx.spawn(async move |this, cx| {
            let Some(weights) = weights.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.font_weights.0 == family {
                    this.font_weights.1 = Rc::new(weights);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn toggle_card(&mut self, id: &'static str, cx: &mut Context<Self>) {
        if !self.expanded.remove(id) {
            self.expanded.insert(id);
        }
        cx.notify();
    }

    fn close(&mut self, _: &CloseSettings, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_dropdown(cx) {
            return;
        }
        if self.own_commands.editing() {
            self.close_command_form(window, cx);
            return;
        }
        if self.menu_editor.is_some() {
            self.close_menu_editor(window, cx);
            return;
        }
        cx.emit(SettingsEvent::Close);
    }

    pub(super) fn open_menu_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = PAGES
            .iter()
            .position(|p| p.id == registry::PageId::ContextMenu)
        {
            self.show_category(ix, cx);
        }
        let editor = super::menu_editor::Editor::new(cx);
        window.focus(&editor.page, cx);
        self.menu_editor = Some(editor);
        self.dropdown = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    pub(super) fn close_menu_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_editor = None;
        self.dropdown = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn close_dropdown(&mut self, cx: &mut Context<Self>) -> bool {
        let closed = self.dropdown.take().is_some();
        if closed {
            cx.notify();
        }
        closed
    }

    fn sync_dropdown_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dropdown_shown
            .set(self.dropdown.as_ref().map_or(0, |d| d.popup.serial()));
        let Some(dropdown) = self.dropdown.as_mut() else {
            return;
        };
        let anchor = if let Some(at) = dropdown.at {
            let (x, y) = crate::popup::to_screen(window, at);
            crate::popup::Anchor::At(x, y)
        } else {
            let Some(button) = self.dropdown_buttons.borrow().get(dropdown.id).copied() else {
                return;
            };
            crate::popup::Anchor::Below {
                control: crate::popup::rect_to_screen(window, button),
                align_right: true,
            }
        };
        let content: crate::popup::Content = {
            let panel = Rc::downgrade(&self.dropdown_panel);
            let shown = Rc::downgrade(&self.dropdown_shown);
            let serial = dropdown.popup.serial();
            Rc::new(move |_, window, cx| {
                if shown.upgrade()?.get() != serial {
                    return None;
                }
                let build = panel.upgrade()?.borrow().clone()?;
                Some(build(window, cx))
            })
        };
        dropdown.popup.ensure_handed(
            move || anchor,
            |this: &mut Self| this.dropdown.as_mut().map(|d| &mut d.popup),
            content,
            |this, _, cx| {
                this.dropdown = None;
                cx.notify();
            },
            window,
            cx,
        );
        self.dropdown_window
            .set(self.dropdown.as_ref().and_then(|d| d.popup.window()));
    }

    fn dropdown_move(&mut self, down: bool, window: &Window, cx: &mut Context<Self>) {
        let Some(dropdown) = self.dropdown.as_mut() else {
            if !self.settings_search_move(down, window, cx) {
                cx.propagate();
            }
            return;
        };
        let last = dropdown.options.len().saturating_sub(1);
        dropdown.keyboard = true;
        dropdown.cursor = if down {
            (dropdown.cursor + 1).min(last)
        } else {
            dropdown.cursor.saturating_sub(1)
        };
        let cursor = dropdown.cursor;
        self.list_scroll
            .scroll_to_item(cursor, gpui::ScrollStrategy::Nearest);
        cx.notify();
    }

    fn dropdown_up(&mut self, _: &DropdownUp, window: &mut Window, cx: &mut Context<Self>) {
        self.dropdown_move(false, window, cx);
    }

    fn dropdown_down(&mut self, _: &DropdownDown, window: &mut Window, cx: &mut Context<Self>) {
        self.dropdown_move(true, window, cx);
    }

    fn dropdown_accept(&mut self, _: &DropdownAccept, _: &mut Window, cx: &mut Context<Self>) {
        let Some(dropdown) = self.dropdown.take() else {
            cx.propagate();
            return;
        };
        if let Some(apply) = dropdown.options.get(dropdown.cursor).cloned() {
            cx.defer(move |cx| apply(cx));
        }
        cx.notify();
    }

    fn next_control(&mut self, _: &NextControl, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dropdown(cx);
        crate::keynav::next(window, cx);
    }

    fn prev_control(&mut self, _: &PrevControl, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dropdown(cx);
        crate::keynav::prev(window, cx);
    }

    fn other_area(&mut self, _: &OtherArea, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dropdown(cx);
        if self.nav_focus.is_focused(window) {
            crate::keynav::next(window, cx);
        } else {
            window.focus(&self.nav_focus, cx);
        }
    }

    fn show_category(&mut self, ix: usize, cx: &mut Context<Self>) {
        let mut changed = self.search.left(cx);
        if self.category != ix {
            self.category = ix;
            self.dropdown = None;
            self.menu_editor = None;
            self.own_commands.leave();
            self.reset_note = None;
            self.layout_undo = None;
            crate::components::Switch::settle();
            self.scroll.set_offset(point(px(0.), px(0.)));
            changed = true;
            self.watch_index(cx);
        }
        if changed {
            cx.notify();
        }
    }

    #[cfg(marke_intents)]
    fn watch_keyboard(&mut self, cx: &mut Context<Self>) {
        if PAGES[self.category.min(PAGES.len() - 1)].id != registry::PageId::General {
            self.keyboard_watch = None;
        } else if self.keyboard_watch.is_none() {
            use crate::platform::macos::intents;
            let mut previous = intents::keyboard(0);
            self.keyboard_watch = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(search_page::INDEX_STATUS_REFRESH).await;
                    let state = intents::keyboard(0);
                    if state != previous {
                        previous = state;
                        if this.update(cx, |_, cx| cx.notify()).is_err() {
                            break;
                        }
                    }
                }
            }));
        }
    }

    fn watch_index(&mut self, cx: &mut Context<Self>) {
        let on_search = PAGES[self.category.min(PAGES.len() - 1)].id == registry::PageId::Search;
        if !on_search {
            self.index_watch = None;
            self.hot_shown.borrow_mut().clear();
            self.hot_checked.borrow_mut().clear();
            return;
        }
        if self.index_watch.is_some() {
            return;
        }
        self.index_watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(search_page::INDEX_STATUS_REFRESH)
                    .await;
                let alive = this.update(cx, |this, cx| {
                    if SettingsStore::global(cx).read(cx).settings.global_search
                        && this.search.query(cx).is_empty()
                    {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        }));
    }

    fn nav_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let last = PAGES.len() - 1;
        let at = self.category.min(last);
        let to = match key {
            "up" => at.saturating_sub(1),
            "down" => (at + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return false,
        };
        self.show_category(to, cx);
        true
    }

    fn strip_room(cx: &App) -> Option<gpui::Div> {
        Workspace::strip_own_row(cx).then(|| div().h(theme::h_bar()).flex_none())
    }

    fn render_top_bar(
        &self,
        search_box: AnyElement,
        window: &Window,
        cx: &mut App,
    ) -> impl IntoElement + use<> {
        let workspace = self.workspace.upgrade();
        let caption =
            workspace.map_or_default(|ws| ws.update(cx, |ws, cx| ws.page_caption(window, cx)));
        let middle = Workspace::page_title_middle(
            t!("settings.title").into_owned(),
            Icon::Settings,
            Some(search_box),
            ["settings-drag", "settings-drag-end"],
            &self.workspace,
            window,
            cx,
        );
        div()
            .h(theme::h_bar())
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::s_2())
            .pr(theme::s_8())
            .when(theme::sidebar_gone(), |d| {
                d.child(Workspace::window_lead_of(self.workspace.clone(), cx))
            })
            .children(middle)
            .children(caption)
    }

    fn render_nav(&self, compact: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let nav_held = self.nav_focus.is_focused(window);
        let nav_ring = nav_held && window.last_input_was_keyboard();
        let look = NavLook::List {
            compact,
            held: nav_held,
            ring: nav_ring,
        };
        let flyout = (compact && self.nav_flyout.open).then(|| self.render_nav_flyout(cx));
        nav_column(div().id("settings-nav"))
            .debug_selector(|| "settings-nav".to_owned())
            .a11y(gpui::Role::TabList, t!("settings.title"))
            .track_focus(&self.nav_focus)
            .key_stop_plain()
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                if !event.keystroke.modifiers.modified() && this.nav_key(&event.keystroke.key, cx) {
                    cx.stop_propagation();
                }
            }))
            .flex_none()
            .w(if compact { nav_w_compact() } else { nav_w() })
            .relative()
            .border_r_1()
            .border_color(theme::line())
            .when(compact, |d| {
                d.on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    if !*hovered {
                        this.nav_hovered(false, cx);
                    }
                }))
                .on_mouse_move(cx.listener(
                    |this, _: &gpui::MouseMoveEvent, _, cx| {
                        this.nav_hovered(true, cx);
                    },
                ))
            })
            .children(self.nav_categories(look, cx))
            .children(flyout)
            .into_any_element()
    }

    fn render_nav_flyout(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = NavLook::Flyout;
        gpui::deferred(
            nav_column(div().id("settings-nav-flyout"))
                .debug_selector(|| "settings-nav-flyout".to_owned())
                .absolute()
                .top_0()
                .left_0()
                .w(nav_w())
                .occlude()
                .bg(theme::surface())
                .rounded(theme::r_paper())
                .border_r_1()
                .border_color(theme::line())
                .shadow(theme::elev_float())
                .child(Self::flyout_watch(cx))
                .children(self.nav_categories(look, cx)),
        )
        .with_priority(1)
        .into_any_element()
    }

    fn flyout_watch(cx: &mut Context<Self>) -> AnyElement {
        let this = cx.weak_entity();
        gpui::canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let moved = this.clone();
                window.on_mouse_event(move |e: &gpui::MouseMoveEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Capture {
                        let inside = bounds.contains(&e.position);
                        let _ = moved.update(cx, |this, cx| this.nav_flyout_moved(inside, cx));
                    }
                });
                window.on_mouse_event(move |_: &gpui::MouseExitEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Bubble {
                        let _ = this.update(cx, |this, cx| this.nav_flyout_moved(false, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    fn nav_categories(&self, look: NavLook, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let selected = self.category.min(PAGES.len() - 1);
        PAGES
            .iter()
            .enumerate()
            .flat_map(|(ix, def)| {
                let line = (ix + 1 == PAGES.len()).then(nav_line);
                let category = nav_category(ix, def, ix == selected, look, cx);
                line.into_iter().chain(std::iter::once(category))
            })
            .collect()
    }

    fn nav_hovered(&mut self, rest: bool, cx: &mut Context<Self>) {
        self.nav_flyout.rest += 1;
        let ticket = self.nav_flyout.rest;
        if !rest || self.nav_flyout.open {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(super::rail::PEEK_OPEN).await;
            let _ = this.update(cx, |this, cx| {
                if this.nav_flyout.rest == ticket {
                    this.nav_flyout.open = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn nav_flyout_moved(&mut self, inside: bool, cx: &mut Context<Self>) {
        let flyout = &mut self.nav_flyout;
        if inside {
            if flyout.closing {
                flyout.closing = false;
                flyout.close += 1;
            }
            return;
        }
        if flyout.closing || !flyout.open {
            return;
        }
        flyout.closing = true;
        flyout.close += 1;
        let ticket = flyout.close;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(super::rail::PEEK_CLOSE)
                .await;
            let _ = this.update(cx, |this, cx| {
                let flyout = &mut this.nav_flyout;
                if flyout.close == ticket {
                    flyout.closing = false;
                    flyout.open = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn render_content(
        &self,
        s: &Settings,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let ui = Ui {
            open: self
                .dropdown
                .as_ref()
                .map(|d| (d.id, d.keyboard.then_some(d.cursor))),
            view: cx.entity().downgrade(),
            viewport: window.viewport_size(),
            list_scroll: self.list_scroll.clone(),
            list_scrollbar: Rc::clone(&self.list_scrollbar),
            panel: Rc::clone(&self.dropdown_panel),
            buttons: Rc::clone(&self.dropdown_buttons),
        };
        let page = Page {
            s,
            panel: self,
            ui: &ui,
            window,
        };
        let selected = self.category.min(PAGES.len() - 1);
        let query = self.search.query(cx);
        self.search.begin(&query, selected);
        let row_menu = self.row_menu_list(&ui);
        if query.is_empty() {
            let def = &PAGES[selected];
            if let Some(editor) = &self.menu_editor
                && def.id == registry::PageId::ContextMenu
            {
                return super::menu_editor::draw(editor, s, &ui, window, cx);
            }
            search::page(selected);
            let cards = registry::draw_page(def.id, &page, cx);
            search::finish();
            let title = page_title(def);
            let reset = self.page_reset(def.id, s, cx);
            let note = self.reset_note_line(cx);
            return vec![
                div()
                    .pb(theme::s_4())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(theme::s_16())
                    .child(
                        div()
                            .id("settings-page-title")
                            .debug_selector(|| "settings-page-title".to_owned())
                            .a11y(gpui::Role::Heading, title.clone())
                            .aria_level(1)
                            .min_w_0()
                            .map(theme::type_page_title)
                            .child(title),
                    )
                    .children(reset)
                    .into_any_element(),
                div()
                    .flex()
                    .flex_col()
                    .gap(theme::s_8())
                    .children(note)
                    .children(cards)
                    .children(row_menu)
                    .with_animation(
                        ("settings-category-body", selected),
                        rows::anim(),
                        |el, t| crate::motion::slide_in(el, t, 0., rows::ANIM_SLIDE),
                    )
                    .into_any_element(),
            ];
        }
        for (ix, def) in PAGES.iter().enumerate() {
            search::page(ix);
            registry::draw_page(def.id, &page, cx);
        }
        let found = search::finish();
        let pages: Vec<(SharedString, Icon)> = PAGES
            .iter()
            .map(|def| (page_title(def), def.icon))
            .collect();
        let focused = self.search.input.focus_handle(cx).is_focused(window);
        vec![self.search.results(&query, found, &pages, focused, cx)]
    }
}

impl Render for SettingsPanel {
    #[expect(
        clippy::too_many_lines,
        reason = "the page with its search row in either place, its overlays and its keys"
    )]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(marke_intents)]
        self.watch_keyboard(cx);
        crate::redraw::drawing(cx.entity_id());
        self.sync_dropdown_popup(window, cx);
        let s = SettingsStore::global(cx).read(cx).settings.clone();
        let tabs_in_title = Workspace::tabs_in_title(cx);
        let search_box = search::search_box(&self.search, window, cx);
        let (top_bar, search_row) = if tabs_in_title {
            let row = div()
                .flex_none()
                .w_full()
                .px(theme::s_32())
                .pt(theme::s_16())
                .flex()
                .justify_center()
                .child(
                    div()
                        .w_full()
                        .max_w(page_max_w())
                        .h(theme::h_ctx())
                        .flex()
                        .items_center()
                        .child(search_box),
                );
            (None, Some(row))
        } else {
            (Some(self.render_top_bar(search_box, window, cx)), None)
        };
        let strip_room = Self::strip_room(cx);
        #[cfg(windows)]
        let uninstall_dialog = self.render_uninstall_dialog(cx);
        #[cfg(not(windows))]
        let uninstall_dialog: Option<AnyElement> = None;
        let reset_dialog = self.reset_dialog(cx);
        let compact = window.viewport_size().width < nav_compact_below();
        if !compact {
            self.nav_flyout.open = false;
        }
        if window.focused(cx).is_none() {
            let focus = self.focus.clone();
            cx.defer_in(window, move |_, window, cx| {
                if window.focused(cx).is_none() {
                    window.focus(&focus, cx);
                }
            });
        }
        crate::keynav::set_view(Some(self.scroll.clone()));
        let nav = self.render_nav(compact, window, cx);
        let content = self.render_content(&s, window, cx);
        let body = div()
            .id("settings-scroll")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .px(theme::s_32())
                    .pt(theme::s_24())
                    .pb(theme::s_32())
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .max_w(page_max_w())
                            .flex()
                            .flex_col()
                            .gap(theme::s_4())
                            .children(content),
                    ),
            );
        div()
            .id("settings-page")
            .a11y(gpui::Role::Group, t!("settings.title"))
            .key_context("SettingsPage")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(Self::dropdown_up))
            .on_action(cx.listener(Self::dropdown_down))
            .on_action(cx.listener(Self::dropdown_accept))
            .on_action(cx.listener(Self::next_control))
            .on_action(cx.listener(Self::prev_control))
            .on_action(cx.listener(Self::other_area))
            .on_action(cx.listener(Self::focus_settings_search))
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .children(top_bar)
            .children(strip_room)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .mr(theme::paper_gap())
                    .mb(theme::paper_gap())
                    .rounded(theme::r_paper())
                    .bg(theme::paper())
                    .shadow(theme::elev_2())
                    .overflow_hidden()
                    .child(
                        div().w_full().flex_1().min_h_0().flex().child(nav).child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .flex()
                                .flex_col()
                                .children(search_row)
                                .child(div().flex_1().min_h_0().child(body).children(
                                    crate::explorer::edge_scroller(
                                        self.scroll.clone(),
                                        crate::explorer::ScrollAxis::Vertical,
                                        cx,
                                    ),
                                )),
                        ),
                    )
                    .child(crate::scrollbar::scrollbar(
                        self.scroll.clone(),
                        Rc::clone(&self.scrollbar_drag),
                    ))
                    .children(uninstall_dialog)
                    .children(reset_dialog),
            )
    }
}

#[cfg(test)]
impl SettingsPanel {
    pub(crate) fn accent_input_for_test(&self) -> Entity<TextInput> {
        self.accent_input.clone()
    }

    pub(crate) fn scroll_for_test(&self) -> (Pixels, Pixels) {
        (self.scroll.offset().y, self.report_scroll.offset().y)
    }

    pub(crate) fn dropdown_placed_for_test(&self) -> Option<crate::popup::ScreenRect> {
        self.dropdown.as_ref()?.popup.placed()
    }

    pub(crate) fn dropdown_drawn_for_test(&self) -> Option<crate::popup::ScreenRect> {
        self.dropdown.as_ref()?.popup.drawn_on_screen()
    }

    pub(crate) fn set_fonts_for_test(&mut self, names: &[String]) {
        self.fonts = Rc::new(names.iter().cloned().map(SharedString::from).collect());
    }

    pub(crate) fn list_scroll_for_test(&self) -> (Pixels, Pixels) {
        let handle = self.list_scroll.0.borrow().base_handle.clone();
        (-handle.offset().y, handle.max_offset().y)
    }

    pub(crate) fn dropdown_cursor_for_test(&self) -> Option<(usize, bool)> {
        let dropdown = self.dropdown.as_ref()?;
        Some((dropdown.cursor, dropdown.keyboard))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_import_opens_the_page_with_the_backup() {
        assert_eq!(PAGES[GENERAL].id, registry::PageId::General);
        assert!(
            registry::ROWS
                .iter()
                .any(|r| r.key == "backup" && r.page == registry::PageId::General)
        );
    }
}
