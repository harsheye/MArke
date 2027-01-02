// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use arke_core::{
    DirModel, DirService, Entry, Fs, Gen, History, IoEvent, ListTiming, NavKind, NavPage,
    SearchResults, SearchService, Selection, SortSpec,
};
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyBinding, Pixels, ScrollStrategy,
    SharedString, Subscription, Task, UniformListScrollHandle, Window, actions, prelude::*, px,
};

mod menu;
#[cfg(test)]
pub(crate) use menu::forget_absent as forget_absent_pins;
#[cfg(test)]
pub(crate) use menu::{
    ContextMenu as ContextMenuForTest, EarlyMenu as EarlyMenuForTest, MenuEntry as MenuEntryForTest,
};
pub(crate) mod ahead;
mod asked_sizes;
mod backdrop;
mod bar_layout;
mod bin_ask;
mod bitrate;
pub(crate) mod checks;
mod cloud;
mod columns;
mod compare;
mod confirm;
mod conflict_dialog;
mod conflicts;
mod copying;
mod custom;
mod details;
mod dimensions;
mod dnd;
#[cfg(all(test, target_os = "macos"))]
mod mac_operations;
pub(crate) mod drop_policy;
pub(crate) mod elevate;
pub(crate) mod enter;
mod events;
mod extract_undo;
mod facts;
mod favorite_ops;
mod filters;
mod flow;
mod fold;
mod folder_view;
mod frame;
mod fresh;
mod get_access;
pub(crate) mod groups;
mod header;
mod held_up;
mod hover_info;
pub(crate) use hover_info::{Facts, HoverInfo, HoverList, Spot};
mod icons;
mod kept_search;
mod late_files;
mod layout;
mod length;
mod localized_names;
mod marquee;
mod navigation;
pub(crate) use navigation::{PlacesTarget, reload_places_of};
mod op_view;
pub(crate) mod ops;
mod packed;
mod paste_data;
mod path_bar;
mod path_edit;
pub(crate) mod photos;
mod point;
pub(crate) use point::{HoverPick, PointList, stays_picked};
mod preview;
mod program_marks;
mod reads;
mod refresh_flash;
pub(crate) mod restore_undo;
#[cfg(test)]
pub(crate) use refresh_flash::TINT as REFRESH_TINT;
pub(crate) mod scope;
mod search;
mod search_rename;
pub(crate) mod search_select;
mod search_tokens;
mod selection;
mod selection_totals;
mod shelf_ops;
pub(crate) mod similar;
pub(crate) mod sizes;
mod sort_filter;
mod sort_flyout;
pub(crate) use sort_flyout::{
    ChoiceRow, FLYOUT_W, FlyoutChoice, Looks, SORT_BUTTON, Track, around_rows, column_track,
    columns_width, direction_track, flyout_step, panel_width, sort_control, sort_dialog,
    sort_heading, surface,
};
mod sortopts;
pub(crate) use sortopts::{GroupPick, group_picks};
mod status_chip;
mod status_total;
mod step;
pub(crate) use step::{Landing, Lines, Step, bind_steps, on_steps};
pub(crate) mod tagging;
mod toolbar;
pub(crate) use toolbar::{FlyoutKeys, ToolbarKeys, ToolbarStop};
mod top_bar;
mod tree;
mod typing;
#[cfg(test)]
pub(crate) use sizes::{FolderSize, outdate as outdate_sizes};
pub(crate) use typing::{ListTyping, TypedList, typed_text};
mod version_marks;
mod view;
mod viewopts;

pub(crate) use dnd::{
    Added, DragPreview, DraggedFiles, DraggingOutside, DropPlace, Edges, FileDrag, Look,
    PendingDragOut, PendingDrop, RecycledDrag, RightDrag, ScrollAxis, ShelfDrag, TakesDrops,
    clear_drop_hover, decide_other, drop_over, edge_scroller, end_list_drag, favorite_leaves_at,
    forget_shortcuts, hovered_at, in_drop_folder, keys_changed_mid_drag, landing, landing_on,
    list_drag_ended, new_drop_folder, places_edge_scroller, report_nothing, stop_drag,
    told_highlight,
};
#[cfg(test)]
pub(crate) use dnd::{
    ListDragStart, decide_for_test, drop_for_test, drop_hover_for_test, landed_for_test,
};
pub(crate) use facts::fixed_by_path;
pub(crate) use icons::IconSize;
pub(crate) use icons::{ZoomList, ZoomTarget, zoom as icon_zoom};
pub(crate) use layout::{SharedPreview, col_gap, shared_preview};
#[cfg(any(windows, test))]
pub(crate) use menu::learn_warmed_menu;
pub(crate) use menu::{Pack, app_name, open_in_file_manager_label};
pub(crate) use menu::{
    MenuConfirm, MenuDismiss, MenuDown, MenuEnd, MenuHome, MenuLeft, MenuRight, MenuUp,
};
pub(crate) use menu::{Cues, access_key_text, access_text, assign_access};
pub(crate) use menu::{
    MenuCommand, PageMenu, PlaceMenu, SideMenu, SideRow, glyph_for, submenu_chevron,
};
pub(crate) use menu::{
    Inside, MenuKind, MenuOwner, Shown, ShownButton, ShownRow, action_label, action_name,
    action_room, icon_row_holds, menu_built_layout, menu_sample, most_buttons, pin_is_submenu,
    pin_look, widest as widest_menu,
};
#[cfg(test)]
pub(crate) use preview::VideoShown;
pub(crate) use preview::program_rows;
#[cfg(test)]
pub(crate) use preview::{PreviewBody, PreviewData};
#[cfg(test)]
pub(crate) use preview::{Saved, saved_since, take_built_rows_for_test};
pub(crate) use selection::{OnRelease, press_selection, release_selection};
pub(crate) use top_bar::{
    AdminAlone, TitleLayout, page_search_row, tabs_in_title_bar, title_name_width,
    title_search_place,
};

