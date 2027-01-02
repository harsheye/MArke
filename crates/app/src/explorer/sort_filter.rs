// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use std::path::Path;
use std::sync::Arc;

use arke_core::index_query::{Clock, Query};
use arke_core::pace::Pace;
use arke_core::service::resort;
use arke_core::{Entry, Gen, GroupKey, SortColumn, SortSpec};
use gpui::{Context, Entity, Focusable, ScrollStrategy, Window};

use super::filters::Filtered;
use super::{
    Explorer, FILTER_PACE, FocusComputerSearch, FocusFilter, FocusSearch, SelectNext,
    ToggleSearchMode, ViewMode, groups, scope,
};
use crate::settings::SettingsStore;
use crate::shell::Shell;
use crate::text_input::{InputEvent, TextInput};

static SIZE_SORT_PACE: Pace = Pace::new(1_000);

#[derive(Default)]
struct SortExtras {
    dir_sizes: Option<Arc<std::collections::HashMap<Arc<str>, u64>>>,
    pixels: Option<std::collections::HashMap<Arc<str>, u64>>,
    lengths: Option<std::collections::HashMap<Arc<str>, u64>>,
    bitrates: Option<std::collections::HashMap<Arc<str>, u64>>,
}

type SortRevs = (Option<u64>, Option<u32>, Option<u64>, Option<u64>);

fn sort_entries(entries: &[Entry], spec: SortSpec, extras: &SortExtras) -> Vec<Entry> {
    if extras.dir_sizes.is_none()
        && extras.pixels.is_none()
        && extras.lengths.is_none()
        && extras.bitrates.is_none()
    {
        return resort(entries, spec);
    }
    spec.sorted_with_extras(
        entries,
        extras.dir_sizes.as_deref(),
        extras.pixels.as_ref(),
        extras.lengths.as_ref(),
        extras.bitrates.as_ref(),
    )
}

pub(super) fn grouped_sort(
    sort: SortSpec,
    view_mode: ViewMode,
    grouping: groups::Grouping,
    shell: &dyn Shell,
) -> SortSpec {
    if !grouping.on
        || matches!(
            view_mode,
            ViewMode::Columns | ViewMode::Photos | ViewMode::List
        )
    {
        return sort;
    }
    sectioned_sort(sort, grouping, groups::day_buckets(shell))
}

pub(super) fn sectioned_sort(
    sort: SortSpec,
    grouping: groups::Grouping,
    days: groups::Today,
) -> SortSpec {
    let mut spec = sort;
    if grouping.folders_own {
        spec.mixed = false;
    } else if grouping.cuts_folders_up(&sort) {
        spec.mixed = false;
        spec.always_first = true;
    }
    if let Some(column) = grouping.by.filter(|c| *c != sort.column) {
        spec.group = Some(GroupKey {
            column,
            ascending: column.starts_ascending(),
            folders_own: grouping.folders_own,
            days,
        });
        return spec;
    }
    if sort.column == SortColumn::Name {
        spec.group = Some(GroupKey {
            column: SortColumn::Name,
            ascending: sort.ascending,
            folders_own: grouping.folders_own,
            days,
        });
        return spec;
    }
    if !grouping.folders_own {
        spec.sections = Some(days);
        if spec.date_sections().is_none() {
            spec.sections = None;
        }
    }
    spec
}

impl Explorer {
    pub(crate) fn set_sort(&mut self, sort: SortSpec, cx: &mut Context<Self>) {
        self.apply_sort(sort, cx);
        self.remember_folder_view(cx);
    }

    pub(crate) fn list_sort(&self) -> SortSpec {
        grouped_sort(
            self.sort,
            self.view_mode,
            self.group_choice(),
            self.services.shell.as_ref(),
        )
    }

    pub(super) fn apply_sort(&mut self, sort: SortSpec, cx: &mut Context<Self>) {
        self.sort = sort;
        self.tree_resort();
        self.levels_resort();
        self.ensure_sorted(cx);
        cx.notify();
    }

    pub(super) fn ensure_sorted(&mut self, cx: &mut Context<Self>) {
        self.ensure_sorted_inner(false, cx);
    }

