// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

use std::borrow::Cow;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use arke_core::format::format_count;
use arke_core::index_query as iq;
use arke_core::index_query::Facet;
use arke_core::index_service::{Listed, OpenSearch};
use arke_core::{Entry, EntryKind, SearchHit, SearchResults};
use gpui::{
    AnyElement, App, ClickEvent, Context, FocusHandle, Focusable, KeyBinding, KeyDownEvent,
    MouseButton, MouseDownEvent, Pixels, SharedString, Window, actions, anchored, deferred, div,
    prelude::*, svg,
};

use super::filters::PanelGeometry;
use super::search_select::Fresh;
use super::{Explorer, ExplorerEvent};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::global_search::{Found, GlobalSearch};
use crate::keynav::step_around;
use crate::theme::{self, UiFont as _};
use crate::workspace::TooltipBelowExt as _;

actions!(
    explorer,
    [
        PanelEnter,
        BoxNext,
        PanelUp,
        PanelDown,
        PanelLeft,
        PanelRight,
        PanelHome,
        PanelEnd,
        PanelActivate,
        PanelClose,
        PanelNext,
        PanelPrev,
        PanelClear,
    ]
);

const PANEL_CONTEXT: &str = "SearchPanel";

pub(crate) fn bind_keys(cx: &mut App) {
    let filter = Some("FilterBar");
    let panel = Some(PANEL_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("tab", BoxNext, filter),
        KeyBinding::new("alt-down", PanelEnter, filter),
        KeyBinding::new("up", PanelUp, panel),
        KeyBinding::new("down", PanelDown, panel),
        KeyBinding::new("left", PanelLeft, panel),
        KeyBinding::new("right", PanelRight, panel),
        KeyBinding::new("home", PanelHome, panel),
        KeyBinding::new("end", PanelEnd, panel),
        KeyBinding::new("enter", PanelActivate, panel),
        KeyBinding::new("space", PanelActivate, panel),
        KeyBinding::new("escape", PanelClose, panel),
        KeyBinding::new("tab", PanelNext, panel),
        KeyBinding::new("shift-tab", PanelPrev, panel),
        KeyBinding::new("delete", PanelClear, panel),
        KeyBinding::new("backspace", PanelClear, panel),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelItem {
    Scope(Scope),
    IndexService,
    IndexRebuild,
    Filter(Facet),
    ClearFilters,
    Contents,
}

pub(super) struct SearchPanel {
    pub(super) menu: Option<Facet>,
    pub(super) menu_cursor: usize,
    pub(super) menu_keys: bool,
    pub(super) focus: FocusHandle,
    pub(super) cursor: PanelItem,
    pub(super) geometry: Rc<RefCell<PanelGeometry>>,
    pub(super) dismissed: bool,
    pub(super) strip_open: bool,
}

impl SearchPanel {
    pub(super) fn new(focus: FocusHandle) -> Self {
        Self {
            menu: None,
            menu_cursor: 0,
            menu_keys: false,
            focus,
            cursor: PanelItem::Scope(Scope::Here),
            geometry: Rc::default(),
            dismissed: false,
            strip_open: false,
        }
    }

    fn open_at(&mut self, at: PanelItem) {
        self.dismissed = false;
        self.strip_open = true;
        self.menu = None;
        self.cursor = at;
    }

    const fn dismiss(&mut self) {
        self.dismissed = true;
        self.strip_open = false;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Move {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    NextRow,
    PrevRow,
}

pub(crate) fn step(rows: &[Vec<PanelItem>], at: PanelItem, mv: Move) -> Option<PanelItem> {
    let (r, c) = rows
        .iter()
        .enumerate()
        .find_map(|(r, row)| row.iter().position(|i| *i == at).map(|c| (r, c)))?;
    let row = &rows[r];
    let column = |row: &[PanelItem]| row.get(c.min(row.len().saturating_sub(1))).copied();
    match mv {
        Move::Left => row.get(c.saturating_sub(1)).copied(),
        Move::Right => row.get((c + 1).min(row.len() - 1)).copied(),
        Move::Home => row.first().copied(),
        Move::End => row.last().copied(),
        Move::Up => r.checked_sub(1).and_then(|p| column(&rows[p])),
        Move::Down => rows.get(r + 1).map_or(Some(at), |n| column(n)),
        Move::NextRow => rows.get(r + 1).and_then(|n| n.first().copied()),
        Move::PrevRow => r.checked_sub(1).and_then(|p| rows[p].first().copied()),
    }
}

pub(super) fn panel_heading(
    label: impl Into<SharedString>,
    trailing: Option<AnyElement>,
) -> impl IntoElement {
    let label = label.into();
    let id = SharedString::from(format!("panel-heading-{label}"));
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(theme::s_8())
        .min_h(theme::s_24())
        .child(
            div()
                .text_size(theme::fs_12())
                .font_weight(theme::FW_STRONG)
                .text_color(theme::text_muted())
                .child(crate::a11y::readable(id, label)),
        )
        .children(trailing)
}

const MAX_COMPUTER_HITS: usize = 1_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Scope {
    #[default]
    Here,
    Subfolders,
    Computer,
}

impl Scope {
    const ALL: [Self; 3] = [Self::Here, Self::Subfolders, Self::Computer];

    pub(crate) fn label(self) -> Cow<'static, str> {
        match self {
            Self::Here => t!("scope.here"),
            Self::Subfolders => t!("scope.subfolders"),
            Self::Computer => t!("scope.computer"),
        }
    }

    pub(crate) const fn icon(self) -> Icon {
        match self {
            Self::Here => Icon::Folder,
            Self::Subfolders => Icon::Subfolders,
            Self::Computer => Icon::Drive,
        }
    }
}

fn to_results(found: Found, generation: arke_core::service::Gen) -> SearchResults {
    let similar = found.similar.as_ref().map_or(0, Vec::len);
    let hits: Vec<Arc<SearchHit>> = found
        .exact
        .into_iter()
        .chain(found.similar.into_iter().flatten())
        .map(|hit| {
            let name = hit.path.file_name().map_or_else(
                || hit.path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            let kind = if hit.is_dir {
                EntryKind::Dir
            } else {
                EntryKind::File
            };
            let entry = Entry::new(
                name.as_str(),
                kind,
                hit.size,
                hit.modified,
                hit.attributes(),
            );
            #[cfg(target_os = "macos")]
            let entry = match hit.path.symlink_metadata() {
                Ok(meta) => entry.with_mac_permissions(&hit.path, &meta),
                Err(_) => entry,
            };
            Arc::new(SearchHit {
                rel: Arc::from(hit.path.to_string_lossy().as_ref()),
                entry,
                snippet: None,
            })
        })
        .collect();
    SearchResults {
        generation,
        root: PathBuf::new(),
        matched: u32::try_from(hits.len()).unwrap_or(u32::MAX),
        hits: Arc::new(hits),
        scanned: 0,
        errors: 0,
        searching: false,
        truncated: false,
        contents: false,
        read: 0,
        unread: 0,
        missing: 0,
        similar,
    }
}

#[derive(Default)]
pub(super) struct PcQuery {
    serial: u64,
    task: Option<gpui::Task<()>>,
    open: Option<OnScreen>,
    full: (bool, bool),
    best: iq::BestBy,
    tab_behind: bool,
    window_hidden: bool,
    watch: Option<gpui::Subscription>,
}

struct OnScreen {
    search: OpenSearch,
    _wake: gpui::Task<()>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    Typed,
    Changed,
}

impl PcQuery {
    fn cancel(&mut self) {
        self.serial += 1;
        self.task = None;
    }

    pub(super) fn close(&mut self) {
        self.cancel();
        self.open = None;
    }

    pub(super) fn leave_out(&self, gone: &[PathBuf]) {
        if let Some(open) = &self.open {
            open.search.leave_out(gone);
        }
    }

    fn should_ask(&self) -> bool {
        !self.tab_behind
            && !self.window_hidden
            && self.task.is_none()
            && self.open.as_ref().is_some_and(|open| open.search.due())
    }
}

impl Explorer {
    pub(crate) const fn scope(&self) -> Scope {
        match self.search.waiting {
            Some(scope) => scope,
            None => self.active_scope(),
        }
    }

    pub(crate) const fn active_scope(&self) -> Scope {
        if self.shows_shelf() {
            return Scope::Here;
        }
        match (self.search.mode, self.search.global) {
            (false, _) => Scope::Here,
            (true, false) => Scope::Subfolders,
            (true, true) => Scope::Computer,
        }
    }

    pub(crate) fn set_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if self.shows_shelf() {
            return;
        }
        let waited = self.search.waiting.take();
        if scope != Scope::Here && !self.search.mode && self.nothing_to_search() {
            self.search.waiting = Some(scope);
            if waited != Some(scope) {
                self.refresh_placeholders(&rust_i18n::locale(), cx);
                cx.notify();
            }
            return;
        }
        if waited.is_some() {
            self.refresh_placeholders(&rust_i18n::locale(), cx);
            cx.notify();
        }
        if scope == self.active_scope() {
            if scope == Scope::Subfolders && self.search.within.take().is_some() {
                self.search.root = None;
                self.refresh_placeholders(&rust_i18n::locale(), cx);
                self.update_search(cx);
                cx.notify();
            }
            return;
        }
        let global = scope == Scope::Computer;
        self.similar.close();
        if self.search.mode && global != self.search.global {
            self.search.service.stop();
            self.search.root = None;
            self.search.results = None;
            self.search.cursor = None;
            self.reset_search_pick();
            self.pc_query.close();
        }
        self.search.global = global;
        if scope == Scope::Here {
            self.set_search_mode(false, cx);
        } else if self.search.mode {
            self.refresh_placeholders(&rust_i18n::locale(), cx);
            self.update_search(cx);
        } else {
            self.set_search_mode(true, cx);
        }
        cx.notify();
    }

    pub(crate) fn search_in_folder(
        &mut self,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dir = arke_core::site::canonical(dir);
        let here = self.current_path() == Some(dir.as_path());
        self.search.within = (!here).then_some(dir);
        self.search.root = None;
        if self.active_scope() == Scope::Subfolders {
            self.refresh_placeholders(&rust_i18n::locale(), cx);
            self.update_search(cx);
        } else {
            self.set_scope(Scope::Subfolders, cx);
            self.refresh_placeholders(&rust_i18n::locale(), cx);
        }
        self.panel.cursor = PanelItem::Scope(Scope::Subfolders);
        self.focus_filter_input(window, cx);
    }

    pub(crate) fn search_in_name(&self) -> Option<String> {
        let dir = self.search.within.as_deref()?;
        Some(self.name_from_here(dir))
    }

    fn name_from_here(&self, dir: &Path) -> String {
        let below = self
            .display_path()
            .and_then(|here| dir.strip_prefix(here).ok())
            .filter(|rel| !rel.as_os_str().is_empty());
        below.map_or_else(
            || {
                if let Some(name) = self.place_name(dir) {
                    return name;
                }
                arke_core::path::shown_name(dir)
            },
            |rel| rel.display().to_string(),
        )
    }

    pub(crate) fn keep_filter_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.filter_input.read(cx).focus_handle(cx);
        if !focus.is_focused(window) {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub(super) fn bind_scope_actions<E: InteractiveElement>(el: E, cx: &mut Context<Self>) -> E {
        el.on_action(cx.listener(|this, _: &PanelEnter, window, cx| {
            this.enter_panel(window, cx);
        }))
        .on_action(cx.listener(|_, _: &BoxNext, _, cx| {
            cx.emit(ExplorerEvent::StepStop(true));
        }))
    }

    pub(super) fn enter_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shows_shelf() {
            return;
        }
        let at = PanelItem::Scope(self.scope());
        self.focus_panel(at, window, cx);
    }

    pub(crate) fn panel_rows(&self, cx: &App) -> Vec<Vec<PanelItem>> {
        let mut rows = vec![Scope::ALL.map(PanelItem::Scope).to_vec()];
        if self.scope() == Scope::Computer {
            let (service, rebuild) = index_control_state(cx);
            let controls: Vec<PanelItem> = [
                service.map(|_| PanelItem::IndexService),
                rebuild.then_some(PanelItem::IndexRebuild),
            ]
            .into_iter()
            .flatten()
            .collect();
            if !controls.is_empty() {
                rows.push(controls);
            }
        }
        let mut filters: Vec<PanelItem> = super::filters::FACETS.map(PanelItem::Filter).to_vec();
        if self.any_filter() {
            filters.push(PanelItem::ClearFilters);
        }
        rows.push(filters);
        rows.push(vec![PanelItem::Contents]);
        rows
    }

    pub(crate) fn panel_at(&self, rows: &[Vec<PanelItem>]) -> PanelItem {
        let at = self.panel.cursor;
        if rows.iter().any(|row| row.contains(&at)) {
            return at;
        }
        match at {
            PanelItem::ClearFilters => PanelItem::Filter(Facet::Date),
            _ => PanelItem::Scope(self.scope()),
        }
    }

    fn focus_panel(&mut self, at: PanelItem, window: &mut Window, cx: &mut Context<Self>) {
        self.panel.open_at(at);
        window.focus(&self.panel.focus, cx);
        cx.notify();
    }

    fn panel_to_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel.menu = None;
        self.keep_filter_focus(window, cx);
    }

    fn panel_move(&mut self, mv: Move, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(facet) = self.panel.menu {
            let count = self.menu_choices(facet).len().max(1);
            self.panel.menu_keys = true;
            match mv {
                Move::Up => {
                    self.panel.menu_cursor =
                        step_around(Some(self.panel.menu_cursor), count, false);
                }
                Move::Down => {
                    self.panel.menu_cursor = step_around(Some(self.panel.menu_cursor), count, true);
                }
                Move::Home => self.panel.menu_cursor = 0,
                Move::End => self.panel.menu_cursor = count - 1,
                Move::Left | Move::Right => {
                    let rows = self.panel_rows(cx);
                    if let Some(PanelItem::Filter(next)) = step(&rows, PanelItem::Filter(facet), mv)
                        && next != facet
                    {
                        self.panel.menu = None;
                        self.toggle_filter_menu(next, true, window, cx);
                    }
                }
                Move::NextRow | Move::PrevRow => {
                    self.panel.menu = None;
                    self.panel_move(mv, window, cx);
                    return;
                }
            }
            cx.notify();
            return;
        }
        match mv {
            Move::NextRow => {
                cx.emit(ExplorerEvent::StepStop(true));
                return;
            }
            Move::PrevRow => {
                self.panel_to_box(window, cx);
                return;
            }
            _ => {}
        }
        let rows = self.panel_rows(cx);
        let at = self.panel_at(&rows);
        let Some(next) = step(&rows, at, mv) else {
            self.panel_to_box(window, cx);
            return;
        };
        match (next, mv) {
            (PanelItem::Scope(scope), Move::Left | Move::Right | Move::Home | Move::End) => {
                self.panel.cursor = next;
                self.set_scope(scope, cx);
            }
            (PanelItem::Scope(_), _) => self.panel.cursor = PanelItem::Scope(self.scope()),
            _ => self.panel.cursor = next,
        }
        cx.notify();
    }

    fn panel_activate(&mut self, _: &PanelActivate, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(facet) = self.panel.menu {
            let ix = self.panel.menu_cursor;
            self.pick_menu_choice(facet, ix, window, cx);
            return;
        }
        let rows = self.panel_rows(cx);
        match self.panel_at(&rows) {
            PanelItem::Scope(scope) => self.set_scope(scope, cx),
            PanelItem::Filter(facet) => self.toggle_filter_menu(facet, true, window, cx),
            PanelItem::ClearFilters => {
                self.clear_filters(window, cx);
                self.panel.cursor = PanelItem::Filter(Facet::Type);
            }
            PanelItem::Contents => {
                if self.contents_usable() {
                    self.toggle_contents(window, cx);
                }
            }
            PanelItem::IndexService => {
                let (service, _) = index_control_state(cx);
                if let (Some(global), Some((installed, false))) =
                    (GlobalSearch::global(cx), service)
                {
                    global.update(cx, |g, cx| g.set_service(!installed, cx));
                }
            }
            PanelItem::IndexRebuild => {
                if let Some(global) = GlobalSearch::global(cx) {
                    global.read(cx).rebuild();
                }
            }
        }
        cx.notify();
    }

    fn panel_close(&mut self, _: &PanelClose, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.menu.take().is_some() {
            cx.notify();
            return;
        }
        self.panel.dismiss();
        self.keep_filter_focus(window, cx);
    }

    fn panel_clear(&mut self, _: &PanelClear, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.menu.is_none()
            && let PanelItem::Filter(facet) = self.panel.cursor
        {
            self.set_facet(facet, None, window, cx);
        }
    }

    fn panel_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = &event.keystroke;
        if keys.modifiers.control || keys.modifiers.alt || keys.modifiers.platform {
            return;
        }
        let Some(text) = keys.key_char.as_deref().filter(|c| !c.trim().is_empty()) else {
            return;
        };
        let typed = format!("{}{text}", self.filter_input.read(cx).text());
        let end = typed.len();
        self.filter_input.update(cx, |input, cx| {
            input.replace_text(typed.clone(), cx);
            input.select_range(end..end, cx);
        });
        self.query = arke_core::index_query::join_conditions(&self.filter_terms, &typed);
        self.panel.menu = None;
        self.panel.strip_open = false;
        self.on_query_changed(cx);
        self.keep_filter_focus(window, cx);
        cx.stop_propagation();
    }

    fn bind_panel_actions<E: InteractiveElement>(el: E, cx: &mut Context<Self>) -> E {
        let mover = |mv: Move| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.panel_move(mv, window, cx);
            }
        };
        let (up, down, left, right) = (
            mover(Move::Up),
            mover(Move::Down),
            mover(Move::Left),
            mover(Move::Right),
        );
        let (home, end, next, prev) = (
            mover(Move::Home),
            mover(Move::End),
            mover(Move::NextRow),
            mover(Move::PrevRow),
        );
        el.on_action(cx.listener(move |this, _: &PanelUp, w, cx| up(this, w, cx)))
            .on_action(cx.listener(move |this, _: &PanelDown, w, cx| down(this, w, cx)))
            .on_action(cx.listener(move |this, _: &PanelLeft, w, cx| left(this, w, cx)))
            .on_action(cx.listener(move |this, _: &PanelRight, w, cx| right(this, w, cx)))
            .on_action(cx.listener(move |this, _: &PanelHome, w, cx| home(this, w, cx)))
            .on_action(cx.listener(move |this, _: &PanelEnd, w, cx| end(this, w, cx)))
            .on_action(cx.listener(move |this, _: &PanelNext, w, cx| next(this, w, cx)))
            .on_action(cx.listener(move |this, _: &PanelPrev, w, cx| prev(this, w, cx)))
            .on_action(cx.listener(Self::panel_activate))
            .on_action(cx.listener(Self::panel_close))
            .on_action(cx.listener(Self::panel_clear))
            .on_key_down(cx.listener(Self::panel_key_down))
    }

    pub(crate) fn run_global(&mut self, cx: &mut Context<Self>) {
        self.query_pc(Ask::Typed, cx);
    }

    fn query_pc(&mut self, ask: Ask, cx: &mut Context<Self>) {
        let why = match ask {
            Ask::Typed => Fresh::Query,
            Ask::Changed => Fresh::Changed,
        };
        if self.search_tagged(why, cx) {
            return;
        }
        self.watch_global(cx);
        self.join_open_searches(cx);
        self.pc_query.cancel();
        let serial = self.pc_query.serial;
        let query = iq::without_content(&self.query).trim().to_string();
        let back = self
            .pc_query
            .open
            .as_ref()
            .map_or_default(|open| open.search.begin(&query, crate::platform::sys::clock()));
        if !back.is_empty() {
            self.search
                .gone
                .retain(|gone| !back.contains(&arke_core::path::key(gone)));
        }
        let similar = self.similar_opened()
            || (ask == Ask::Changed && self.search.results.as_ref().is_some_and(|r| r.similar > 0));
        let global = GlobalSearch::global(cx).filter(|_| !query.is_empty());
        let on = global.as_ref().is_some_and(|g| g.read(cx).enabled());
        let best = iq::BestBy::from(self.search.sort);
        let search = global.filter(|_| on).and_then(|g| {
            g.read(cx)
                .search(query, MAX_COMPUTER_HITS, similar, best, cx)
        });
        let Some(search) = search else {
            if ask == Ask::Typed || !on || cfg!(target_os = "macos") {
                self.search.results = None;
                self.search.cursor = None;
                self.reset_search_pick();
                cx.notify();
            }
            self.pc_results_listed();
            return;
        };
        self.pc_query.best = best;
        let generation = self.search.service.current_gen();
        self.pc_query.task = Some(cx.spawn(async move |this, cx| {
            let found = search.await;
            let full = |hits: usize| hits >= MAX_COMPUTER_HITS;
            let fullness = (
                full(found.exact.len()),
                full(found.similar.as_ref().map_or(0, Vec::len)),
            );

            let results = cx
                .background_executor()
                .spawn(async move { to_results(found, generation) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.pc_query.serial != serial {
                    return;
                }
                this.pc_query.task = None;
                if this.active_scope() != Scope::Computer {
                    return;
                }
                this.pc_query.full = fullness;
                if this.show_search_results(results, why) {
                    cx.notify();
                }
                this.pc_sorted(cx);
                this.ask_again_if_due(cx);
            });
        }));
    }

    fn join_open_searches(&mut self, cx: &mut Context<Self>) {
        if self.pc_query.open.is_some() {
            return;
        }
        let Some(global) = GlobalSearch::global(cx) else {
            return;
        };
        let (tx, rx) = flume::bounded::<()>(1);
        let search = global.read(cx).searches().open(move || {
            let _ = tx.try_send(());
        });
        search.leave_out(&self.search.gone);
        let wake = cx.spawn(async move |this, cx| {
            while rx.recv_async().await.is_ok() {
                if this.update(cx, Self::ask_again_if_due).is_err() {
                    return;
                }
            }
        });
        self.pc_query.open = Some(OnScreen {
            search,
            _wake: wake,
        });
    }

    fn ask_again_if_due(&mut self, cx: &mut Context<Self>) {
        if self.active_scope() == Scope::Computer && self.pc_query.should_ask() {
            self.query_pc(Ask::Changed, cx);
        }
    }

    pub(super) fn pc_sorted(&mut self, cx: &mut Context<Self>) {
        let best = iq::BestBy::from(self.search.sort);
        let some_left_out = self.pc_query.full.0 || self.pc_query.full.1;
        if self.pc_query.open.is_some()
            && self.pc_query.task.is_none()
            && best != self.pc_query.best
            && (some_left_out || best == iq::BestBy::Match)
        {
            self.query_pc(Ask::Changed, cx);
        } else {
            self.pc_results_listed();
        }
    }

    pub(super) fn pc_results_listed(&self) {
        let Some(open) = &self.pc_query.open else {
            return;
        };
        if self.pc_query.task.is_some() {
            return;
        }
        let results = self.search.results.as_ref();
        open.search.found(Listed {
            hits: results.map_or_default(|r| Arc::clone(&r.hits)),
            similar: self.similar_opened()
                || results.is_none_or(|r| r.similar > 0 || r.hits.is_empty()),
            full: self.pc_query.full,
            best: iq::BestBy::from(self.search.sort),
        });
    }

    pub(super) fn pc_similar_closed(&mut self, cx: &mut Context<Self>) {
        if self.pc_query.task.is_some() {
            self.query_pc(Ask::Changed, cx);
        } else {
            self.pc_results_listed();
        }
    }

    pub(crate) fn set_tab_behind(&mut self, behind: bool, cx: &mut Context<Self>) {
        self.pc_query.tab_behind = behind;
        self.ask_again_if_due(cx);
    }

    pub(super) fn set_window_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        self.pc_query.window_hidden = hidden;
        self.ask_again_if_due(cx);
    }

    #[cfg(test)]
    pub(crate) const fn pc_queries(&self) -> u64 {
        self.pc_query.serial
    }

    #[cfg(test)]
    pub(crate) fn pc_due(&self) -> bool {
        self.pc_query
            .open
            .as_ref()
            .is_some_and(|open| open.search.due())
    }

    #[cfg(test)]
    pub(crate) fn pc_settled(&self) -> bool {
        self.pc_query.open.is_some() && self.pc_query.task.is_none() && !self.pc_due()
    }

    fn watch_global(&mut self, cx: &mut Context<Self>) {
        if self.pc_query.watch.is_some() {
            return;
        }
        let Some(global) = GlobalSearch::global(cx) else {
            return;
        };
        self.pc_query.watch = Some(cx.observe(&global, |this: &mut Self, _, cx| {
            if this.active_scope() == Scope::Computer {
                cx.notify();
            }
        }));
    }

    fn computer_enabled(cx: &App) -> bool {
        GlobalSearch::global(cx).is_some_and(|g| g.read(cx).enabled())
    }

    pub(super) fn computer_info(&self, cx: &App) -> Vec<String> {
        let mut parts = Vec::new();
        if let Some(r) = &self.search.results {
            let exact = r.hits.len() - r.similar;
            parts.push(
                if exact >= MAX_COMPUTER_HITS || r.similar >= MAX_COMPUTER_HITS {
                    t!("scope.top_hits", count = format_count(MAX_COMPUTER_HITS)).into_owned()
                } else {
                    tn!("info.matched", r.hits.len()).into_owned()
                },
            );
        }
        if let Some(status) = index_status_text(cx) {
            parts.push(status);
        }
        if self
            .search
            .results
            .as_ref()
            .is_some_and(|r| !r.hits.is_empty())
            && index_incomplete(cx)
        {
            parts.push(t!("scope.results_incomplete").into_owned());
        }
        parts
    }

    pub(crate) fn shows_building_state(&self, cx: &App) -> bool {
        !self.searches_tags()
            && index_incomplete(cx)
            && self
                .search
                .results
                .as_ref()
                .is_none_or(|r| r.hits.is_empty() && !r.searching)
    }

    pub(super) fn computer_placeholder(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        #[cfg(target_os = "macos")]
        if !self.searches_tags() && GlobalSearch::needs_folders(cx) {
            return Some(Self::computer_off_state(cx));
        }
        if !Self::computer_enabled(cx) && !self.searches_tags() {
            return Some(Self::computer_off_state(cx));
        }
        if iq::has_content_term(&self.query) {
            return Some(self.no_match_state(
                t!("scope.contents_unavailable").into_owned(),
                Some(t!("scope.contents_unavailable_hint").into_owned()),
                cx,
            ));
        }
        if self.query.trim().is_empty() {
            return Some(Self::empty_state(
                svg()
                    .path(Icon::Drive.path())
                    .size(theme::icon_empty())
                    .text_color(theme::text_subtle())
                    .into_any_element(),
                t!("scope.computer_prompt").into_owned(),
                Some(t!("search.syntax").into_owned()),
            ));
        }
        if self.shows_building_state(cx) {
            return Some(Self::empty_state(
                svg()
                    .path(Icon::Drive.path())
                    .size(theme::icon_empty())
                    .text_color(theme::text_subtle())
                    .into_any_element(),
                index_status_text(cx).unwrap_or_default(),
                Some(t!("scope.building_hint").into_owned()),
            ));
        }
        None
    }

    fn computer_off_state(cx: &mut Context<Self>) -> AnyElement {
        #[cfg(target_os = "macos")]
        let choose = GlobalSearch::needs_folders(cx);
        #[cfg(not(target_os = "macos"))]
        let choose = false;
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(theme::s_8())
            .child(
                svg()
                    .path(Icon::Drive.path())
                    .size(theme::icon_empty())
                    .text_color(theme::text_subtle()),
            )
            .child(
                div()
                    .text_size(theme::fs_15())
                    .text_color(theme::text_muted())
                    .child(if choose {
                        "Choose folders to search".to_owned()
                    } else {
                        t!("scope.computer_off").to_string()
                    }),
            )
            .child(
                div()
                    .max_w(crate::theme::scaled_px(420.))
                    .text_center()
                    .text_size(theme::fs_12())
                    .text_color(theme::text_subtle())
                    .child(if choose {
                        "Index names and metadata locally. Change folders in Settings → Search."
                            .to_owned()
                    } else {
                        t!("search.index_enable_tip").to_string()
                    }),
            )
            .child(Self::own_press(
                crate::components::Button::new(
                    "scope-enable-index",
                    if choose {
                        "Choose folders…".to_owned()
                    } else {
                        t!("scope.enable").into_owned()
                    },
                )
                .variant(crate::components::ButtonVariant::Primary)
                .size(crate::components::ButtonSize::Regular)
                .into_div()
                .mt(theme::s_8())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    #[cfg(target_os = "macos")]
                    if choose {
                        GlobalSearch::choose_folders(cx);
                        return;
                    }
                    GlobalSearch::enable(cx);
                    this.run_global(cx);
                })),
                cx,
            ))
            .into_any_element()
    }

    pub(crate) fn widen_buttons(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.shows_shelf() {
            return None;
        }
        let targets: &[(Scope, &'static str, Cow<'static, str>)] = match self.scope() {
            Scope::Here => &[
                (
                    Scope::Subfolders,
                    "widen-subfolders",
                    t!("scope.widen_subfolders"),
                ),
                (
                    Scope::Computer,
                    "widen-computer",
                    t!("scope.widen_computer"),
                ),
            ],
            Scope::Subfolders => &[(
                Scope::Computer,
                "widen-computer",
                t!("scope.widen_computer"),
            )],
            Scope::Computer if iq::has_content_term(&self.query) => &[
                (
                    Scope::Subfolders,
                    "narrow-subfolders",
                    t!("scope.widen_subfolders"),
                ),
                (Scope::Here, "narrow-here", t!("scope.search_here")),
            ],
            Scope::Computer => return None,
        };
        let mut row = div().mt(theme::s_8()).flex().gap(theme::s_8());
        for (target, id, label) in targets {
            let target = *target;
            row = row.child(Self::own_press(
                crate::components::Button::new(*id, label.to_string())
                    .icon(target.icon())
                    .size(crate::components::ButtonSize::Regular)
                    .into_div()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.set_scope(target, cx);
                        this.keep_filter_focus(window, cx);
                    })),
                cx,
            ));
        }
        Some(row.into_any_element())
    }

    pub(super) fn scope_chip_label(&self) -> String {
        let scope = self.scope();
        let folder = match scope {
            Scope::Here => self.folder_label(),
            Scope::Subfolders => self.search_in_name(),
            Scope::Computer => None,
        };
        folder.unwrap_or_else(|| scope.label().to_string())
    }

    pub(crate) fn search_place(&self) -> Option<String> {
        let (scope, within) = if let Some(kept) = &self.search.kept {
            if kept.scope == Scope::Here || self.failed.is_some() {
                return None;
            }
            (kept.scope, kept.within.as_deref())
        } else if !self.search.mode || self.shows_shelf() || self.query.trim().is_empty() {
            return None;
        } else {
            (self.scope(), self.search.within.as_deref())
        };
        Some(match scope {
            Scope::Computer => Scope::Computer.label().into_owned(),
            Scope::Here | Scope::Subfolders => within.map_or_else(
                || self.folder_title().to_string(),
                |dir| self.name_from_here(dir),
            ),
        })
    }

    pub(crate) fn search_from_page(
        &mut self,
        scope: Scope,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_scope(scope, cx);
        self.write_query(text, None, true, window, cx);
        self.panel.strip_open = false;
    }

    pub(super) fn folder_label(&self) -> Option<String> {
        if self.shows_shelf() {
            return Some(t!("shelf.title").into_owned());
        }
        self.display_path().map(|path| self.path_label(path))
    }

    pub(crate) fn filter_placeholder(&self, locale: &str, short: bool, cx: &App) -> String {
        let name = if short {
            None
        } else if self.scope() == Scope::Subfolders {
            self.search_in_name().or_else(|| self.folder_label())
        } else {
            self.folder_label()
        };
        match (self.scope(), name) {
            (Scope::Here, None) => {
                return crate::commands::with_key_in(
                    t!("filter.placeholder", locale = locale),
                    "focus_filter",
                    locale,
                    cx,
                );
            }
            (Scope::Here, Some(folder)) => {
                return crate::commands::with_key_in(
                    t!("filter.placeholder_in", folder = folder, locale = locale),
                    "focus_filter",
                    locale,
                    cx,
                );
            }
            (Scope::Subfolders, None) => t!("filter.search_placeholder", locale = locale),
            (Scope::Subfolders, Some(name)) => {
                t!("filter.search_in_placeholder", name = name, locale = locale)
            }
            (Scope::Computer, _) => t!("filter.computer_placeholder", locale = locale),
        }
        .into_owned()
    }

    pub(super) fn render_scope_chip(
        &self,
        focused: bool,
        always: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let scope = self.scope();
        let here = scope == Scope::Here;
        if here && self.query.is_empty() && !always {
            return None;
        }
        Some(
            div()
                .id("scope-chip")
                .a11y_button(t!("scope.chip_tip"))
                .aria_description(scope.label().to_string())
                .h(theme::s_20())
                .px(theme::s_6())
                .flex()
                .flex_none()
                .items_center()
                .gap(theme::s_4())
                .rounded(theme::r_4())
                .cursor_pointer()
                .when(here, |d| {
                    d.text_color(theme::text_muted())
                        .hover(|s| s.bg(theme::wash_strong()))
                })
                .when(!here, |d| {
                    d.bg(theme::signal_wash())
                        .text_color(theme::text())
                        .hover(|s| s.bg(theme::wash_strong()))
                })
                .text_size(theme::fs_12())
                .child(
                    svg()
                        .path(scope.icon().path())
                        .size(theme::icon_sm())
                        .text_color(if here {
                            theme::text_subtle()
                        } else {
                            theme::signal()
                        }),
                )
                .when(!always, |d| d.child(self.scope_chip_label()))
                .when(always, |d| {
                    d.max_w(crate::theme::width_for_text(160.))
                        .child(div().min_w_0().truncate().child(self.scope_chip_label()))
                        .child(
                            svg()
                                .path(Icon::ChevronRight.path())
                                .size(theme::icon_sm())
                                .flex_none()
                                .with_transformation(gpui::Transformation::rotate(gpui::radians(
                                    std::f32::consts::FRAC_PI_2,
                                )))
                                .text_color(theme::text_subtle()),
                        )
                })
                .when(
                    !(focused && (self.query.is_empty() || self.panel.strip_open)),
                    |d| d.tooltip_below(t!("scope.chip_tip")),
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.panel.strip_open = !this.panel.strip_open;
                    this.panel.dismissed = false;
                    this.keep_filter_focus(window, cx);
                }))
                .into_any_element(),
        )
    }

    fn scope_segment(
        scope: Scope,
        on: bool,
        at: bool,
        key: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(match scope {
                Scope::Here => "scope-here",
                Scope::Subfolders => "scope-subfolders",
                Scope::Computer => "scope-computer",
            })
            .a11y_lazy(gpui::Role::RadioButton, || scope.label().to_string())
            .aria_toggled(crate::a11y::toggled(on))
            .when_some(key, gpui::StatefulInteractiveElement::aria_keyshortcuts)
            .when(at, gpui::StatefulInteractiveElement::aria_active_descendant)
            .flex_1()
            .min_w_0()
            .h(theme::h_ctl_md())
            .px(theme::s_8())
            .flex()
            .items_center()
            .justify_center()
            .gap(theme::s_6())
            .cursor_pointer()
            .text_size(theme::fs_12())
            .whitespace_nowrap()
            .map(|d| crate::components::segment(d, on, theme::text_muted()))
            .when(at, |d| {
                d.shadow(if on {
                    [theme::elev_thumb(), theme::focus_ring()].concat()
                } else {
                    theme::focus_ring()
                })
            })
            .child(
                svg()
                    .path(scope.icon().path())
                    .flex_none()
                    .size(theme::icon_sm())
                    .text_color(if on {
                        theme::signal()
                    } else {
                        theme::text_muted()
                    }),
            )
            .child(div().min_w_0().truncate().child(scope.label().to_string()))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.set_scope(scope, cx);
                this.panel.cursor = PanelItem::Scope(scope);
                if !this.panel.focus.is_focused(window) {
                    this.keep_filter_focus(window, cx);
                }
            }))
            .into_any_element()
    }

    fn scope_keys(cx: &App) -> [Option<String>; 3] {
        let overrides = crate::settings::SettingsStore::try_global(cx)
            .map_or_else(Default::default, |s| s.read(cx).settings.shortcuts.clone());
        ["focus_filter", "focus_search", "focus_computer_search"].map(|id| {
            crate::commands::find(id)
                .and_then(|command| crate::commands::shown_key(command, &overrides, cx))
        })
    }

    fn scope_keys_row(keys: [Option<String>; 3]) -> AnyElement {
        let cells = keys.into_iter().enumerate().map(|(ix, key)| {
            div().flex_1().min_w_0().flex().justify_center().children(
                key.map(|key| crate::components::Keycap::new(key).readable(("scope-key", ix))),
            )
        });
        div()
            .debug_selector(|| "scope-keys".to_owned())
            .flex()
            .gap(theme::s_2())
            .px(theme::s_2())
            .children(cells)
            .into_any_element()
    }

    pub(super) fn render_scope_strip(
        &self,
        box_width: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = self.scope();
        let keyboard = self.panel.focus.is_focused(window);
        let rows = self.panel_rows(cx);
        let cursor = (keyboard && self.panel.menu.is_none()).then(|| self.panel_at(&rows));
        let keys = Self::scope_keys(cx);
        let mut shortcuts = keys.clone().into_iter();
        let segments = Scope::ALL.map(|scope| {
            Self::scope_segment(
                scope,
                scope == current,
                cursor == Some(PanelItem::Scope(scope)),
                shortcuts.next().flatten(),
                cx,
            )
        });
        let hint = match current {
            Scope::Here => t!("scope.here_hint").to_string(),
            Scope::Subfolders => self.search_in_name().map_or_else(
                || t!("scope.subfolders_hint").to_string(),
                |name| t!("scope.search_in_hint", name = name).to_string(),
            ),
            Scope::Computer => {
                index_status_text(cx).unwrap_or_else(|| t!("scope.computer_off").into_owned())
            }
        };
        let status = div()
            .min_h(theme::s_24())
            .flex()
            .items_center()
            .gap(theme::s_8())
            .text_size(theme::fs_12())
            .text_color(theme::text_subtle())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(crate::a11y::readable("scope-hint", hint)),
            )
            .when(current == Scope::Computer, |d| {
                d.children(index_controls(cursor, cx))
            });
        let footer = div()
            .flex()
            .justify_end()
            .text_size(theme::fs_12())
            .text_color(theme::text_subtle())
            .child(crate::a11y::readable(
                "scope-keys-hint",
                if keyboard {
                    t!("scope.keys_hint").into_owned()
                } else {
                    t!("scope.open_hint").into_owned()
                },
            ));
        let panel = div()
            .id("search-panel")
            .key_context(PANEL_CONTEXT)
            .track_focus(&self.panel.focus)
            .a11y(gpui::Role::Group, t!("search.panel"))
            .relative()
            .w(panel_width(box_width))
            .p(theme::s_16())
            .flex()
            .flex_col()
            .gap(theme::s_16())
            .rounded(theme::r_12())
            .bg(theme::overlay())
            .shadow(theme::elev_3())
            .ui_font()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
            })
            .child(super::filters::panel_measure(&self.panel.geometry))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme::s_8())
                    .child(panel_heading(t!("scope.section"), None))
                    .child(
                        crate::components::Segmented::new()
                            .into_div()
                            .id("scope-group")
                            .debug_selector(|| "scope-group".to_owned())
                            .a11y(gpui::Role::RadioGroup, t!("scope.section"))
                            .children(segments),
                    )
                    .child(Self::scope_keys_row(keys))
                    .child(status),
            )
            .child(self.render_filter_section(cursor, cx))
            .child(footer)
            .children(self.render_filter_menu(keyboard, cx));
        let panel = Self::bind_panel_actions(panel, cx);
        float_under_box(
            box_width,
            crate::motion::appear(panel, "search-panel-appear", 0., -crate::motion::NUDGE),
        )
    }
}

