// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use std::path::{Path, PathBuf};
use std::rc::Rc;

use arke_core::filetype::FileKind;
use gpui::{
    AnyElement, App, Bounds, Context, Div, Entity, Pixels, Point, ScrollHandle, SharedString,
    Subscription, Window, div, prelude::*,
};

use super::pindrop;
use super::sidebar_keys::{NavRow, Part};
use super::{Tab, Workspace};
use crate::assets::{Icon, archive_type};
use crate::explorer::drop_policy::Target as DropTarget;
use crate::explorer::{Added, DropPlace, Explorer, TakesDrops as _, kind_icon};
use crate::redraw::Stores;
use crate::shell::{KnownFolder, Place, PlaceKind};
use crate::text_input::TextInput;
use crate::theme;

use favorites::FavoriteRename;
use tree::Tree;

#[cfg(test)]
use super::tabdrag::PlaceRow;
#[cfg(test)]
use gpui::px;

mod actions;
mod favorites;
mod foot;
mod groups;
mod layout;
mod menu;
mod pin_drag;
mod sections;
mod submenu;
mod tabs;
mod tiles;
mod tree;
mod tree_run;

pub(super) use favorites::{favorite_label, home_favorites, recycle_menu};
pub(super) use foot::{Place as DrawnAt, Shape, noting};
pub(super) use layout::{SectionRuns, TABS_GIVE_WAY, scrolling};
pub(super) use menu::{MenuFor, SidebarMenu, file_menu};
pub(super) use sections::{section_hidden, section_label, section_menu};
pub(super) use submenu::{OpenPlaceMenu, SubMenu};
pub(super) use tabs::tab_layout_button;
pub(super) use tiles::TILE_LIFT;
pub(super) use tree::{in_network_section, in_this_pc, place_default_name};
pub(super) use tree_run::Run;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SidebarAction {
    OpenInNewTab(PathBuf),
    OpenInNewWindow(PathBuf),
    MoreOptions(PathBuf),
    OpenInSplit(PathBuf),
    TogglePin(PathBuf),
    TogglePinFile(PathBuf),
    MoveToList(PathBuf),
    MoveToTiles(PathBuf),
    GroupsFor(PathBuf),
    MoveToGroup {
        path: PathBuf,
        group: Option<String>,
        now: bool,
    },
    NewGroup(PathBuf),
    RenameGroup(String),
    DeleteGroup(String),
    FavoritesAsList(bool),
    HistoryJump {
        pane: gpui::EntityId,
        back: bool,
        steps: usize,
        loc: arke_core::Location,
    },
    TimelineStep {
        back: bool,
        to: gpui::EntityId,
        loc: arke_core::Location,
    },
    CloseTab(usize),
    DuplicateTab(usize),
    CloseOtherTabs(usize),
    CloseAllTabs,
    CloseTabsAfter(usize),
    CloseDuplicateTabs,
    RenameTab(usize),
    TogglePinTab(usize),
    ReopenClosedTab,
    TabToOtherSide(usize),
    TabBesideCurrent(usize),
    CopyTabToOtherSide(usize),
    Unsplit(usize),
    CloseSide(usize),
    SwitchToTab(usize),
    NewTab,

    SaveWorkspace,
    OpenWorkspace {
        name: String,
        tabs: usize,
        now: bool,
    },
    OpenUnsavedTabs {
        tabs: usize,
        now: bool,
    },
    WorkspaceWindow(String),
    WorkspaceAuto {
        name: String,
        on: bool,
    },
    UpdateWorkspace(String),
    WorkspaceFirst {
        name: String,
        on: bool,
    },
    RenameWorkspace(String),
    WorkspaceIcon(String),
    DeleteWorkspace(String),
    DeleteUnsavedTabs,
    MoreWorkspaces,
    OpenCommandPalette,
    TabsToSide,
    MapDrive,
    DisconnectDrive(PathBuf),
    EjectDrive(PathBuf),
    RenamePlace(PathBuf),
    RenameFavorite(PathBuf),
    ChooseIcon(PathBuf),
    ResetIcon(PathBuf),
    HidePlace(PathBuf),
    ForgetShare(PathBuf),
    ForgetRemote(PathBuf),
    RequireSecure(PathBuf),
    ToggleSearchNetwork(PathBuf),
    WindowMinimize,
    WindowMaximize,
    WindowRestore,
    WindowClose,
    OpenSettings,
    OpenRecycleInNewTab,
    EmptyRecycleBin,
    RestoreAllRecycled,
    SetSidebarPeek(bool),
    ToggleFollow(bool),
    ShelfToHere {
        is_move: bool,
    },
    ShelfClear,
    ShelfRemove(PathBuf),
    ShelfOpen(PathBuf),
    ShelfOpenTab,
    ShelfReveal(PathBuf),
    OpenFile(PathBuf),
    OpenAsFolder(PathBuf),
    RevealFile(PathBuf),
    RemoveRecent(PathBuf),
    CopyPath(PathBuf),
    CopyItem(PathBuf),
    PasteInto(PathBuf),
    CutItem(PathBuf),
    RenameFolder(PathBuf),
    DeleteFolder {
        path: PathBuf,
        forever: bool,
    },
    Properties(PathBuf, bool),
    OpenTerminal(PathBuf),
    OpenInExplorer(PathBuf),
    FormatDrive(PathBuf),
    DiskCleanup(PathBuf),
    Layout(super::arrange::LayoutAction),
    HideHomePart(crate::settings::HomePart),
    HomeSettings,
}