pub(crate) use bar_layout::edit_layout_button;
pub(crate) use confirm::{ConfirmButton, ConfirmKeys, confirm_keys};
pub(crate) use confirm::{admin_item, extension_changed};
pub(crate) use conflicts::Answers;
#[cfg(test)]
pub(crate) use conflicts::Choice;
pub(crate) use details::text_width;
pub(crate) use header::{ColumnList, Divider, Measure, Resizing, SortedBy, label_cell};
pub(crate) use marquee::{
    Ground, ListBounds, Marquee, MarqueeList, Tiles, beside_text, drawn_height, lines_between,
    lines_on_screen, select_hits,
};
pub(crate) use ops::commit_problem;
pub(crate) use ops::{
    CopyFiles, CutFiles, DeleteFiles, NewFolder, PasteFiles, RedoFileOp, RedoStack, RenameFile,
    UndoFileOp, UndoHistory,
};
#[cfg(test)]
pub(crate) use ops::{changes_share_list, typing_problem};
pub(crate) use view::buttons::{
    caption_buttons, ghost_button, ghost_button_signal, vertical_divider, view_segment,
};
pub(crate) use view::cells::RENAME_MAX_LINES;
pub(crate) use view::cells::date_cell;
pub(crate) use view::cells::location_box;
pub(crate) use view::cells::size_box;
pub(crate) use view::cells::{
    arke_icon, entry_icon, file_icon, kind_icon, known_folder_icon, path_icon, system_icon,
    typed_icon,
};
pub(crate) use view::cells::{row_wash, shown_file_name, shown_name};
#[cfg(test)]
pub(crate) use view::decor::drawn;
pub(crate) use view::decor::{Decoration, Marks};
pub(crate) use view::list::grid_columns;
pub(crate) use view::shells::{
    has_ring, item_list, row_height, row_shell, scrolled, tile_line, tile_name, tile_shell,
    tile_visual,
};
pub(crate) use view::toasts::{error_toast_keyed, toast_width};

use crate::bench::Bench;
use crate::media::MediaStore;
use crate::redraw::Stores;
use crate::settings::{Density, SettingsStore};
use crate::shell::WindowRef;
use crate::shell::{Place, Shell};
use crate::text_input::TextInput;

actions!(
    explorer,
    [
        SelectPrev,
        SelectNext,
        SelectPageUp,
        SelectPageDown,
        SelectFirst,
        SelectLast,
        ExtendPrev,
        ExtendNext,
        ExtendLeft,
        ExtendRight,
        ExtendPageUp,
        ExtendPageDown,
        ExtendFirst,
        ExtendLast,
        CursorPrev,
        CursorNext,
        CursorLeft,
        CursorRight,
        CursorFirst,
        CursorLast,
        SelectAll,
        InvertSelection,
        ToggleCursor,
        SpacePreview,
        Escape,
        OpenSelected,
        OpenInNewTab,
        OpenInSplit,
        ShowProperties,
        OpenLocation,
        GoUp,
        GoBack,
        GoForward,
        Refresh,
        FocusPathBar,
        FocusFilter,
        FocusSearch,
        FocusComputerSearch,
        ToggleSearchMode,
        ToggleHidden,
        ToggleExtensions,
        TogglePreviewDetails,
        CollapseAllGroups,
        ExpandAllGroups,
        FitColumns,
        CopyAsPath,
        MoveLeft,
        MoveRight,
        ViewDetails,
        ViewIcons,
        ViewIconsExtraLarge,
        ViewIconsMedium,
        ViewIconsSmall,
        ViewColumns,
        ViewPhotos,
        ViewList,
        ToggleTree,
        CopyToPeer,
        MoveToPeer,
        FocusOtherPane,
        AddToShelf,
        LookZoomIn,
        LookZoomOut,
        LookZoomReset,
        LookOpenWith,
    ]
);

pub(crate) fn bind_keys(cx: &mut App) {
    crate::components::dialog::bind_keys(cx);
    path_bar::bind_keys(cx);
    view::toasts::bind_keys(cx);
    view::list::bind_failed_keys(cx);
    crate::properties::bind_keys(cx);
    bind_steps("FileList", cx);
    let list = Some("FileList");
    #[cfg(target_os = "macos")]
    {
        let root = Some("Explorer");
        cx.bind_keys([
            KeyBinding::new("cmd-up", GoUp, root),
            KeyBinding::new("cmd-[", GoBack, root),
            KeyBinding::new("cmd-]", GoForward, root),
            KeyBinding::new("cmd-r", Refresh, root),
            KeyBinding::new("cmd-l", FocusPathBar, root),
            KeyBinding::new("cmd-f", FocusFilter, root),
            KeyBinding::new("cmd-shift-f", FocusSearch, root),
            KeyBinding::new("cmd-k", FocusComputerSearch, root),
            KeyBinding::new("cmd-shift-.", ToggleHidden, root),
        ]);
    }
    cx.bind_keys([
        KeyBinding::new("escape", Escape, list),
        KeyBinding::new("enter", OpenSelected, list),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-a", SelectAll, list),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-down", OpenSelected, list),
        KeyBinding::new("ctrl-=", LookZoomIn, list),
        KeyBinding::new("ctrl--", LookZoomOut, list),
        KeyBinding::new("ctrl-0", LookZoomReset, list),
        KeyBinding::new("ctrl-shift-enter", LookOpenWith, list),
        KeyBinding::new("down", SelectNext, Some("FilterBar")),
    ]);
    scope::bind_keys(cx);
    ops::bind_keys(cx);
    confirm::bind_keys(cx);
    tagging::bind_keys(cx);
    conflict_dialog::bind_keys(cx);
    menu::bind_keys(cx);
}

pub(crate) static FILTER_PACE: arke_core::pace::Pace = arke_core::pace::Pace::new(3_000);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ErrorAction {
    Retry(PathBuf),
    Login(PathBuf),
    RetryOp(Box<crate::shell::FileOp>),
    OpenDefault(PathBuf),
    Unlock(PathBuf),
    BrokenDrive(PathBuf),
    UnlistedDisc(PathBuf),
    GetAccess { path: PathBuf, asking: bool },
    ArchivePassword(PathBuf),
}