    fn ensure_sorted_inner(&mut self, immediate: bool, cx: &mut Context<Self>) {
        let Some(model) = &self.model else { return };
        let want = self
            .sort
            .uses(SortColumn::Size)
            .then(|| self.folder_sizes.revision())
            .flatten();
        let sorted_by = |seen: Option<(Gen, u64, u64)>| {
            seen.filter(|o| (o.0, o.1) == (model.generation, model.version))
                .map(|o| o.2)
        };
        let have = sorted_by(self.resort.sizes);
        let want_type = self
            .sort
            .uses(SortColumn::Type)
            .then(arke_core::format::type_names_version);
        let want_pixels = self
            .sort
            .uses(SortColumn::Dimensions)
            .then(|| self.reads.sort_revision(model.generation, model.version))
            .flatten();
        let have_pixels = sorted_by(self.resort.pixels);
        let by_length = self.sort.uses(SortColumn::Length);
        let by_bitrate = self.sort.uses(SortColumn::Bitrate);
        let want_media = (by_length || by_bitrate)
            .then(|| self.reads.sort_revision(model.generation, model.version))
            .flatten();
        let have_media = sorted_by(self.resort.media);
        let list_sort = self.list_sort();
        let key = (
            model.generation,
            model.version,
            list_sort,
            want,
            want_type,
            want_pixels,
            want_media,
        );
        let only_sizes = model.sorted_by == list_sort;
        if (only_sizes
            && have == want
            && have_pixels == want_pixels
            && have_media == want_media
            && self.resort.type_names == want_type)
            || self.resort.inflight == Some(key)
        {
            return;
        }
        let listing_changed = self
            .resort
            .sizes
            .is_some_and(|o| (o.0, o.1) != (model.generation, model.version));
        if !immediate && only_sizes
            && self.sort.uses(SortColumn::Size)
            && !listing_changed
            && self.folder_sizes.computing()
        {
            if !cfg!(target_os = "macos") {
                return;
            }
            // Let a running sort finish. Its completion checks for newer sizes.
            if self.resort.inflight.is_some() {
                return;
            }
            if self.resort.size_refresh.is_none() {
                self.resort.size_refresh = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                    let _ = this.update(cx, |this, cx| {
                        this.ensure_sorted_inner(true, cx);
                        this.resort.size_refresh = None;
                    });
                }));
            }
            return;
        }
        let spec = list_sort;
        let extras = SortExtras {
            dir_sizes: want.map(|_| self.folder_sizes.snapshot()),
            pixels: want_pixels.map(|_| self.reads.pixel_counts()),
            lengths: want_media
                .filter(|_| by_length)
                .map(|_| self.reads.millis()),
            bitrates: want_media
                .filter(|_| by_bitrate)
                .map(|_| self.reads.bitrates()),
        };
        let revs = (want, want_type, want_pixels, want_media);
        let (generation, version) = (model.generation, model.version);
        let count = model.entries.len();
        if only_sizes && SIZE_SORT_PACE.fits(count) {
            let sorted = SIZE_SORT_PACE.time(count, || sort_entries(&model.entries, spec, &extras));
            self.apply_sorted(sorted, spec, revs, cx);
            return;
        }
        self.resort.inflight = Some(key);
        let entries = Arc::clone(&model.entries);
        self.resort.task = Some(cx.spawn(async move |this, cx| {
            let sorted = cx
                .background_executor()
                .spawn(async move { sort_entries(&entries, spec, &extras) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.resort.inflight = None;
                if let Some(model) = this.model.as_ref()
                    && model.generation == generation
                    && model.version == version
                    && this.list_sort() == spec
                {
                    this.apply_sorted(sorted, spec, revs, cx);
                    if !only_sizes && let Some(ix) = this.cursor {
                        this.scroll_to_index(ix, ScrollStrategy::Nearest);
                    }
                }
                this.ensure_sorted(cx);
            });
        }));
    }

    fn apply_sorted(
        &mut self,
        sorted: Vec<Entry>,
        spec: SortSpec,
        (sizes_rev, type_rev, pixels_rev, media_rev): SortRevs,
        cx: &mut Context<Self>,
    ) {
        let Some(model) = self.model.as_mut() else {
            return;
        };
        model.replace_sorted(Arc::new(sorted), spec);
        self.resort.type_names = type_rev;
        self.resort.sizes = sizes_rev.map(|rev| (model.generation, model.version, rev));
        self.resort.pixels = pixels_rev.map(|rev| (model.generation, model.version, rev));
        if pixels_rev.is_some() {
            self.reads.ordered(model.generation, model.version);
        }
        self.resort.media = media_rev.map(|rev| (model.generation, model.version, rev));
        if media_rev.is_some() {
            self.reads.ordered(model.generation, model.version);
        }
        self.ensure_filtered(cx);
        self.resolve_cursor();
        self.keep_arrival_in_view();
        cx.notify();
    }

    fn keep_arrival_in_view(&mut self) {
        let Some(name) = self.arrival_focus.clone() else {
            return;
        };
        let Some(model) = self.model.as_ref() else {
            return;
        };
        let settled = !self.sort.uses(SortColumn::Size)
            || (self.folder_sizes.of(&model.path)
                && !self.folder_sizes.computing()
                && self.folder_sizes.revision().is_some());
        if settled {
            self.arrival_focus = None;
        }
        if self.selection.cursor_name() != Some(&name) {
            self.arrival_focus = None;
            return;
        }
        if let Some(ix) = self.cursor {
            self.scroll_to_index(ix, ScrollStrategy::Center);
        }
    }


    pub(crate) fn view(&self) -> Option<Arc<Vec<Entry>>> {
        let model = self.model.as_ref()?;
        if let Some(f) = self.shown_filter() {
            return Some(Arc::clone(&f.entries));
        }
        if let Some(tree) = self.tree_view() {
            return Some(tree);
        }
        Some(Arc::clone(&model.entries))
    }

    pub(crate) fn nothing_to_search(&self) -> bool {
        Query::parse(&self.query, Clock::default()).is_empty()
    }

    pub(super) fn is_filtering(&self) -> bool {
        !self.search.mode && !self.query.trim().is_empty()
    }

    pub(super) fn ensure_filtered(&mut self, cx: &mut Context<Self>) {
        if !self.is_filtering() {
            self.filter.clear();
            return;
        }
        let (Some(model), Some(key)) = (&self.model, self.filter_key(cx)) else {
            return;
        };
        if self.filter.result.as_ref().is_some_and(|f| f.key == key)
            || self.filter.inflight.as_ref() == Some(&key)
        {
            return;
        }
        let entries = Arc::clone(&model.entries);
        let mut query = Query::parse(&self.query, crate::platform::sys::clock());
        let among = self.tagged_here(&mut query, cx);
        if query.content_needle().is_some() {
            self.start_content_filter(key, entries, query, among, cx);
            return;
        }
        self.filter.content = None;
        let similar = key.4;
        if FILTER_PACE.fits(entries.len()) {
            let found = FILTER_PACE.time(entries.len(), || {
                super::tagging::find(&entries, &query, among.as_ref(), similar)
            });
            self.filter.result = Some(Filtered::new(key, &query, found));
            self.filter.inflight = None;
            self.filter.task = None;
            self.drop_filtered_out();
            return;
        }
        self.filter.inflight = Some(key.clone());
        self.filter.task = Some(cx.spawn(async move |this, cx| {
            let (query, found) = cx
                .background_executor()
                .spawn(async move {
                    let found = FILTER_PACE.time(entries.len(), || {
                        super::tagging::find(&entries, &query, among.as_ref(), similar)
                    });
                    (query, found)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.filter.inflight = None;
                if this.is_filtering() && this.filter_key(cx).as_ref() == Some(&key) {
                    this.filter.result = Some(Filtered::new(key, &query, found));
                    this.drop_filtered_out();
                    this.resolve_cursor();
                    cx.notify();
                }
                this.ensure_filtered(cx);
            });
        }));
    }

    pub(super) fn drop_filtered_out(&mut self) {
        if !self.is_filtering() {
            return;
        }
        if let Some(view) = self.view() {
            self.selection.retain_visible(&view);
            self.press.on_release = None;
        }
    }

    pub(super) fn on_filter_event(
        &mut self,
        _: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Changed => {
                self.take_typed_conditions(cx);
                let query = self.box_query(cx);
                if query != self.query {
                    self.query = query;
                    self.panel.strip_open = false;
                    self.panel.menu = None;
                    self.on_query_changed(cx);
                }
            }
            InputEvent::Confirm => {
                if self.query.is_empty() && self.filter_input.read(cx).text().is_empty() {
                    self.enter_panel(window, cx);
                    return;
                }
                if self.similar_focused() {
                    self.toggle_similar(cx);
                    return;
                }
                let ix = if self.search.mode {
                    self.search.cursor
                } else {
                    self.cursor
                }
                .unwrap_or(0);
                if ix < self.list_len() {
                    let shortcut =
                        |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
                    if self
                        .path_at(ix)
                        .is_some_and(|(path, is_dir)| is_dir || shortcut(&path))
                    {
                        window.focus(&self.list_focus, cx);
                    }
                    self.open_index(ix, cx);
                }
            }
            InputEvent::Cancel => {
                if self.display.search_in_path && self.search_held() {
                    self.reset_filter(cx);
                    cx.notify();
                    return;
                }
                self.reset_filter(cx);
                window.focus(&self.list_focus, cx);
                cx.notify();
            }
        }
    }

    pub(super) fn on_query_changed(&mut self, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        if !self.search.mode
            && self.search.waiting.is_none()
            && (self.query.contains(' ') || self.query.starts_with("spotlight:"))
        {
            let parsed = arke_core::index_query::Query::parse(&self.query, Default::default());
            if self.query.starts_with("spotlight:")
                || parsed.location.is_some()
                || parsed.kind == Some(arke_core::index_query::Kind::Folder)
            {
                use crate::global_search::GlobalSearch;
                let indexed = GlobalSearch::global(cx).is_some_and(|g| g.read(cx).enabled())
                    && !GlobalSearch::needs_folders(cx);
                self.set_scope(
                    if indexed {
                        scope::Scope::Computer
                    } else {
                        scope::Scope::Subfolders
                    },
                    cx,
                );
                return;
            }
        }
        self.search.kept = None;
        if let Some(scope) = self.search.waiting
            && !self.nothing_to_search()
        {
            self.set_scope(scope, cx);
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
            return;
        }
        if self.search.mode {
            self.update_search(cx);
        } else {
            self.similar.unfocus();
            self.ensure_filtered(cx);
            self.resolve_cursor();
            self.scroll_to_top();
        }
        cx.notify();
    }

    pub(super) fn reset_filter(&mut self, cx: &mut Context<Self>) {
        let typed = !self.query.is_empty();
        if typed {
            self.filter_input
                .update(cx, |input, cx| input.set_text("", cx));
        }
        self.query.clear();
        self.filter_terms.clear();
        self.search.kept = None;
        if self.search.waiting.take().is_some() {
            self.search.within = None;
            self.refresh_placeholders(&rust_i18n::locale(), cx);
        }
        if self.shows_shelf() {
            if typed {
                self.update_search(cx);
            }
            return;
        }
        self.set_search_mode(false, cx);
        self.ensure_filtered(cx);
    }

    pub(super) fn refresh_placeholders(&mut self, locale: &str, cx: &mut Context<Self>) {
        let filter = self.filter_placeholder(locale, false, cx);
        self.reset_placeholder_fit();
        let path = t!("path.placeholder", locale = locale).to_string();
        self.filter_input
            .update(cx, |input, cx| input.set_placeholder(filter, cx));
        self.path_bar
            .input
            .update(cx, |input, cx| input.set_placeholder(path, cx));
    }

    pub(crate) fn focus_filter(
        &mut self,
        _: &FocusFilter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let in_box = self
            .filter_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        if in_box && self.scope() != scope::Scope::Here {
            self.set_scope(scope::Scope::Here, cx);
        }
        self.enter_search_box(in_box, window, cx);
    }

    pub(crate) fn scope_on_entering(&self, in_box: bool, cx: &gpui::App) -> Option<scope::Scope> {
        if in_box
            || self.scope() != scope::Scope::Here
            || !self.query.is_empty()
            || !self.filter_terms.is_empty()
        {
            return None;
        }
        let wanted = SettingsStore::try_global(cx)?
            .read(cx)
            .settings
            .search_default;
        (wanted != scope::Scope::Here).then_some(wanted)
    }

    pub(crate) fn enter_search_box(
        &mut self,
        in_box: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(wanted) = self.scope_on_entering(in_box, cx) {
            self.set_scope(wanted, cx);
        }
        self.focus_filter_input(window, cx);
    }

    pub(crate) fn focus_search(
        &mut self,
        _: &FocusSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_scope(scope::Scope::Subfolders, cx);
        self.focus_filter_input(window, cx);
    }

    pub(crate) fn focus_computer_search(
        &mut self,
        _: &FocusComputerSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_scope(scope::Scope::Computer, cx);
        self.focus_filter_input(window, cx);
    }

    pub(super) fn toggle_search_mode(
        &mut self,
        _: &ToggleSearchMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = if self.scope() == scope::Scope::Here {
            scope::Scope::Subfolders
        } else {
            scope::Scope::Here
        };
        self.set_scope(next, cx);
        self.focus_filter_input(window, cx);
    }

    pub(super) fn focus_filter_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel.dismissed = false;
        self.filter_input.update(cx, TextInput::select_all_text);
        let focus = self.filter_input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(super) fn filter_to_list(
        &mut self,
        _: &SelectNext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.list_focus, cx);
        if self.similar_focused() {
            cx.notify();
            return;
        }
        let ix = if self.search.mode {
            self.search.cursor
        } else {
            self.cursor
        }
        .unwrap_or(0);
        self.select_index(ix, cx);
    }
}