pub(super) fn home_part_menu(part: crate::settings::HomePart) -> Vec<SidebarRow> {
    use crate::settings::HomePart;
    let name = match part {
        HomePart::Favorites => t!("sidebar.favorites"),
        HomePart::Drives => t!("home.drives"),
        HomePart::Network => t!("home.network"),
        HomePart::Recent => t!("home.recent"),
    };
    vec![
        row(
            t!("layout.hide_item", name = name),
            SidebarAction::HideHomePart(part),
        ),
        row(t!("cmd.open_settings"), SidebarAction::HomeSettings),
    ]
}

pub(super) type SidebarRow = (SharedString, SidebarAction);

fn row(label: std::borrow::Cow<'_, str>, action: SidebarAction) -> SidebarRow {
    (label.into_owned().into(), action)
}

#[derive(Clone, Copy)]
struct TileLook {
    size: gpui::Size<Pixels>,
    large: bool,
    here: bool,
}

#[derive(Clone)]
pub(crate) struct DraggedPin {
    pub(super) path: PathBuf,
    label: SharedString,
    icon: Icon,
    pub(super) from_tile: bool,
    look: Option<TileLook>,
}

#[derive(Clone, Default, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each page flag mirrors one page the window can show; the sidebar compares them, not a state machine"
)]
pub(super) struct SidebarProps {
    pub(super) home_open: bool,
    pub(super) recycle_open: bool,
    pub(super) settings_open: bool,
    pub(super) whats_new_open: bool,
    pub(super) welcome_open: bool,
    pub(super) view: Option<Entity<Explorer>>,
    pub(super) nav_tips: (String, String),
    pub(super) workspace_name: Option<String>,
    pub(super) making_workspace: bool,
    pub(super) tabs: TabsSnapshot,
}

impl SidebarProps {
    pub(super) const fn page_shown(&self) -> bool {
        self.home_open
            || self.settings_open
            || self.recycle_open
            || self.whats_new_open
            || self.welcome_open
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct TabRow {
    pub(super) id: u64,
    pub(super) titles: Vec<SharedString>,
    pub(super) archives: Vec<Option<String>>,
    pub(super) roots: Vec<Option<Root>>,
    pub(super) folders: Vec<Option<PathBuf>>,
    pub(super) page: Option<Icon>,
    pub(super) pinned: bool,
    pub(super) active_pane: usize,
    pub(super) tip: Option<String>,
    pub(super) flash: Option<u32>,
    pub(super) drop_folder: Option<PathBuf>,
    pub(super) view: gpui::WeakEntity<Explorer>,
}

impl TabRow {
    pub(super) const fn is_split(&self) -> bool {
        self.titles.len() > 1
    }

    pub(super) fn folder_icon(&self, pane: usize) -> AnyElement {
        match self.archives.get(pane) {
            Some(Some(ext)) => crate::assets::archive_visual(ext, theme::icon()),
            _ => folder_or_root(self.root(pane)),
        }
    }

    pub(super) fn root(&self, pane: usize) -> Option<&Root> {
        self.roots.get(pane)?.as_ref()
    }

    pub(super) fn full_title(&self) -> SharedString {
        self.titles
            .iter()
            .map(SharedString::as_ref)
            .collect::<Vec<_>>()
            .join(" | ")
            .into()
    }

    pub(super) fn hover_text(&self) -> Option<String> {
        if !self.pinned {
            return self.tip.clone();
        }
        let title = self.full_title();
        Some(match &self.tip {
            Some(tip) if tip.as_str() != title.as_ref() => format!("{title}\n{tip}"),
            _ => title.to_string(),
        })
    }

    pub(super) fn description(&self) -> Option<String> {
        if !self.pinned {
            return self.tip.clone();
        }
        let pinned = t!("sidebar.tab_pinned");
        Some(match &self.tip {
            Some(tip) => format!("{pinned}\n{tip}"),
            None => pinned.into_owned(),
        })
    }
}

#[derive(Clone, Default)]
pub(super) struct TabsSnapshot {
    pub(super) rows: Vec<TabRow>,
    pub(super) active: usize,
    pub(super) beside: Option<usize>,
    pub(super) dragged: Option<usize>,
    pub(super) reorder: Rc<crate::reorder::Reorder<u64>>,
    pub(super) layout: Rc<std::cell::RefCell<super::tabmove::TabLayoutCache>>,
}

impl PartialEq for TabsSnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.rows == other.rows
            && self.active == other.active
            && self.beside == other.beside
            && self.dragged == other.dragged
            && Rc::ptr_eq(&self.reorder, &other.reorder)
            && Rc::ptr_eq(&self.layout, &other.layout)
    }
}

pub(super) type SectionRow = (crate::layout::Item, u64, usize);