#[derive(Clone)]
pub(crate) struct Services {
    pub(crate) fs: Arc<dyn Fs>,
    pub(crate) shell: Arc<dyn Shell>,
    pub(crate) remotes: Arc<arke_remote::Remotes>,
}

pub(crate) enum AppEvent {
    Io(IoEvent),
    Search(SearchResults),
    Places(Vec<Place>),
    DiskSpace(Vec<(PathBuf, (u64, u64))>),
    DriveReached {
        root: PathBuf,
        reached: bool,
    },
    DriveLocked(PathBuf),
    DriveNotLocked,
    DriveBroken {
        root: PathBuf,
        fault: crate::shell::DriveFault,
    },
    DiscUnlisted {
        root: PathBuf,
        blank: bool,
    },
    DriveUnlocked(PathBuf),
    FolderAccess {
        path: PathBuf,
        access: crate::shell::FolderAccess,
    },
    AccessAsked {
        path: PathBuf,
        result: Result<crate::shell::AccessGrant, crate::shell::ShellError>,
    },
    FolderGone {
        gone: PathBuf,
        to: PathBuf,
    },
    OpenFailed {
        path: PathBuf,
        error: crate::shell::ShellError,
    },
    ClipboardSet {
        result: Result<u32, crate::shell::ShellError>,
        cut: bool,
        count: usize,
        parent: PathBuf,
        names: std::collections::HashSet<Arc<str>>,
    },
    CutLeft {
        from: u32,
        seq: u32,
        left: Vec<PathBuf>,
    },
    OpFinished {
        verb: &'static str,
        result: Result<crate::shell::OpOutcome, crate::shell::ShellError>,
        follow: Box<ops::OpFollowUp>,
    },
    ConflictAsk(Box<conflicts::Ask>),
    BinAsk(Box<bin_ask::Ask>),
    ShellCommandDone,
    Notice(Result<String, String>),
    Made {
        verb: &'static str,
        items: Vec<PathBuf>,
    },
    OpenFolder(PathBuf),
    EnterArchives {
        folders: Vec<PathBuf>,
        how: enter::EnterIn,
    },
    ArchiveFacts {
        dir: PathBuf,
        folder: Arc<str>,
        generation: Gen,
        facts: Arc<arke_core::archive_fs::FolderFacts>,
    },
    ArchiveOpens {
        generation: Gen,
        path: PathBuf,
        folder: Option<PathBuf>,
    },
    ShortcutTarget {
        from: PathBuf,
        target: PathBuf,
        token: u64,
    },
    RevealPath(PathBuf),
    ExtractProgress {
        job: u64,
        progress: arke_core::archive::ExtractProgress,
    },
    FolderSize {
        progress: bool,
        scan: Arc<std::sync::atomic::AtomicBool>,
        dir: PathBuf,
        name: Arc<str>,
        bytes: Option<u64>,
    },
    AskedFolderSize {
        dir: PathBuf,
        name: Arc<str>,
        bytes: Option<u64>,
    },
    CompressDone {
        job: u64,
        result: Result<arke_core::archive::CompressSummary, arke_core::archive::ArchiveError>,
        name: String,
        dest: PathBuf,
        placed: menu::Placed,
    },
    ExtractDone {
        job: u64,
        result: Result<arke_core::archive::ExtractSummary, arke_core::archive::ArchiveError>,
        folder: Option<String>,
        placed: menu::Placed,
        undo: extract_undo::ExtractUndo,
    },
    ArchiveJobPlacing(u64),
    ArchiveJobDropped(u64),
    ArchiveUnlocked,
    PreviewUnpacked {
        generation: u64,
        copy: PathBuf,
    },
    Preview {
        generation: u64,
        data: preview::PreviewData,
    },
    PanePdfPage(preview::RenderedPage),
    PreviewText {
        generation: u64,
        update: preview::TextUpdate,
    },
    PreviewCreated {
        generation: u64,
        created: std::time::SystemTime,
    },
    PreviewMedia {
        generation: u64,
        details: arke_core::media_info::MediaDetails,
    },
    PreviewProgram {
        generation: u64,
        program: crate::shell::ProgramVersion,
    },
    PreviewPicture {
        generation: u64,
        src: String,
        image: preview::MdImage,
    },
    PreviewMarkdown {
        generation: u64,
        page: preview::MarkdownPage,
    },
    PreviewFolderTotal {
        generation: u64,
        total: sizes::Total,
    },
    StatusFolderTotal {
        request: u64,
        bytes: Option<u64>,
    },
    ZoomImage {
        generation: u64,
        image: Option<Arc<gpui::RenderImage>>,
    },
    ZoomSvg {
        generation: u64,
        parsed: Option<Arc<gpui::ParsedSvg>>,
        sharp: Option<preview::SvgSharp>,
    },
    ParentIo {
        column: u64,
        event: IoEvent,
    },
    LinkTargets {
        generation: Gen,
        found: Vec<(Arc<str>, Option<PathBuf>)>,
    },
    PathFolders {
        request: u64,
        dir: PathBuf,
        folders: Vec<Entry>,
    },
    Tree {
        node: u64,
        rel: Arc<str>,
        event: IoEvent,
    },
    CloudScan {
        dir: PathBuf,
        version: u64,
        rows: cloud::ScannedRows,
        scan: crate::shell::CloudScan,
    },
    CloudFolderHint(PathBuf),
    CloudPinned(Vec<PathBuf>),
    CloudItems {
        dir: PathBuf,
        checked: Vec<(Arc<str>, bool)>,
        found: Vec<(Arc<str>, arke_core::entry::CloudSync)>,
    },
    CloudRechecked {
        dir: PathBuf,
        generation: Gen,
        version: u64,
        changed: bool,
        counts: cloud::CloudCounts,
    },
    ShellSelected {
        dir: PathBuf,
        names: Vec<Arc<str>>,
    },
    ShellMenu(menu::ShellMenuEvent),
    PhotoHeaders {
        job: u64,
        batch: Vec<photos::Found>,
    },
    MediaReads {
        token: u64,
        found: Vec<reads::Found>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TypingIn {
    PathBar,
    Search,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ViewMode {
    #[default]
    Details,
    Icons,
    Columns,
    Photos,
    List,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExplorerEvent {
    OpenInNewTab {
        path: PathBuf,
        activate: bool,
    },
    OpenInSplit {
        path: PathBuf,
    },
    OpenBeside {
        folders: Vec<PathBuf>,
    },
    LockedNav {
        path: PathBuf,
        select: Vec<Arc<str>>,
    },
    OpenLocations {
        folders: Vec<(PathBuf, Vec<Arc<str>>)>,
    },
    LockedNewItem {
        dir: PathBuf,
        kind: ops::NewItem,
    },
    ToggleSplit,
    Activated,
    FocusOtherPane,
    StepStop(bool),
    Arrived {
        dir: PathBuf,
        names: Vec<Arc<str>>,
    },
    ConflictAsked,
    NetLogin(PathBuf),
    ArchivePassword(crate::archive_password::PasswordAsk),
    Navigated {
        path: PathBuf,
        stepped: bool,
        kind: NavKind,
    },
    PageShown {
        page: NavPage,
        kind: NavKind,
    },
    PageHidden {
        kind: NavKind,
    },
    PageBack(NavPage),
    RefreshPage(NavPage),
    OpenHome,
    UpToHome(PathBuf),
    PathFromHome(PathBuf),
    RemoteChanged(PathBuf),
    FoldersChanged {
        dir: PathBuf,
        gone: Vec<Arc<str>>,
        new: Vec<Arc<str>>,
    },
    PathsGone(Vec<PathBuf>),
    FolderRescanned(PathBuf),
    WindowMenu(gpui::Point<gpui::Pixels>),
    ImportSettings(PathBuf),
    ToggleSync,
    ToggleCompare,
    SelectDifferences,
    RenamePlace(PathBuf),
    FolderMenu {
        path: PathBuf,
        position: gpui::Point<Pixels>,
    },
    LayoutMenu {
        item: Option<crate::layout::Item>,
        shown: Vec<crate::layout::Item>,
        position: gpui::Point<Pixels>,
        by_key: bool,
    },
    HistoryMenu {
        back: bool,
        position: gpui::Point<Pixels>,
    },
    SideMenu(MenuCommand),
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about where the pane sits in its tab"
)]
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PaneInfo {
    pub(crate) split: bool,
    pub(crate) beside: bool,
    pub(crate) active: bool,
    pub(crate) peer: Option<PathBuf>,
    pub(crate) share: f32,
    pub(crate) reserve: Pixels,
    pub(crate) trailing: bool,
    pub(crate) preview_host: Option<SharedPreview>,
    pub(crate) synced: bool,
    pub(crate) syncable: bool,
    pub(crate) comparing: bool,
    pub(crate) pair_toggles: bool,
}

impl Default for PaneInfo {
    fn default() -> Self {
        Self {
            split: false,
            beside: false,
            active: true,
            peer: None,
            share: 1.,
            reserve: px(0.),
            trailing: false,
            preview_host: None,
            synced: false,
            syncable: false,
            comparing: false,
            pair_toggles: false,
        }
    }
}

impl EventEmitter<ExplorerEvent> for Explorer {}

pub(crate) struct FailedNav {
    pub(crate) path: PathBuf,
    pub(crate) reason: String,
}

pub(crate) enum PageClosed {
    Nothing,
    Undone,
    Stepped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Printers {
    HandOver,
    Stay,
}

struct PendingNav {
    generation: Gen,
    path: PathBuf,
    kind: NavKind,
    select: Vec<Arc<str>>,
    folder_view: folder_view::PendingView,
    fresh: bool,
}

#[derive(Default, Clone, Copy, Debug)]
pub(crate) struct Metrics {
    pub(crate) first_frame: Option<Duration>,
    pub(crate) first_listing: Option<Duration>,
    listing_ready: bool,
    pub(crate) clock: StartClock,
    pub(crate) clock_first_frame: Option<Duration>,
    timed_listing: Option<Gen>,
    made: Option<Instant>,
    listed: Option<Instant>,
    pub(crate) frames: u32,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StartClock {
    #[default]
    Untimed,
    Cold(Instant),
    Request(Instant),
}

impl StartClock {
    pub(crate) fn for_window(started_at: Instant) -> Self {
        if claim_cold_start(started_at) {
            Self::Cold(started_at)
        } else {
            Self::Untimed
        }
    }
}

static PROCESS_START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

pub(crate) fn mark_process_start(at: Instant) {
    let _ = PROCESS_START.set(at);
}

pub(crate) fn claim_cold_start(started_at: Instant) -> bool {
    static CLAIMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    PROCESS_START.get() == Some(&started_at)
        && !CLAIMED.swap(true, std::sync::atomic::Ordering::Relaxed)
}

type SortJob = (
    Gen,
    u64,
    SortSpec,
    Option<u64>,
    Option<u32>,
    Option<u64>,
    Option<u64>,
);

#[derive(Default)]
struct Resort {
    size_refresh: Option<Task<()>>,
    inflight: Option<SortJob>,
    task: Option<Task<()>>,
    type_names: Option<u32>,
    sizes: Option<(Gen, u64, u64)>,
    pixels: Option<(Gen, u64, u64)>,
    media: Option<(Gen, u64, u64)>,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RowFold {
    row: Option<fold::RowLayout>,
    menu_from_more: bool,
}

impl RowFold {
    #[cfg(test)]
    pub(crate) fn sort_in_more(&self) -> bool {
        self.row.is_some_and(|row| row.sort_folded())
    }

    #[cfg(test)]
    pub(crate) fn toggles_in_more(&self) -> bool {
        self.row.is_some_and(|row| row.toggles_folded())
    }
}

pub(crate) struct Explorer {
    pub(crate) services: Services,
    events_tx: flume::Sender<AppEvent>,
    dir_service: DirService,
    pub(crate) search: search::Search,
    pub(crate) model: Option<DirModel>,
    pending: Option<PendingNav>,
    pub(crate) printers: Printers,
    pub(crate) history: History,
    page: Option<NavPage>,
    pub(crate) global_nav: Option<(bool, bool)>,
    pub(crate) locked: bool,
    pub(crate) sort: SortSpec,
    folder_view: folder_view::State,
    pub(crate) display: DisplayPrefs,
    pub(crate) localized: localized_names::LocalizedNames,
    details: details::DetailsView,
    reads: reads::Reads,
    facts: facts::Facts,
    column_view: columns::ColumnView,
    pub(crate) pending_drop: Option<PendingDrop>,
    pub(crate) right_press: Option<dnd::RightPress>,
    sections: groups::Sections,
    resort: Resort,
    hidden_count: usize,
    pub(crate) selection: Selection,
    pub(crate) cursor: Option<usize>,
    scroll_to_cursor: Option<ScrollStrategy>,
    arrival_focus: Option<Arc<str>>,
    scroll: UniformListScrollHandle,
    list_focus: FocusHandle,
    path_bar: path_bar::PathBar,
    marquee: Option<Marquee<usize>>,
    list_bounds: marquee::ListBounds,
    row_slots: view::RowSlots,
    pub(crate) row_fold: RowFold,
    top_row: top_bar::TopRow,
    toolbar: toolbar::ToolbarKeys,
    flyout: toolbar::FlyoutKeys,
    filter_input: Entity<TextInput>,
    pub(crate) query: String,
    filter_terms: Vec<String>,
    filter: filters::ListFilter,
    panel: scope::SearchPanel,
    pub(crate) search_pick: search_select::SearchPick,
    similar: similar::Similar,
    pc_query: scope::PcQuery,
    typing: ListTyping,
    pub(crate) view_mode: ViewMode,
    pub(crate) icons: icons::IconZoom,
    photos: photos::PhotoWall,
    list_flow: flow::FlowState,
    pub(crate) view_options: viewopts::ViewOptions,
    pub(crate) sort_options: sortopts::SortOptions,
    tree: tree::Tree,
    pub(crate) media: Entity<MediaStore>,
    owner: Option<WindowRef>,
    pub(crate) renaming: Option<ops::Renaming>,
    rename_in_flight: Option<ops::RenameInFlight>,
    pub(crate) context_menu: menu::Menus,
    pub(crate) archives: menu::Archives,
    awaited: ops::Awaited,
    vanished_selection: Option<(Arc<str>, Instant)>,
    pub(crate) running: ops::Running,
    pub(crate) ops_list: op_view::OpsList,
    pub(crate) notice: view::toasts::Notice,
    hover_info: hover_info::HoverInfo,
    pub(crate) places: Arc<[Place]>,
    pub(crate) known: Arc<crate::known_places::KnownMap>,
    pub(crate) pane: PaneInfo,
    pub(crate) compare: Option<Arc<std::collections::HashMap<Arc<str>, arke_core::compare::Mark>>>,
    press: Press,
    pub(crate) preview_cue: crate::motion::Cue,
    pub(crate) view_cue: crate::motion::Cue,
    pub(crate) quick_look: preview::QuickLook,
    pub(crate) external_look: preview::ExternalLook,
    #[cfg(test)]
    pub(crate) renders: u64,
    pub(crate) confirm_dialog: confirm::ConfirmDialog,
    pub(crate) too_big_ask: Option<(Vec<PathBuf>, ops::OpFollowUp, confirm::NoBinWhy)>,
    pub(crate) redirect_ask: Option<(PathBuf, String)>,
    pub(crate) admin_ask: Option<crate::shell::FileOp>,
    pub(crate) taken_name: Option<Box<ops::TakenName>>,
    pub(crate) properties_ask: Vec<ops::PropertiesAsk>,
    folder_sizes: sizes::FolderSizes,
    status_total: status_total::StatusTotal,
    asked_sizes: asked_sizes::AskedSizes,
    sel_totals: selection_totals::TotalsCache,
    pub(crate) preview: Entity<preview::PreviewPane>,
    preview_edge: preview::PaneEdge,
    pub(crate) cloud: cloud::CloudStates,
    pub(crate) version_marks: version_marks::VersionMarks,
    program_marks: program_marks::ProgramMarks,
    pub(crate) tagging: tagging::Tagging,
    pub(crate) measured: view::Measured,
    refresh_flash: refresh_flash::RefreshFlash,
    pub(crate) show_loading: bool,
    held_up: held_up::HeldUpWatch,
    pub(crate) error: Option<String>,
    pub(crate) failed: Option<FailedNav>,
    pub(crate) blank_disc: Option<PathBuf>,
    pub(crate) scrollbar_drag: crate::scrollbar::ScrollbarDrag,
    pub(crate) hscrollbar_drag: crate::scrollbar::ScrollbarDrag,
    pub(crate) ring: std::rc::Rc<op_view::RingState>,
    pub(crate) error_action: Option<ErrorAction>,
    pub(crate) error_failures: Option<(String, crate::shell::FailureList)>,
    error_keys: view::toasts::ErrorKeys,
    failed_keys: [FocusHandle; 4],
    pub(crate) showing_cached: bool,
    retry_token: u64,
    shortcut_targets: Vec<PathBuf>,
    shortcut_origins: Vec<(PathBuf, PathBuf)>,
    last_timing: Option<ListTiming>,
    started_at: Instant,
    pub(crate) metrics: Metrics,
    bench: Option<Bench>,
    loading_task: Option<Task<()>>,
    delta_merge: Option<DeltaMerge>,
    _event_loop: Task<()>,
    _subscriptions: Vec<Subscription>,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent settings (extensions, checkboxes, groups, thumbnails, ...), not a state machine"
)]
pub(crate) struct DisplayPrefs {
    pub(crate) show_extensions: bool,
    pub(crate) show_checkboxes: bool,
    pub(crate) status_chip: bool,
    pub(crate) group: groups::Grouping,
    pub(crate) show_thumbnails: bool,
    pub(crate) network_thumbnails: bool,
    pub(crate) status_marks: bool,
    pub(crate) place_names: crate::place_names::Names,
    language: crate::settings::Language,
    show_hidden: bool,
    hidden_rules: u32,
    pub(crate) density: Density,
    pub(crate) preview_pane: bool,
    pub(crate) search_in_path: bool,
    pub(crate) bar: crate::layout::Bar,
}

impl DisplayPrefs {
    fn new(settings: &crate::settings::Settings) -> Self {
        Self {
            show_extensions: settings.show_extensions,
            show_checkboxes: settings.show_checkboxes,
            status_chip: settings.status_chip,
            group: settings.default_grouping(),
            show_thumbnails: settings.show_thumbnails,
            network_thumbnails: settings.network_thumbnails,
            status_marks: settings.status_marks,
            place_names: settings.place_names.clone(),
            language: crate::settings::Language::System,
            show_hidden: settings.show_hidden,
            hidden_rules: arke_core::entry::hidden_rules_version(),
            density: settings.density,
            preview_pane: settings.preview_pane,
            search_in_path: top_bar::tabs_in_title_bar_of(settings),
            bar: crate::layout::Bar::of(settings),
        }
    }

    fn follow(&mut self, settings: &crate::settings::Settings) {
        self.density = settings.density;
        self.preview_pane = settings.preview_pane;
        self.search_in_path = top_bar::tabs_in_title_bar_of(settings);
        self.show_extensions = settings.show_extensions;
        self.show_checkboxes = settings.show_checkboxes;
        self.status_chip = settings.status_chip;
        self.show_thumbnails = settings.show_thumbnails;
        self.network_thumbnails = settings.network_thumbnails;
        self.status_marks = settings.status_marks;
        if self.place_names != settings.place_names {
            self.place_names = settings.place_names.clone();
        }
    }
}

#[derive(Default)]
struct Press {
    row: bool,
    empty_at: Option<Instant>,
    name: Option<usize>,
    after_marquee: bool,
    on_release: Option<(usize, selection::OnRelease)>,
    last_open: Option<(PathBuf, Option<PathBuf>)>,
    #[cfg(target_os = "macos")]
    mac_click: Option<(PathBuf, Instant)>,
    alt_props_opened: bool,
    rename: Option<Arc<str>>,
    rename_wait: Option<Task<()>>,
    hover_pick: HoverPick,
}

impl Press {
    fn twice_on_empty(&mut self, double: bool) -> bool {
        const JUST_NOW: Duration = Duration::from_secs(1);
        let before = self.empty_at.take();
        if self.row {
            return false;
        }
        self.empty_at = Some(Instant::now());
        double && before.is_some_and(|at| at.elapsed() < JUST_NOW)
    }
}

pub(crate) fn short_path(path: &Path) -> String {
    if let Some(phone) = crate::remote_shell::phone_name(path) {
        return phone;
    }
    let path = arke_core::path::shown(path);
    let parts: Vec<_> = path.components().collect();
    if parts.len() <= 3 {
        return path.display().to_string();
    }
    let tail: PathBuf = parts[parts.len() - 2..].iter().collect();
    format!("…{}{}", std::path::MAIN_SEPARATOR, tail.display())
}

struct DeltaMerge {
    generation: Gen,
    backlog: Vec<arke_core::Delta>,
    _task: Task<()>,
}

pub(crate) struct NoticeAction {
    pub(crate) text: String,
    pub(crate) label: SharedString,
    pub(crate) run: std::rc::Rc<dyn Fn(&mut App)>,
}

pub(crate) use crate::platform::spawn_thread;

pub(crate) const HISTORY_MENU_MAX: usize = 15;

pub(crate) const MENU_NEW_TAB_IN_FRONT: bool = false;

impl Explorer {
    #[expect(
        clippy::too_many_lines,
        reason = "Many fields, each needing an initial value; splitting this up would read worse"
    )]
    pub(crate) fn new(
        services: Services,
        start_path: PathBuf,
        bench: Option<Bench>,
        started_at: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (events_tx, dir_service, search, event_loop) =
            Self::start_services(&services, &start_path, cx);

        let path_input = cx.new(|cx| TextInput::new(t!("path.placeholder").to_string(), cx));
        let input_focus = path_input.read(cx).focus_handle(cx);
        let filter_input = cx.new(|cx| TextInput::new(t!("filter.placeholder").to_string(), cx));
        let media = MediaStore::global(&services, cx);
        let settings = SettingsStore::global(cx);
        let folder_views = crate::folder_views::FolderViewStore::global(cx);
        let preview =
            cx.new(|cx| preview::PreviewPane::new(services.clone(), events_tx.clone(), cx));
        let mut subscriptions = vec![
            cx.subscribe_in(&preview, window, Self::on_preview_event),
            cx.observe(&media, |_, _, cx| cx.notify()),
            cx.observe(&settings, Self::on_settings_changed),
            cx.observe(&folder_views, Self::on_folder_views_changed),
            cx.subscribe_in(&path_input, window, Self::on_path_event),
            cx.on_blur(&input_focus, window, |this, _window, cx| {
                if this.path_bar.editing {
                    this.path_bar.editing = false;
                    this.clear_suggestions();
                    cx.notify();
                }
            }),
            cx.subscribe_in(&filter_input, window, Self::on_filter_event),
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.reread_version_marks(cx);
                    this.ask_marks_again(cx);
                    this.look_for_tagged(cx);
                } else {
                    this.close_quick_look(cx);
                }
            }),
            cx.observe_window_visibility(window, |this, visibility, _, cx| {
                this.set_window_hidden(!visibility.is_visible(), cx);
            }),
        ];
        subscriptions.extend(crate::redraw::follow(
            Stores::OPS
                | Stores::UNDO
                | Stores::CUT
                | Stores::PREFS
                | Stores::SIZES
                | Stores::DRIVES
                | Stores::TAGS,
            cx,
        ));

        let list_focus = cx.focus_handle();
        window.focus(&list_focus, cx);
        subscriptions.push(cx.on_blur(&list_focus, window, Self::keyboard_left));
        let grid_bench = bench
            .as_ref()
            .is_some_and(|b| b.mode() == crate::bench::BenchMode::ScrollGrid);
        let defaults = {
            let s = &settings.read(cx).settings;
            (s.default_sort(), s.default_view, s.default_icon_size)
        };

        let mut this = Self {
            services,
            events_tx,
            dir_service,
            search: search::Search::new(search),
            model: None,
            pending: None,
            printers: Printers::Stay,
            history: History::default(),
            page: None,
            global_nav: None,
            locked: false,
            sort: defaults.0,
            folder_view: folder_view::State::new(
                settings.read(cx).settings.remember_folder_views && bench.is_none(),
                folder_views.read(cx),
                defaults,
            ),
            display: DisplayPrefs::new(&settings.read(cx).settings),
            localized: localized_names::LocalizedNames::default(),
            details: details::DetailsView::new(),
            reads: reads::Reads::default(),
            facts: facts::Facts::default(),
            column_view: columns::ColumnView::new(),
            pending_drop: None,
            right_press: None,
            sections: groups::Sections::new(),
            resort: Resort::default(),
            hidden_count: 0,
            selection: Selection::default(),
            cursor: None,
            scroll_to_cursor: None,
            arrival_focus: None,
            scroll: UniformListScrollHandle::new(),
            list_focus,
            path_bar: path_bar::PathBar::new(path_input),
            marquee: None,
            list_bounds: marquee::ListBounds::default(),
            row_slots: view::RowSlots::new(),
            row_fold: RowFold::default(),
            top_row: top_bar::TopRow::default(),
            toolbar: toolbar::ToolbarKeys::new(cx.focus_handle()),
            flyout: toolbar::FlyoutKeys::new(cx.focus_handle()),
            filter_input,
            query: String::new(),
            filter_terms: Vec::new(),
            filter: filters::ListFilter::default(),
            panel: scope::SearchPanel::new(cx.focus_handle()),
            search_pick: search_select::SearchPick::default(),
            similar: similar::Similar::new(),
            pc_query: scope::PcQuery::default(),
            typing: ListTyping::default(),
            view_mode: if grid_bench {
                ViewMode::Icons
            } else {
                defaults.1
            },
            icons: icons::IconZoom::at(defaults.2),
            photos: photos::PhotoWall::default(),
            list_flow: flow::FlowState::default(),
            view_options: viewopts::ViewOptions::new(),
            sort_options: sortopts::SortOptions::new(),
            tree: tree::Tree::new(settings.read(cx).settings.details_tree),
            media,
            owner: Self::owner_from(window),
            renaming: None,
            rename_in_flight: None,
            context_menu: menu::Menus::default(),
            archives: menu::Archives::new(),
            awaited: ops::Awaited::new(),
            vanished_selection: None,
            running: ops::Running::default(),
            ops_list: op_view::OpsList::default(),
            notice: view::toasts::Notice::new(),
            hover_info: hover_info::HoverInfo::default(),
            places: Arc::default(),
            known: Arc::default(),
            pane: PaneInfo::default(),
            compare: None,
            press: Press::default(),
            preview_cue: crate::motion::Cue::default(),
            view_cue: crate::motion::Cue::default(),
            quick_look: preview::QuickLook::default(),
            external_look: preview::ExternalLook::default(),
            #[cfg(test)]
            renders: 0,
            confirm_dialog: confirm::ConfirmDialog::new(),
            too_big_ask: None,
            redirect_ask: None,
            admin_ask: None,
            taken_name: None,
            properties_ask: Vec::new(),
            folder_sizes: sizes::FolderSizes::default(),
            status_total: status_total::StatusTotal::default(),
            asked_sizes: asked_sizes::AskedSizes::default(),
            sel_totals: selection_totals::TotalsCache::default(),
            preview,
            preview_edge: preview::PaneEdge::default(),
            cloud: cloud::CloudStates::default(),
            version_marks: version_marks::VersionMarks::default(),
            program_marks: program_marks::ProgramMarks::default(),
            tagging: tagging::Tagging::default(),
            measured: view::Measured::new(),
            refresh_flash: refresh_flash::RefreshFlash::default(),
            show_loading: false,
            held_up: held_up::HeldUpWatch::default(),
            error: None,
            failed: None,
            blank_disc: None,
            scrollbar_drag: crate::scrollbar::ScrollbarDrag::default(),
            hscrollbar_drag: crate::scrollbar::ScrollbarDrag::default(),
            ring: std::rc::Rc::default(),
            error_action: None,
            error_failures: None,
            error_keys: view::toasts::ErrorKeys::new(cx),
            failed_keys: std::array::from_fn(|_| cx.focus_handle()),
            showing_cached: false,
            retry_token: 0,
            shortcut_targets: Vec::new(),
            shortcut_origins: Vec::new(),
            last_timing: None,
            started_at,
            metrics: Metrics {
                made: Some(Instant::now()),
                ..Metrics::default()
            },
            bench,
            loading_task: None,
            delta_merge: None,
            _event_loop: event_loop,
            _subscriptions: subscriptions,
        };
        this.navigate(start_path, NavKind::New, cx);
        this.printers = Printers::Stay;
        this
    }