impl crate::page_filter::FilterPage for Explorer {
    fn filter_target(&self) -> Option<crate::page_filter::FilterTarget> {
        Some(crate::page_filter::FilterTarget::Items)
    }

    fn search_scope(&self) -> (Icon, SharedString) {
        (self.scope().icon(), self.scope_chip_label().into())
    }

    fn search_placeholder(&self, cx: &App) -> SharedString {
        self.filter_placeholder(&rust_i18n::locale(), false, cx)
            .into()
    }

    fn search_box(&self) -> Option<gpui::Entity<crate::page_filter::SearchBox>> {
        None
    }
}

pub(super) fn panel_width(box_width: Pixels) -> Pixels {
    box_width.max(theme::search_panel_w())
}

fn float_under_box(box_width: Pixels, panel: AnyElement) -> AnyElement {
    div()
        .absolute()
        .top(theme::h_ctl() + theme::s_4())
        .left((box_width - panel_width(box_width)) / 2.)
        .child(
            deferred(
                anchored()
                    .anchor(gpui::Anchor::TopLeft)
                    .snap_to_window_with_margin(theme::s_8())
                    .child(panel),
            )
            .with_priority(2),
        )
        .into_any_element()
}

#[cfg(test)]
impl Explorer {
    pub(crate) fn search_walk_for_test(
        &self,
        window: &Window,
        cx: &App,
    ) -> (Option<PathBuf>, bool) {
        let focused = self
            .filter_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        (
            self.search.root.as_ref().map(|(root, _)| root.clone()),
            focused,
        )
    }