pub(crate) struct Sidebar {
    pub(super) workspace: gpui::WeakEntity<Workspace>,
    pub(super) props: SidebarProps,
    view_watch: Option<(gpui::EntityId, Subscription)>,
    _stores_watch: Vec<Subscription>,
    pub(super) tree: Tree,
    pub(super) peek: super::rail::Peek,
    pub(super) focus: gpui::FocusHandle,
    pub(super) pin_target: pindrop::PinTarget,
    pub(super) places_divider: Option<(Pixels, Pixels, Pixels)>,
    pub(super) favorite_drag: super::tabdrag::FavoriteDrag,
    pub(super) shelf_open: bool,
    pub(super) shelf: super::shelf_view::ShelfPanel,
    pub(super) expand_cue: crate::motion::Cue,
    pub(super) places_scroll: gpui::ScrollHandle,
    pub(super) tabs_scroll: gpui::ScrollHandle,
    pub(super) places_bar: crate::scrollbar::ScrollbarDrag,
    pub(super) places_below_scroll: gpui::ScrollHandle,
    pub(super) places_below_bar: crate::scrollbar::ScrollbarDrag,
    pub(super) tiles_below: std::cell::Cell<bool>,
    pub(super) tabs_bar: crate::scrollbar::ScrollbarDrag,
    pub(super) tabs_revealed: std::cell::Cell<Option<(usize, gpui::Pixels)>>,
    pub(super) tabs_stacked: std::cell::Cell<bool>,
    pub(super) tab_peek: std::cell::Cell<Option<usize>>,
    pub(super) tab_turn: std::cell::Cell<(u64, bool)>,
    pub(super) tab_wheel: std::cell::Cell<gpui::Pixels>,
    pub(super) rail_foot_scroll: gpui::ScrollHandle,
    pub(super) rail_places_scroll: gpui::ScrollHandle,
    pub(super) rail_tabs_scroll: gpui::ScrollHandle,
    pub(super) rail_below_scroll: gpui::ScrollHandle,
    pub(super) place_rename: Option<super::place_rename::PlaceRename>,
    pub(super) favorite_rename: Option<FavoriteRename>,
    pub(super) tab_rename: Option<super::tab_rename::TabRename>,
    pub(super) followed: Option<(PathBuf, usize)>,
    pub(super) follow_pending: std::cell::Cell<bool>,
    pub(super) follow_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub(super) reveal: std::cell::Cell<bool>,
    pub(super) fav_here: std::cell::Cell<bool>,
    pub(super) window_scale: std::cell::Cell<f32>,
    window_height: std::cell::Cell<Pixels>,
    pub(super) here_row: std::cell::Cell<Option<(Part, usize)>>,
    pub(super) snap_tiles: std::cell::Cell<bool>,
    pub(super) tile_rows: std::cell::Cell<usize>,
    pub(super) tiles_item: std::cell::Cell<usize>,
    pub(super) grid_height: std::cell::Cell<Option<f32>>,
    pub(super) section_cue: (Option<crate::settings::SidebarSection>, crate::motion::Cue),
    pub(super) group_cue: (Option<String>, crate::motion::Cue),
    pub(super) shelf_cue: crate::motion::Cue,
    pub(super) swell: crate::motion::Swell,
    arrived: (Option<String>, crate::motion::Cue),
    pub(super) foot_scroll: gpui::ScrollHandle,
    foot_revealed: std::cell::RefCell<Option<(Option<String>, usize)>>,
    foot_here: foot::Place,
    heading_at: foot::Place,
    pub(super) foot_row: foot::Place,
    pub(super) foot_plus: foot::Place,
    pub(super) frame_wanted: std::cell::Cell<bool>,
    pub(super) keys: super::sidebar_keys::SidebarKeys,
    pub(super) places_glide: crate::motion::Glide<PathBuf>,
    pub(super) tabs_glide: [crate::motion::Glide<u64>; 2],
    pub(super) sections_flip: std::rc::Rc<crate::motion::Flip<SectionRow>>,
    pub(super) place_starts: std::cell::RefCell<Vec<(usize, u64)>>,
    pub(super) sections_flip_on: std::cell::Cell<bool>,
}