    fn start_services(
        services: &Services,
        start_path: &Path,
        cx: &mut Context<Self>,
    ) -> (flume::Sender<AppEvent>, DirService, SearchService, Task<()>) {
        let (events_tx, events_rx) = flume::unbounded::<AppEvent>();
        let io_tx = events_tx.clone();
        let fs = Arc::clone(&services.fs);
        let sink: arke_core::service::Sink = Arc::new(move |event| {
            let _ = io_tx.send(AppEvent::Io(event));
        });
        let mut dir_service = match ahead::take(start_path, cx) {
            Some(ahead) => ahead.hand_over(fs, sink),
            None => DirService::new(fs, sink),
        };
        if let Some(probe) = services.shell.net_probe() {
            dir_service = dir_service.with_probe(probe);
        }
        let search_tx = events_tx.clone();
        let search = SearchService::with_index(
            Arc::clone(&services.fs),
            Arc::new(move |results| {
                let _ = search_tx.send(AppEvent::Search(results));
            }),
            Some(Arc::new(crate::global_search::indexed_tree)),
        );
        let event_loop = cx.spawn(async move |this, cx| {
            let _ = this.update(cx, Self::take_ahead);
            while let Ok(event) = events_rx.recv_async().await {
                if this
                    .update(cx, |this, cx| this.handle_event(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        });

        {
            let shell = Arc::clone(&services.shell);
            let tx = events_tx.clone();
            spawn_thread("places", move || {
                let _ = tx.send(AppEvent::Places(shell.load_places()));
            });
        }

        (events_tx, dir_service, search, event_loop)
    }

    fn on_settings_changed(&mut self, settings: Entity<SettingsStore>, cx: &mut Context<Self>) {
        let (bar, group, language, remember_views, defaults, show_hidden, hidden_rules) = {
            let settings = &settings.read(cx).settings;
            for place in &settings.remote_places {
                if let Some(url) = arke_core::remote::RemoteUrl::from_path(&place.url) {
                    self.services
                        .remotes
                        .set_key_file(&url, place.key_file.clone());
                }
            }
            if settings.preview_pane && !self.display.preview_pane {
                self.preview_cue.fire();
            }
            self.display.follow(settings);
            self.tree_setting(settings.details_tree);
            (
                crate::layout::Bar::of(settings),
                settings.default_grouping(),
                settings.language,
                settings.remember_folder_views,
                (
                    settings.default_sort(),
                    settings.default_view,
                    settings.default_icon_size,
                ),
                settings.show_hidden,
                (settings.hide_dotfiles, settings.show_protected),
            )
        };
        if !crate::tags::on(cx) {
            self.stop_filling_tags();
        }
        if self.display.bar != bar {
            self.display.bar = bar;
            cx.notify();
        }
        if self.display.group != group {
            self.display.group = group;
            self.ensure_sorted(cx);
        }
        if language != self.display.language {
            self.display.language = language;
            self.refresh_placeholders(&language.locale(), cx);
        }
        let policy = self.folder_view_settings(remember_views);
        if let Some((old_sort, old_view, old_icons)) = self.folder_view.new_defaults(defaults) {
            use folder_view::DefaultsPolicy;
            let follow_sort = match policy {
                DefaultsPolicy::Follow | DefaultsPolicy::KeepView => true,
                DefaultsPolicy::FollowUnchanged => self.sort.same_order(&old_sort),
                DefaultsPolicy::Keep | DefaultsPolicy::KeepSort => false,
            };
            let follow_view = match policy {
                DefaultsPolicy::Follow | DefaultsPolicy::KeepSort => true,
                DefaultsPolicy::FollowUnchanged => {
                    self.view_mode == old_view
                        && (!matches!(old_view, ViewMode::Icons | ViewMode::Photos)
                            || self.icons.size == old_icons)
                }
                DefaultsPolicy::Keep | DefaultsPolicy::KeepView => false,
            };
            if policy == DefaultsPolicy::KeepView {
                self.set_icon_size(defaults.2);
            }
            let mut sort = if follow_sort { defaults.0 } else { self.sort };
            if self.folder_view.folders_follow_setting() {
                sort.mixed = defaults.0.mixed;
                sort.always_first = defaults.0.always_first;
            } else {
                sort.mixed = self.sort.mixed;
                sort.always_first = self.sort.always_first;
            }
            if sort != self.sort {
                self.apply_sort(sort, cx);
            }
            if follow_view {
                self.set_icon_size(defaults.2);
                if defaults.1 != self.view_mode {
                    self.set_view_mode(defaults.1, cx);
                }
            }
        }
        arke_core::entry::set_hidden_rules(hidden_rules.0, hidden_rules.1);
        let rules = arke_core::entry::hidden_rules_version();
        if show_hidden != self.display.show_hidden || rules != self.display.hidden_rules {
            self.display.hidden_rules = rules;
            self.display.show_hidden = show_hidden;
            self.reload(cx);
            self.levels_relist();
            if self.search.mode {
                self.update_search(cx);
            }
        }
        cx.notify();
    }

    pub(super) fn media_is_local(&self, dir: &Path, cx: &mut Context<Self>) -> bool {
        !arke_core::site::off_disk(dir) && self.media.update(cx, |m, _| m.media_allowed(dir))
    }

    pub(super) fn media_ok(&self, dir: &Path, cx: &mut Context<Self>) -> bool {
        if arke_core::site::off_disk(dir) {
            return false;
        }
        let network = self.display.network_thumbnails;
        self.media.update(cx, |m, _| {
            m.media_allowed(dir) || (network && m.known_remote(dir))
        })
    }

    pub(super) fn network_unread(&self, dir: &Path, cx: &mut Context<Self>) -> bool {
        arke_core::site::off_disk(dir)
            || (!self.display.network_thumbnails
                && self.media.update(cx, |m, _| m.known_remote(dir)))
    }
}

impl Focusable for Explorer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.list_focus.clone()
    }
}

impl Drop for Explorer {
    fn drop(&mut self) {
        self.dir_service.cancel();
        self.give_up_if_held_up();
        self.search.service.stop();
    }
}

pub(crate) fn same_folder(a: &Path, b: &Path) -> bool {
    arke_core::path::same(a, b)
}