    pub(crate) const fn filter_menu_keys_for_test(&self) -> bool {
        self.panel.menu_keys
    }
}

fn index_incomplete(cx: &App) -> bool {
    GlobalSearch::global(cx).is_some_and(|g| {
        let g = g.read(cx);
        g.enabled() && g.status.count.is_none()
    })
}

fn index_status_text(cx: &App) -> Option<String> {
    let global = GlobalSearch::global(cx)?;
    let global = global.read(cx);
    if !global.enabled() {
        return None;
    }
    let status = global.status;
    let text = match (status.count, status.scanning) {
        (None, scanned) => t!(
            "search.index_building",
            count = format_count(scanned.unwrap_or(0))
        ),
        (Some(n), Some(_)) => t!("search.index_updating", count = format_count(n)),
        (Some(n), None) if status.live => t!("search.index_live", count = format_count(n)),
        (Some(n), None) => t!("search.index_ready", count = format_count(n)),
    };
    let mut text = text.into_owned();
    if status.waiting {
        text.push_str(&t!("search.index_waiting"));
    }
    if status.partial && status.scanning.is_none() {
        text.push_str(&t!("search.index_partial"));
    }
    let count: usize = global.net.iter().filter_map(|n| n.status.count).sum();
    if count > 0 {
        text.push_str(" · ");
        text.push_str(&tn!("search.index_network_total", count));
        let offline = global.net.iter().filter(|n| n.offline).count();
        if offline > 0 {
            text.push_str(&t!("search.index_network_offline", count = offline));
        }
    }
    Some(text)
}