impl Sidebar {
    pub(super) fn new(workspace: gpui::WeakEntity<Workspace>, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        Self {
            workspace,
            props: SidebarProps::default(),
            view_watch: None,
            _stores_watch: crate::redraw::follow(
                Stores::SETTINGS
                    | Stores::SHELF
                    | Stores::WORKSPACES
                    | Stores::UPDATE
                    | Stores::BIN
                    | Stores::DRIVES,
                cx,
            ),
            tree: Tree::default(),
            peek: super::rail::Peek::default(),
            focus,
            pin_target: pindrop::PinTarget::default(),
            places_divider: None,
            favorite_drag: super::tabdrag::FavoriteDrag::default(),
            shelf_open: false,
            shelf: super::shelf_view::ShelfPanel::new(cx),
            expand_cue: crate::motion::Cue::default(),
            places_scroll: ScrollHandle::new(),
            tabs_scroll: ScrollHandle::new(),
            places_bar: crate::scrollbar::ScrollbarDrag::default(),
            places_below_scroll: ScrollHandle::new(),
            places_below_bar: crate::scrollbar::ScrollbarDrag::default(),
            tiles_below: std::cell::Cell::new(false),
            tabs_bar: crate::scrollbar::ScrollbarDrag::default(),
            tabs_revealed: std::cell::Cell::new(None),
            tabs_stacked: std::cell::Cell::new(false),
            tab_peek: std::cell::Cell::new(None),
            tab_turn: std::cell::Cell::new((0, true)),
            tab_wheel: std::cell::Cell::new(gpui::px(0.)),
            rail_foot_scroll: ScrollHandle::new(),
            rail_places_scroll: ScrollHandle::new(),
            rail_tabs_scroll: ScrollHandle::new(),
            rail_below_scroll: ScrollHandle::new(),
            place_rename: None,
            favorite_rename: None,
            tab_rename: None,
            followed: None,
            follow_pending: std::cell::Cell::new(false),
            follow_cancel: None,
            reveal: std::cell::Cell::new(false),
            fav_here: std::cell::Cell::new(false),
            window_scale: std::cell::Cell::new(1.),
            window_height: std::cell::Cell::default(),
            here_row: std::cell::Cell::new(None),
            snap_tiles: std::cell::Cell::new(false),
            tile_rows: std::cell::Cell::new(0),
            tiles_item: std::cell::Cell::new(0),
            grid_height: std::cell::Cell::new(None),
            section_cue: (None, crate::motion::Cue::default()),
            group_cue: (None, crate::motion::Cue::default()),
            shelf_cue: crate::motion::Cue::default(),
            swell: crate::motion::Swell::default(),
            arrived: (None, crate::motion::Cue::default()),
            foot_scroll: ScrollHandle::new(),
            foot_revealed: std::cell::RefCell::default(),
            foot_here: foot::Place::default(),
            heading_at: foot::Place::default(),
            foot_row: foot::Place::default(),
            foot_plus: foot::Place::default(),
            frame_wanted: std::cell::Cell::new(false),
            keys: super::sidebar_keys::SidebarKeys::default(),
            places_glide: crate::motion::Glide::default(),
            tabs_glide: Default::default(),
            sections_flip: std::rc::Rc::default(),
            place_starts: std::cell::RefCell::default(),
            sections_flip_on: std::cell::Cell::new(false),
        }
    }

    pub(crate) fn place_rename_input(&self, path: &Path) -> Option<Entity<TextInput>> {
        self.place_rename
            .as_ref()
            .filter(|r| crate::place_names::key(&r.path) == crate::place_names::key(path))
            .map(|r| r.input.clone())
    }

    pub(crate) fn tab_rename_input(&self, id: u64) -> Option<Entity<TextInput>> {
        self.tab_rename
            .as_ref()
            .filter(|r| r.id == id)
            .map(|r| r.input.clone())
    }

    pub(super) fn tiles_scroll(&self) -> &ScrollHandle {
        self.list_scroll(if self.tiles_below.get() {
            Part::Below
        } else {
            Part::Above
        })
    }

    pub(super) fn list_scroll(&self, part: Part) -> &ScrollHandle {
        if part == Part::Below {
            &self.places_below_scroll
        } else {
            &self.places_scroll
        }
    }

    pub(super) fn reveal_here(&self) {
        if self.reveal.replace(false)
            && let Some((part, ix)) = self.here_row.get()
        {
            self.list_scroll(part).scroll_to_item(ix);
            self.snap_tiles.set(true);
            self.frame_wanted.set(true);
        }
    }

    pub(super) fn reveal_row(&self, row: Bounds<Pixels>, part: Part) {
        let scroll = match part {
            Part::Above => &self.places_scroll,
            Part::Below => &self.places_below_scroll,
            Part::Foot => {
                self.reveal_in_foot(row);
                return;
            }
        };
        let view = scroll.bounds();
        let offset = scroll.offset();
        let shift = if row.top() < view.top() {
            view.top() - row.top()
        } else if row.bottom() > view.bottom() {
            view.bottom() - row.bottom()
        } else {
            return;
        };
        let y = (offset.y + shift)
            .min(Pixels::ZERO)
            .max(-scroll.max_offset().y);
        scroll.set_offset(gpui::point(offset.x, y));
    }

    pub(super) fn cursor_row(&self) -> Option<NavRow> {
        let keys = &self.keys;
        let cursor = keys.cursor.borrow().clone()?;
        keys.row(&cursor).or_else(|| self.run_row(&cursor))
    }

    pub(super) fn cue_progress(&self, cue: &crate::motion::Cue) -> Option<f32> {
        let t = cue.progress();
        if t.is_some() {
            self.frame_wanted.set(true);
        }
        t
    }