fn index_control_state(cx: &App) -> (Option<(bool, bool)>, bool) {
    let Some(global) = GlobalSearch::global(cx) else {
        return (None, false);
    };
    let g = global.read(cx);
    if !g.enabled() {
        return (None, false);
    }
    let status = g.status;
    (
        g.service_installed
            .map(|installed| (installed, g.service_busy)),
        status.scanning.is_none() && status.count.is_some(),
    )
}

fn index_controls(cursor: Option<PanelItem>, cx: &mut Context<Explorer>) -> Vec<AnyElement> {
    let Some(global) = GlobalSearch::global(cx) else {
        return Vec::new();
    };
    let (service, rebuild) = index_control_state(cx);
    let status = global.read(cx).status;
    let from_config = crate::global_search::service_from_config();
    let mut out = Vec::new();
    if let Some((installed, busy)) = service {
        let tip = if busy {
            t!("search.service_busy")
        } else if !installed && from_config {
            t!("settings.service_from_config")
        } else if !installed {
            t!("search.service_install")
        } else if status.live {
            t!("search.service_live")
        } else if status.scanning.is_some() || status.count.is_none() {
            t!("search.service_building")
        } else {
            t!("search.service_offline")
        };
        let color = if installed && status.live {
            theme::signal()
        } else {
            theme::text_muted()
        };
        let global = global.clone();
        out.push(
            panel_icon_button(
                "scope-index-service",
                Icon::Bolt,
                color,
                tip,
                busy,
                cursor == Some(PanelItem::IndexService),
            )
            .on_click(move |_: &ClickEvent, _, cx| {
                if !busy {
                    global.update(cx, |g, cx| g.set_service(!installed, cx));
                }
            })
            .into_any_element(),
        );
    }
    if rebuild {
        let tip = if status.live {
            t!("search.index_rebuild_live")
        } else {
            t!("search.index_rebuild")
        };
        out.push(
            panel_icon_button(
                "scope-index-rebuild",
                Icon::Refresh,
                theme::text_muted(),
                tip,
                false,
                cursor == Some(PanelItem::IndexRebuild),
            )
            .on_click(move |_: &ClickEvent, _, cx| global.read(cx).rebuild())
            .into_any_element(),
        );
    }
    out
}