    pub(super) fn on_window<E: ?Sized>(
        &self,
        listener: impl Fn(&mut Workspace, &E, &mut Window, &mut Context<Workspace>) + 'static,
    ) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        let ws = self.workspace.clone();
        move |event: &E, window: &mut Window, cx: &mut App| {
            let _ = ws.update(cx, |this, cx| listener(this, event, window, cx));
        }
    }

    pub(super) fn set_props(&mut self, props: SidebarProps, cx: &mut Context<Self>) {
        let view = props.view.as_ref().map(Entity::entity_id);
        if self.view_watch.as_ref().map(|(id, _)| *id) != view {
            self.view_watch = props
                .view
                .as_ref()
                .map(|v| (v.entity_id(), cx.observe(v, |_, _, cx| cx.notify())));
        }
        if self.props != props {
            self.props = props;
            cx.notify();
        }
    }

    fn place_rename_box(&self, path: &Path) -> Option<Entity<TextInput>> {
        let folder = self.place_rename.as_ref().is_some_and(|r| r.folder);
        if self.props.home_open && !folder {
            return None;
        }
        self.place_rename_input(path)
    }
}

#[cfg(test)]
impl Sidebar {
    pub(crate) const fn tree(&self) -> &Tree {
        &self.tree
    }

    pub(crate) fn favorite_selected(&self) -> bool {
        self.fav_here.get()
    }

    pub(crate) fn places_overflow(&self) -> Pixels {
        self.places_scroll.max_offset().y
    }

    pub(crate) fn places_offset(&self) -> Pixels {
        self.places_scroll.offset().y
    }

    pub(crate) fn tabs_scroll(&self) -> (Pixels, Pixels) {
        (self.tabs_scroll.max_offset().y, self.tabs_scroll.offset().y)
    }

    pub(crate) fn cursor(&self) -> Option<String> {
        self.keys.cursor.borrow().as_ref().map(ToString::to_string)
    }

    pub(crate) fn tile_slide_from(&self, path: &Path) -> Option<(f32, f32)> {
        self.favorite_drag.tiles.sliding_from(&path.to_path_buf())
    }

    pub(crate) fn list_row_slide_from(&self, path: Option<&Path>) -> Option<f32> {
        let key = path.map_or(PlaceRow::After(0), |p| PlaceRow::Pinned(p.to_path_buf(), 0));
        self.favorite_drag.rows.sliding_from(&key).map(|(_, dy)| dy)
    }

    pub(crate) fn tiles_sliding(&self) -> Vec<PathBuf> {
        let mut sliding = self.favorite_drag.tiles.sliding();
        sliding.sort();
        sliding
    }

    pub(crate) const fn peek_open(&self) -> bool {
        self.peek.is_open()
    }

    pub(crate) fn set_section_cue_playing(&mut self, playing: bool) {
        self.section_cue.1.set_playing_for_test(playing);
    }

    pub(crate) const fn expand_serial(&self) -> u64 {
        self.expand_cue.serial()
    }

    pub(crate) fn tab_glide(&self) -> Option<Bounds<Pixels>> {
        self.tabs_glide[0].moving_from()
    }

    pub(crate) fn scroll_places(&mut self, y: Pixels, cx: &mut Context<Self>) {
        self.places_scroll.set_offset(gpui::point(px(0.), -y));
        cx.notify();
    }
}

pub(super) enum SidebarEvent {
    Open {
        path: PathBuf,
        modifiers: gpui::Modifiers,
    },
    OpenMiddle {
        path: PathBuf,
        modifiers: gpui::Modifiers,
    },
    ToggleFolder { path: PathBuf, favorite: bool },
    Action(SidebarAction),
    OpenMenu {
        position: Point<Pixels>,
        items: Vec<SidebarRow>,
    },
    FolderMenu {
        path: PathBuf,
        depth: usize,
        favorite: bool,
        position: Point<Pixels>,
    },
}

impl gpui::EventEmitter<SidebarEvent> for Sidebar {}

pub(super) fn display_name(path: &Path) -> String {
    crate::place_names::folder_name(path)
}

pub(super) fn location_name(loc: &arke_core::Location) -> String {
    match loc {
        arke_core::Location::Folder(path) => display_name(path),
        arke_core::Location::Page(arke_core::NavPage::Home) => t!("home.title").into_owned(),
        arke_core::Location::Page(arke_core::NavPage::RecycleBin) => {
            t!("recycle.title").into_owned()
        }
    }
}

pub(crate) const fn place_icon(kind: PlaceKind) -> Icon {
    match kind {
        PlaceKind::Folder(kf) => known_icon(kf),
        PlaceKind::Drive { remote: true, .. } => Icon::NetDrive,
        PlaceKind::Drive { .. } => Icon::Drive,
        PlaceKind::Wsl => Icon::Terminal,
        PlaceKind::Phone => Icon::Phone,
        PlaceKind::Cloud => Icon::Cloud,
    }
}

pub(crate) fn root_icon(path: &Path, places: &[Place]) -> Option<Icon> {
    let listed = places.iter().find(|place| {
        matches!(
            place.kind,
            PlaceKind::Drive { .. } | PlaceKind::Wsl | PlaceKind::Phone
        ) && bare_text(&place.path).eq_ignore_ascii_case(bare_text(path))
    });
    if let Some(place) = listed {
        return Some(place_icon(place.kind));
    }
    if let Some(url) = arke_core::remote::RemoteUrl::from_path(path) {
        let icon = if url.scheme.is_mtp() {
            Icon::Phone
        } else {
            Icon::NetDrive
        };
        return url.is_root().then_some(icon);
    }
    let share = arke_core::net::is_share_root(path);
    if arke_core::net::is_wsl(path) {
        return share.then_some(Icon::Terminal);
    }
    if share || arke_core::net::bare_server(path).is_some() {
        return Some(Icon::NetDrive);
    }
    (path.has_root() && path.parent().is_none()).then_some(Icon::Drive)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Root {
    icon: Icon,
    path: PathBuf,
}

impl Root {
    pub(super) fn of(
        path: &Path,
        places: &[Place],
        known: &crate::known_places::KnownMap,
    ) -> Option<Self> {
        let icon = root_icon(path, places).or_else(|| known.kind_of(path).map(known_icon))?;
        Some(Self {
            icon,
            path: path.to_path_buf(),
        })
    }
}

pub(super) fn page_or_root(page: Option<Icon>, root: Option<&Root>) -> AnyElement {
    page.map_or_else(|| folder_or_root(root), page_visual)
}

pub(super) fn page_visual(icon: Icon) -> AnyElement {
    gpui::svg()
        .path(icon.path())
        .size(theme::icon())
        .flex_none()
        .text_color(theme::text_muted())
        .into_any_element()
}

pub(super) fn folder_or_root(root: Option<&Root>) -> AnyElement {
    match root {
        Some(Root { icon, path }) => {
            crate::assets::place_visual(path, *icon, theme::icon(), theme::text_muted())
        }
        None => kind_icon(FileKind::Folder, theme::icon()),
    }
}

fn bare_text(path: &Path) -> &[u8] {
    let mut text = path.as_os_str().as_encoded_bytes();
    while let [rest @ .., b'\\' | b'/'] = text {
        text = rest;
    }
    text
}

pub(super) const fn known_icon(kf: KnownFolder) -> Icon {
    match kf {
        KnownFolder::Profile => Icon::KfUser,
        KnownFolder::Shared => Icon::Folder,
        KnownFolder::Desktop => Icon::KfDesktop,
        KnownFolder::Downloads => Icon::KfDownload,
        KnownFolder::Documents => Icon::KfDocuments,
        KnownFolder::Pictures => Icon::KfPictures,
        KnownFolder::Music => Icon::KfMusic,
        KnownFolder::Videos => Icon::KfVideos,
    }
}

trait FileDropTarget: Sized {
    fn with_file_drop(self, place: DropPlace, cx: &App) -> Self;
}

impl FileDropTarget for gpui::Stateful<gpui::Div> {
    fn with_file_drop(self, place: DropPlace, cx: &App) -> Self {
        self.relative()
            .children(place.spring_bar(cx))
            .drop_target(place)
    }
}

impl Workspace {
    pub(super) fn tab_target(ws: &gpui::WeakEntity<Self>) -> crate::spring::Target {
        crate::spring::Target::Workspace(ws.clone())
    }

    pub(super) fn shelf_drop_place(key: &str, ws: gpui::WeakEntity<Self>) -> DropPlace {
        DropPlace::new(DropTarget::Shelf, Self::tab_target(&ws))
            .key(key.to_owned())
            .on_add(move |added, _, cx| {
                if let Added::Shelf(items) = added {
                    let _ = ws.update(cx, |ws, cx| ws.add_to_shelf_from_drop(items, cx));
                }
            })
    }
}

impl Workspace {
    #[cfg(test)]
    pub(crate) fn tab_row_id(&self, ix: usize) -> gpui::ElementId {
        ("tab", self.tabs.get(ix).map_or(u64::MAX, |t| t.id)).into()
    }

    #[cfg(test)]
    pub(crate) fn tab_tip(&self, ix: usize, cx: &App) -> Option<String> {
        let tab = self.tabs.get(ix)?;
        Self::tip_of(tab, &self.pane_pages(tab), cx)
    }

    fn pane_pages(&self, tab: &Tab) -> Vec<Option<(String, Icon)>> {
        tab.panes
            .iter()
            .map(|p| self.page_title(p.view.entity_id()))
            .collect()
    }

    fn tip_of(tab: &Tab, pages: &[Option<(String, Icon)>], cx: &App) -> Option<String> {
        let lines: Vec<String> = tab
            .panes
            .iter()
            .zip(pages)
            .filter_map(|(p, page)| match page {
                Some((title, _)) => Some(title.clone()),
                None => p
                    .view
                    .read(cx)
                    .display_path()
                    .map(arke_core::path::shown_text),
            })
            .collect();
        (!lines.is_empty()).then(|| {
            lines.join(
                "
",
            )
        })
    }
}

impl Workspace {
    pub(super) fn own_name(tab: &Tab) -> Option<&str> {
        tab.name.as_deref().filter(|_| tab.pinned)
    }

    pub(super) fn sidebar_props(&self, cx: &mut App) -> SidebarProps {
        let mut rows = Vec::with_capacity(self.tabs.len());
        let active = self.active_view().read(cx);
        let places = std::sync::Arc::clone(&active.places);
        let known = std::sync::Arc::clone(&active.known);
        for (ix, tab) in self.tabs.iter().enumerate() {
            let pages = self.pane_pages(tab);
            let mut titles: Vec<SharedString> = tab
                .panes
                .iter()
                .zip(&pages)
                .map(|(p, page)| {
                    page.as_ref().map_or_else(
                        || p.view.read(cx).tab_title(),
                        |(title, _)| title.clone().into(),
                    )
                })
                .collect();
            if let Some(name) = Self::own_name(tab)
                && let [only] = titles.as_mut_slice()
                && pages.first().is_some_and(Option::is_none)
            {
                *only = name.to_owned().into();
            }
            rows.push(TabRow {
                id: tab.id,
                page: pages
                    .get(tab.active_pane)
                    .and_then(Option::as_ref)
                    .map(|&(_, icon)| icon)
                    .or_else(|| (tab.view().read(cx).shows_shelf()).then_some(Icon::Shelf)),
                tip: Self::tip_of(tab, &pages, cx),
                archives: tab
                    .panes
                    .iter()
                    .map(|p| p.view.read(cx).display_path().and_then(archive_type))
                    .collect(),
                roots: tab
                    .panes
                    .iter()
                    .zip(&pages)
                    .map(|(p, page)| {
                        let folder = p.view.read(cx).display_path();
                        let folder = folder.filter(|_| page.is_none());
                        folder.and_then(|path| Root::of(path, &places, &known))
                    })
                    .collect(),
                folders: tab
                    .panes
                    .iter()
                    .zip(&pages)
                    .map(|(p, page)| {
                        let folder = p.view.read(cx).display_path();
                        folder.filter(|_| page.is_none()).map(Path::to_path_buf)
                    })
                    .collect(),
                titles,
                pinned: tab.pinned,
                active_pane: tab.active_pane,
                flash: self.tab_flash(ix),
                drop_folder: self.tab_drop_folder(ix, cx),
                view: tab.view().downgrade(),
            });
        }
        let tabs = TabsSnapshot {
            rows,
            active: self.active,
            beside: self.beside_tab().filter(|_| self.two_strips()),
            dragged: self.tab_drag.tab,
            reorder: Rc::clone(&self.tab_drag.tabs),
            layout: Rc::clone(&self.tab_layout),
        };
        SidebarProps {
            home_open: self.home_open(),
            recycle_open: self.recycle_open(),
            settings_open: self.settings_open(),
            whats_new_open: self.whats_new_open(),
            welcome_open: self.welcome_open(),
            view: Some(self.active_view().clone()),
            nav_tips: (self.nav_tip(true, cx), self.nav_tip(false, cx)),
            workspace_name: self.shown_workspace_name(cx),
            making_workspace: self.making_workspace(cx),
            tabs,
        }
    }
}

impl Sidebar {
    pub(super) fn here(&self, cx: &App) -> Option<PathBuf> {
        if self.props.page_shown() {
            return None;
        }
        self.props
            .view
            .as_ref()?
            .read(cx)
            .display_path()
            .map(Path::to_path_buf)
    }

    fn render_full_sidebar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let body = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .children(self.render_brand_row(cx))
            .children(
                Self::home_sticky(cx)
                    .then(|| self.render_home_button(false, cx))
                    .flatten(),
            )
            .child(self.render_places_and_tabs(cx));
        self.expand_cue.slide(
            body,
            window,
            crate::motion::ease_out_soft,
            -Workspace::drawer_travel(),
            0.,
        )
    }
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::redraw::drawing(cx.entity_id());
        self.sync_follow_setting(cx);
        self.window_scale.set(window.scale_factor());
        self.window_height.set(window.viewport_size().height);
        for place in [
            &self.foot_here,
            &self.heading_at,
            &self.foot_row,
            &self.foot_plus,
        ] {
            place.forget();
        }
        let editing = crate::layout::marks::on();
        if editing != self.sections_flip_on.get() {
            if editing {
                self.sections_flip.start();
            } else {
                self.sections_flip.stop();
            }
            self.sections_flip_on.set(editing);
        }
        self.sections_flip.frame();
        let collapsed = theme::sidebar_collapsed();
        let column = div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .when(collapsed, |d| d.child(self.render_rail(window, cx)))
            .children(self.render_peek(cx))
            .when(!collapsed, |d| {
                d.child(self.render_full_sidebar(window, cx))
            });
        if self.frame_wanted.take() {
            window.request_animation_frame();
        }
        column
    }
}