fn panel_icon_button(
    id: &'static str,
    icon: Icon,
    color: gpui::Rgba,
    tip: Cow<'static, str>,
    busy: bool,
    at: bool,
) -> gpui::Stateful<gpui::Div> {
    crate::components::IconButton::new(id, icon, tip.clone())
        .size(crate::components::IconButtonSize::Compact)
        .icon_color(color)
        .disabled(busy)
        .into_div()
        .when(at, |d| {
            d.aria_active_descendant().shadow(theme::focus_ring())
        })
        .tooltip_below(tip)
}

#[cfg(test)]
mod tests {
    use super::{Move, PanelItem, Scope, step};
    use arke_core::index_query::Facet;

    #[test]
    fn panel_moves_by_row_and_column_and_leaves_at_the_edges() {
        use PanelItem::{ClearFilters, Contents, Filter};
        let rows = vec![
            Scope::ALL.map(PanelItem::Scope).to_vec(),
            vec![
                Filter(Facet::Type),
                Filter(Facet::Size),
                Filter(Facet::Date),
                ClearFilters,
            ],
            vec![Contents],
        ];
        let here = PanelItem::Scope(Scope::Here);
        let computer = PanelItem::Scope(Scope::Computer);
        assert_eq!(
            step(&rows, here, Move::Right),
            Some(PanelItem::Scope(Scope::Subfolders))
        );
        assert_eq!(
            step(&rows, here, Move::Left),
            Some(here),
            "stops at the start"
        );
        assert_eq!(
            step(&rows, computer, Move::Right),
            Some(computer),
            "stops at the end"
        );
        assert_eq!(step(&rows, here, Move::End), Some(computer));
        assert_eq!(step(&rows, computer, Move::Down), Some(Filter(Facet::Date)));
        assert_eq!(step(&rows, ClearFilters, Move::Down), Some(Contents));
        assert_eq!(step(&rows, Contents, Move::Down), Some(Contents));
        assert_eq!(step(&rows, Contents, Move::Up), Some(Filter(Facet::Type)));
        assert_eq!(step(&rows, here, Move::Up), None);
        assert_eq!(step(&rows, Contents, Move::NextRow), None);
        assert_eq!(step(&rows, here, Move::PrevRow), None);
        assert_eq!(
            step(&rows, computer, Move::NextRow),
            Some(Filter(Facet::Type))
        );
        assert_eq!(
            step(&rows, Contents, Move::PrevRow),
            Some(Filter(Facet::Type))
        );
        assert_eq!(step(&rows[..1], ClearFilters, Move::Left), None);
    }
}