#[cfg(test)]
impl Workspace {
    pub(crate) const fn sidebar(&self) -> &Entity<Sidebar> {
        &self.sidebar
    }
}

fn here_layer() -> AnyElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .rounded(theme::r_8())
        .bg(theme::here_fill())
        .border_1()
        .border_color(theme::here_line())
        .into_any_element()
}

fn beside_look() -> crate::motion::Look {
    crate::motion::Look {
        fill: theme::wash_strong(),
        line: None,
        radius: theme::r_8(),
    }
}

fn here_look() -> crate::motion::Look {
    crate::motion::Look {
        fill: theme::here_fill(),
        line: Some(theme::here_line()),
        radius: theme::r_8(),
    }
}

pub(crate) fn reload_places_everywhere(cx: &mut App) {
    let mut targets = Vec::new();
    for window in cx.windows() {
        if let Some(workspace) = window.downcast::<Workspace>() {
            let _ = workspace.update(cx, |ws, _, cx| targets.extend(ws.places_targets(cx)));
        }
    }
    crate::explorer::reload_places_of(targets);
}

pub(crate) fn reload_remote_everywhere(folder: &Path, cx: &mut App) {
    for window in cx.windows() {
        if let Some(workspace) = window.downcast::<Workspace>() {
            let _ = workspace.update(cx, |ws, _, cx| ws.reload_remote(folder, None, cx));
        }
    }
}

pub(crate) fn leave_drive_everywhere(drive: &Path, cx: &mut App) {
    for window in cx.windows() {
        if let Some(workspace) = window.downcast::<Workspace>() {
            let _ = workspace.update(cx, |ws, _, cx| ws.leave_drive(drive, cx));
        }
    }
}

#[cfg(test)]
mod tab_row_tests {
    use super::*;

    fn row(titles: &[&str], pinned: bool, tip: Option<&str>) -> TabRow {
        TabRow {
            id: 1,
            titles: titles
                .iter()
                .map(|t| SharedString::from((*t).to_owned()))
                .collect(),
            archives: Vec::new(),
            roots: Vec::new(),
            folders: Vec::new(),
            page: None,
            pinned,
            active_pane: 0,
            tip: tip.map(str::to_owned),
            flash: None,
            drop_folder: None,
            view: gpui::WeakEntity::new_invalid(),
        }
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn a_root_has_the_icon_of_its_place() {
        let drive = |remote| PlaceKind::Drive {
            remote,
            space: None,
        };
        let places: Vec<Place> = [
            (r"C:\", drive(false)),
            (r"R:\", drive(true)),
            (r"C:\Users\me\Cloud", PlaceKind::Cloud),
            (r"\\wsl.localhost\Ubuntu", PlaceKind::Wsl),
            ("mtp://phone1", PlaceKind::Phone),
        ]
        .into_iter()
        .map(|(path, kind)| Place {
            label: String::new(),
            path: path.into(),
            kind,
        })
        .collect();
        for (path, icon) in [
            (r"C:\", Some(Icon::Drive)),
            (r"c:\", Some(Icon::Drive)),
            (r"R:\", Some(Icon::NetDrive)),
            (r"E:\", Some(Icon::Drive)),
            (r"C:\Users", None),
            (r"R:\media", None),
            (r"C:\Users\me\Cloud", None),
            (r"\\nas", Some(Icon::NetDrive)),
            (r"\\nas\media", Some(Icon::NetDrive)),
            (r"\\nas\media\", Some(Icon::NetDrive)),
            (r"\\nas\media\films", None),
            (r"\\wsl.localhost\Ubuntu\", Some(Icon::Terminal)),
            (r"\\wsl.localhost\Ubuntu\home", None),
            ("mtp://phone1", Some(Icon::Phone)),
            ("mtp://phone1/Internal storage", None),
            ("mtp://phone2/", Some(Icon::Phone)),
            ("ftp://nas/", Some(Icon::NetDrive)),
            ("sftp://me@nas/", Some(Icon::NetDrive)),
            ("sftp://me@nas/srv", None),
            ("https://nas/", Some(Icon::NetDrive)),
        ] {
            assert_eq!(root_icon(Path::new(path), &places), icon, "{path}");
        }
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn a_known_folder_has_its_sidebar_icon_wherever_it_is() {
        let places = |downloads: &str| -> Vec<Place> {
            [
                (r"C:\Users\me", KnownFolder::Profile),
                (downloads, KnownFolder::Downloads),
            ]
            .into_iter()
            .map(|(path, kind)| Place {
                label: String::new(),
                path: path.into(),
                kind: PlaceKind::Folder(kind),
            })
            .collect()
        };
        let default = r"C:\Users\me\Downloads";
        for at in [default, r"D:\Mine\Downloads"] {
            let places = places(at);
            let known = crate::known_places::KnownMap::of(&places);
            let icon = |path: &str| Root::of(Path::new(path), &places, &known).map(|r| r.icon);
            assert_eq!(icon(at), Some(Icon::KfDownload), "{at}");
            assert_eq!(icon(&format!(r"{at}\new")), None, "{at}");
            if at != default {
                assert_eq!(icon(default), None);
            }
        }
    }

    #[test]
    fn a_pinned_tab_hover_starts_with_its_full_title() {
        let pinned = row(&["Work", "Docs"], true, Some("C:\\a\nC:\\b"));
        assert_eq!(
            pinned.hover_text().as_deref(),
            Some("Work | Docs\nC:\\a\nC:\\b")
        );
        let plain = row(&["Work"], false, Some("C:\\a"));
        assert_eq!(plain.hover_text().as_deref(), Some("C:\\a"));
        let page = row(&["Home"], true, Some("Home"));
        assert_eq!(page.hover_text().as_deref(), Some("Home"));
        let no_tip = row(&["Work"], true, None);
        assert_eq!(no_tip.hover_text().as_deref(), Some("Work"));
    }
}
