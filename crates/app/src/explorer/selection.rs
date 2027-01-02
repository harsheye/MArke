// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use std::path::{Path, PathBuf};
use std::sync::Arc;

use arke_core::{Entry, NavKind, SearchHit, Selection};
use gpui::{App, Context, KeyDownEvent, MouseDownEvent, Pixels, ScrollStrategy, Window};

use super::enter::{EnterIn, as_folder, folder_shortcut_target, is_shortcut_file, opens_here};
use super::packed::say_copies_stay_copies;
use super::{
    AppEvent, Escape, Explorer, ExplorerEvent, GoUp, HoverPick, InvertSelection, Landing, Lines,
    MarqueeList as _, OpenInNewTab, OpenInSplit, OpenLocation, OpenSelected, PointList, SelectAll,
    ShowProperties, SpacePreview, Step, ToggleCursor, TypedList as _, ViewColumns, ViewDetails,
    ViewMode, preview, spawn_thread, stays_picked, typed_text,
};
use crate::press_guard::is_double_click;
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OnRelease {
    Narrow,
    Unselect,
}

pub(super) fn selection_modifiers(mut m: gpui::Modifiers) -> gpui::Modifiers {
    if cfg!(target_os = "macos") {
        m.control |= m.platform;
    }
    m
}

pub(crate) fn press_selection(
    selection: &mut Selection,
    list: &[Entry],
    ix: usize,
    m: gpui::Modifiers,
    click_count: usize,
) -> Option<OnRelease> {
    let in_selection = list.get(ix).is_some_and(|e| selection.contains(&e.name));
    if m.shift {
        selection.extend_to(list, ix, m.control);
    } else if m.control {
        if !in_selection {
            selection.toggle(list, ix);
        } else if !is_double_click(click_count) {
            return Some(OnRelease::Unselect);
        }
    } else if in_selection && selection.len() > 1 {
        return Some(OnRelease::Narrow);
    } else {
        selection.select_only(list, ix);
    }
    None
}

pub(crate) fn release_selection(
    selection: &mut Selection,
    list: &[Entry],
    ix: usize,
    then: OnRelease,
    clicks: usize,
) -> bool {
    match then {
        OnRelease::Narrow if clicks != 1 => return false,
        OnRelease::Narrow => selection.select_only(list, ix),
        OnRelease::Unselect => selection.toggle(list, ix),
    }
    true
}

impl Explorer {
    pub(super) fn entry_count(&self) -> usize {
        self.model.as_ref().map_or(0, |m| m.entries.len())
    }

    pub(super) fn list_len(&self) -> usize {
        if self.search.mode {
            self.search.results.as_ref().map_or(0, |r| r.hits.len())
        } else {
            self.view().map_or(0, |v| v.len())
        }
    }

    pub(super) const fn current_cursor(&self) -> Option<usize> {
        if self.search.mode {
            self.search.cursor
        } else {
            self.cursor
        }
    }

    pub(crate) fn select_index(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.renaming.is_some() {
            return;
        }
        let len = self.list_len();
        if len == 0 {
            return;
        }
        let ix = ix.min(len - 1);
        if self.search.mode {
            self.search_select_only(ix);
            let row = self.search_row_of(ix);
            self.search
                .scroll
                .scroll_to_item(row, ScrollStrategy::Nearest);
        } else if let Some(view) = self.view() {
            self.reveal_item(ix);
            self.similar.unfocus();
            self.selection.select_only(&view, ix);
            self.cursor = Some(ix);
            self.scroll_to_cursor = None;
            self.follow_current();
            self.scroll_to_index(ix, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    pub(super) fn extend_index(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.renaming.is_some() {
            return;
        }
        if self.search.mode {
            self.search_extend(ix, cx);
            return;
        }
        let Some(view) = self.view() else { return };
        if view.is_empty() {
            return;
        }
        let ix = ix.min(view.len() - 1);
        self.similar.unfocus();
        self.selection.extend_to(&view, ix, false);
        self.drop_hidden_selection();
        self.cursor = Some(ix);
        self.follow_current();
        self.scroll_to_index(ix, ScrollStrategy::Nearest);
        cx.notify();
    }

    pub(super) fn grid_active(&self) -> bool {
        self.view_mode == ViewMode::Icons && !self.search.mode
    }

    pub(super) fn scroll_to_index(&self, ix: usize, strategy: ScrollStrategy) {
        if self.photos_active() {
            self.photo_scroll_to_index(ix, strategy);
            return;
        }
        if self.flow_active() {
            self.flow_reveal(ix, strategy);
            return;
        }
        self.scroll.scroll_to_item(self.row_at(ix), strategy);
    }

    pub(super) fn row_at(&self, ix: usize) -> usize {
        if self.grid_active() {
            self.grid_groups()
                .map_or_else(|| ix / self.measured.grid_cols.max(1), |g| g.slot_of(ix))
        } else {
            self.display_row(ix)
        }
    }

    pub(crate) fn pick_view_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        if self.view_mode == mode {
            return;
        }
        self.view_cue.fire();
        self.set_view_mode(mode, cx);
        self.remember_folder_view(cx);
    }

    pub(super) fn set_view_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        if self.view_mode == mode {
            return;
        }
        if (mode == ViewMode::List) != (self.view_mode == ViewMode::List) {
            let handle = self.scroll.0.borrow().base_handle.clone();
            handle.set_offset(gpui::Point::default());
        }
        self.view_mode = mode;
        self.photos_view_changed(mode);
        self.rename_view_changed(cx);
        self.ensure_sorted(cx);
        self.icons.recenter |= mode == ViewMode::Icons;
        if mode != ViewMode::Details {
            self.tree_clear();
        }
        if mode != ViewMode::Columns {
            self.column_view.close();
        }
        if let Some(ix) = self.cursor {
            self.scroll_to_index(ix, ScrollStrategy::Center);
        } else {
            self.scroll_to_top();
        }
        cx.notify();
    }

    pub(super) fn scroll_to_top(&self) {
        if self.flow_active() {
            self.flow_reveal(0, ScrollStrategy::Top);
        } else {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }

    pub(super) fn view_details(&mut self, _: &ViewDetails, _: &mut Window, cx: &mut Context<Self>) {
        self.pick_view_mode(ViewMode::Details, cx);
    }

    pub(super) fn key_step(
        &mut self,
        step: Step,
        landing: Landing,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (landing, step) {
            (Landing::Select, Step::Left) => self.move_left(w, cx),
            (Landing::Select, Step::Right) => self.move_right(w, cx),
            (Landing::Select, _) => self.select_step(step, w, cx),
            (Landing::Extend, _) => self.extend_step(step, w, cx),
            (Landing::Cursor, _) => self.cursor_step(step, w, cx),
        }
    }

    fn move_left(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.video_seek_by(-preview::SEEK_STEP, cx)
            || (!self.side_by_side() && self.turn_pdf_page(preview::PageTurn::Prev, cx))
        {
            return;
        }
        if self.quick_look.open {
            self.select_index(self.target(Step::Left, w), cx);
            return;
        }
        if self.tree_left(cx) {
            return;
        }
        if self.side_by_side() {
            if !self.search_move(Step::Left, w, cx) {
                self.select_index(self.target(Step::Left, w), cx);
            }
        } else if self.columns_active() {
            self.go_up(&GoUp, w, cx);
        }
    }

    fn move_right(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.video_seek_by(preview::SEEK_STEP, cx)
            || (!self.side_by_side() && self.turn_pdf_page(preview::PageTurn::Next, cx))
        {
            return;
        }
        if self.quick_look.open {
            self.select_index(self.target(Step::Right, w), cx);
            return;
        }
        if self.tree_right(cx) {
            return;
        }
        if self.side_by_side() {
            if !self.search_move(Step::Right, w, cx) {
                self.select_index(self.target(Step::Right, w), cx);
            }
        } else if self.columns_active()
            && let Some(ix) = self.current_cursor()
            && self.path_at(ix).is_some_and(|(_, is_dir)| is_dir)
        {
            self.open_index(ix, cx);
        }
    }

    pub(super) fn view_columns(&mut self, _: &ViewColumns, _: &mut Window, cx: &mut Context<Self>) {
        self.pick_view_mode(ViewMode::Columns, cx);
    }

    fn list_chrome() -> Pixels {
        theme::h_bar() + theme::h_ctx() + theme::h_header() + theme::paper_gap() + theme::s_8()
    }

    pub(crate) fn row_height(&self) -> Pixels {
        super::row_height(self.display.density, self.pane.split)
    }

    pub(super) fn page_rows(&self, window: &Window) -> usize {
        let height: Pixels = window.viewport_size().height - Self::list_chrome();
        ((height / self.row_height()).floor() as usize).max(1)
    }

    pub(super) fn target(&self, step: Step, window: &Window) -> usize {
        let to = self.target_unchecked(step, window);
        if !self.sections.any_collapsed() || self.search.mode {
            return to;
        }
        let forward = matches!(
            step,
            Step::Next | Step::Right | Step::PageDown | Step::First
        );
        self.skip_collapsed(to, forward)
            .or_else(|| self.skip_collapsed(to, !forward))
            .unwrap_or_else(|| self.current_cursor().unwrap_or(0))
    }

    fn target_unchecked(&self, step: Step, window: &Window) -> usize {
        if self.photos_active()
            && let Some(to) = self.photo_target(step)
        {
            return to;
        }
        if self.flow_active()
            && !self.quick_look.open
            && let Some(to) = self.flow_target(step)
        {
            return to;
        }
        let cur = self.current_cursor();
        let (across, page) = if self.grid_active() {
            let rows =
                ((window.viewport_size().height - Self::list_chrome()) / self.tile().h).floor();
            (self.measured.grid_cols.max(1), (rows as usize).max(1))
        } else {
            (1, self.page_rows(window))
        };
        let lines = Lines {
            len: self.list_len(),
            across,
            page,
        };
        if self.grid_active()
            && let (Some(groups), Some(i)) = (self.grid_groups(), cur)
        {
            let rows = isize::try_from(page).unwrap_or(1);
            match step {
                Step::Prev => return groups.step(i, -1),
                Step::Next => return groups.step(i, 1),
                Step::PageUp => return groups.step(i, -rows),
                Step::PageDown => return groups.step(i, rows),
                _ => {}
            }
        }
        lines.target(cur, step)
    }

    fn select_step(&mut self, step: Step, w: &Window, cx: &mut Context<Self>) {
        let turn = match step {
            Step::PageUp => Some(preview::PageTurn::Prev),
            Step::PageDown => Some(preview::PageTurn::Next),
            Step::First => Some(preview::PageTurn::First),
            Step::Last => Some(preview::PageTurn::Last),
            Step::Prev | Step::Next | Step::Left | Step::Right => None,
        };
        if turn.is_some_and(|turn| self.turn_pdf_page(turn, cx)) || self.search_move(step, w, cx) {
            return;
        }
        self.select_index(self.target(self.vertical_step(step), w), cx);
    }

    fn vertical_step(&self, step: Step) -> Step {
        let one_by_one = self.quick_look.open && (self.grid_active() || self.photos_active());
        match step {
            Step::Prev if one_by_one => Step::Left,
            Step::Next if one_by_one => Step::Right,
            other => other,
        }
    }

    fn extend_step(&mut self, step: Step, w: &Window, cx: &mut Context<Self>) {
        let arrow = match step {
            Step::Left | Step::Right if !self.side_by_side() => return,
            Step::Prev | Step::Next | Step::Left | Step::Right => true,
            Step::PageUp | Step::PageDown | Step::First | Step::Last => false,
        };
        if arrow && self.search_extend_move(step, w, cx) {
            return;
        }
        self.extend_index(self.target(step, w), cx);
    }

    pub(super) fn side_by_side(&self) -> bool {
        self.grid_active() || self.photos_active() || self.flow_active()
    }

    fn cursor_step(&mut self, step: Step, w: &Window, cx: &mut Context<Self>) {
        let step = self.vertical_step(step);
        if matches!(step, Step::Left | Step::Right) && !self.side_by_side() {
            return;
        }
        if self.search_cursor_move(step, w, cx) {
            return;
        }
        self.move_cursor_to(self.target(step, w), cx);
    }

    pub(super) fn move_cursor_to(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.renaming.is_some() {
            return;
        }
        let len = self.list_len();
        if len == 0 {
            return;
        }
        let ix = ix.min(len - 1);
        if self.search.mode {
            self.search_move_cursor(ix);
            let row = self.search_row_of(ix);
            self.search
                .scroll
                .scroll_to_item(row, ScrollStrategy::Nearest);
        } else if let Some(view) = self.view() {
            self.reveal_item(ix);
            self.similar.unfocus();
            self.drop_level_pick();
            self.selection.move_cursor(&view, ix);
            self.cursor = Some(ix);
            self.scroll_to_cursor = None;
            self.follow_current();
            self.scroll_to_index(ix, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    pub(super) fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        if self.quick_look.open {
            if self
                .preview
                .update(cx, super::preview::PreviewPane::select_all_text)
            {
                return;
            }
        } else {
            self.preview
                .update(cx, |preview, cx| preview.drop_pane_selection(cx));
        }
        if self.search.mode {
            self.search_select_all();
            cx.notify();
            return;
        }
        if let Some(view) = self.view() {
            self.selection.select_all(&view);
            self.drop_hidden_selection();
            cx.notify();
        }
    }

    pub(super) fn invert_selection(
        &mut self,
        _: &InvertSelection,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.search.mode {
            if let Some(keys) = self.search_keys() {
                self.search_pick.picked = true;
                self.search_pick.selection.invert(&keys);
                cx.notify();
            }
            return;
        }
        if let Some(view) = self.view() {
            self.selection.invert(&view);
            self.drop_hidden_selection();
            cx.notify();
        }
    }

    pub(super) fn toggle_cursor(
        &mut self,
        _: &ToggleCursor,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.stick_selected(cx) {
            return;
        }
        if self.search.mode {
            self.search_toggle_cursor();
            cx.notify();
        } else if let (Some(ix), Some(view)) = (self.cursor, self.view()) {
            self.selection.toggle(&view, ix);
            cx.notify();
        }
    }

    pub(super) fn space_preview_action(
        &mut self,
        _: &SpacePreview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let elsewhere = !self.list_focus.is_focused(window)
            || self.confirm_dialog.is_open()
            || self.similar_focused()
            || self.typing.under_way();
        if elsewhere {
            cx.propagate();
            return;
        }
        self.press.rename_wait = None;
        if window.key_event_is_held() || self.stick_selected(cx) {
            return;
        }
        self.space_preview(cx);
    }

    pub(super) fn escape(&mut self, _: &Escape, _: &mut Window, cx: &mut Context<Self>) {
        if self.close_view_options(cx) || self.escape_sort_options(cx) || self.close_photo_jump(cx)
        {
            return;
        }
        if self.stop_sticking(cx) {
            return;
        }
        if self.video_leave_fullscreen(cx) {
            return;
        }
        if self.quick_look.open {
            self.toggle_quick_look(cx);
            return;
        }
        if self.query.is_empty() && self.shows_shelf() {
            self.search_check_all(false);
        } else if !self.query.is_empty() || self.search.mode {
            self.reset_filter(cx);
            self.resolve_cursor();
        } else {
            self.selection.clear();
            self.drop_level_pick();
        }
        cx.notify();
    }

    pub(super) fn open_selected(
        &mut self,
        _: &OpenSelected,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.similar_focused() {
            self.toggle_similar(cx);
            return;
        }
        if self.search.mode || self.selection.len() > 1 {
            let targets = self.menu_targets();
            let files: Vec<PathBuf> = targets
                .into_iter()
                .filter(|(_, is_dir)| !is_dir)
                .map(|(path, _)| path)
                .collect();
            if files.len() > 1 {
                self.open_files(files, cx);
                return;
            }
        }
        let picked = self
            .level_pick_item()
            .filter(|(path, _)| self.current_path() != Some(path.as_path()));
        if let Some(target) = picked {
            self.open_targets(&[target], cx);
        } else if let Some(ix) = self.current_cursor() {
            self.open_index(ix, cx);
        }
    }

    pub(super) fn open_in_new_tab(
        &mut self,
        _: &OpenInNewTab,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let targets = self.menu_targets();
        if Self::open_folders_in_tabs(&targets, cx) {
            return;
        }
        if let Some((path, true)) = self.command_item() {
            cx.emit(ExplorerEvent::OpenInNewTab {
                path,
                activate: true,
            });
            return;
        }
        let files: Vec<PathBuf> = targets.into_iter().map(|(path, _)| path).collect();
        self.open_archives_in(&files, EnterIn::Tab { activate: true });
    }

    pub(super) fn open_folders_in_tabs(
        targets: &[(PathBuf, bool)],
        cx: &mut Context<Self>,
    ) -> bool {
        let folders: Vec<(PathBuf, Vec<Arc<str>>)> = targets
            .iter()
            .filter(|(_, is_dir)| *is_dir)
            .map(|(path, _)| (path.clone(), Vec::new()))
            .take(super::search_select::MAX_LOCATION_TABS)
            .collect();
        let several = folders.len() > 1;
        if several {
            cx.emit(ExplorerEvent::OpenLocations { folders });
        }
        several
    }

    pub(super) fn open_in_split(
        &mut self,
        _: &OpenInSplit,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.command_item() {
            Some((path, true)) => cx.emit(ExplorerEvent::OpenInSplit { path }),
            Some((path, false)) => self.open_archives_in(&[path], EnterIn::Split),
            None => {}
        }
    }

    fn command_item(&self) -> Option<(PathBuf, bool)> {
        self.level_pick_item()
            .or_else(|| self.path_at(self.current_cursor()?))
    }

    pub(super) fn show_properties(
        &mut self,
        _: &ShowProperties,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut targets = self.menu_targets();
        if targets.is_empty()
            && let Some(path) = self.current_path()
        {
            targets.push((path.to_path_buf(), true));
        }
        self.open_properties(targets, cx);
    }

    pub(super) fn open_location(
        &mut self,
        _: &OpenLocation,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ix) = self.search.cursor {
            self.open_hit_location(ix, cx);
        }
    }

    pub(super) fn search_hit(&self, ix: Option<usize>) -> Option<Arc<SearchHit>> {
        let results = self.search.results.as_ref()?;
        results.hits.get(ix?).cloned()
    }

    pub(super) fn path_at(&self, ix: usize) -> Option<(PathBuf, bool)> {
        if self.search.mode {
            let results = self.search.results.as_ref()?;
            let hit = results.hits.get(ix)?;
            Some((results.root.join(&*hit.rel), hit.entry.is_dir_like()))
        } else {
            let model = self.model.as_ref()?;
            let view = self.view()?;
            let entry = view.get(ix)?;
            Some((model.path.join(&*entry.name), entry.is_dir_like()))
        }
    }

    fn locked_row(&self, ix: usize) -> bool {
        if self.search.mode {
            self.search_hit(Some(ix)).is_some_and(|h| h.entry.denied)
        } else {
            self.view()
                .is_some_and(|v| v.get(ix).is_some_and(|e| e.denied))
        }
    }

    pub(super) fn open_index(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.locked_row(ix) {
            return;
        }
        let Some((path, is_dir)) = self.path_at(ix) else {
            return;
        };
        if self.hold_open_for_rename(&path, is_dir) {
            return;
        }
        if is_dir {
            self.navigate(path, NavKind::New, cx);
        } else if cfg!(target_family = "wasm")
            && !arke_core::archive_path::in_archive(&path)
            && path
                .file_name()
                .and_then(|name| arke_core::archive::archive_kind(&name.to_string_lossy()))
                .is_none()
        {
            if !self.quick_look.open {
                self.toggle_quick_look(cx);
            }
        } else {
            self.open_file(path, cx);
        }
    }

    pub(super) fn open_file(&self, path: PathBuf, cx: &mut App) {
        self.open_file_sorted(path, Some(self.sort), cx);
    }

    pub(crate) fn open_file_elsewhere(&self, path: PathBuf, cx: &mut App) {
        self.open_file_sorted(path, None, cx);
    }

    fn open_file_sorted(&self, path: PathBuf, sort: Option<arke_core::SortSpec>, cx: &mut App) {
        if arke_core::archive_path::in_archive(&path) {
            self.open_packed(vec![path], cx);
            return;
        }
        crate::search_history::SearchHistory::record(&path, false, cx);
        let shell = Arc::clone(&self.services.shell);
        let tx = self.events_tx.clone();
        let archive = as_folder(&path);
        spawn_thread("shell-open", move || {
            if let Some(folder) = archive
                && opens_here(&*shell, &path)
            {
                let _ = tx.send(AppEvent::OpenFolder(folder));
                return;
            }
            if let Some(target) = folder_shortcut_target(&*shell, &path) {
                let _ = tx.send(AppEvent::OpenFolder(target));
                return;
            }
            let started = std::time::Instant::now();
            let arke = shell.opens_with_arke(&path);
            let checked = started.elapsed();
            if checked.as_millis() >= 100 {
                log::info!("open {}: program checked in {checked:?}", path.display());
            }
            if arke {
                log::info!("{} opens with Arke: not handed to Windows", path.display());
                let error = crate::shell::ShellError::OpensWithArke;
                let _ = tx.send(AppEvent::OpenFailed { path, error });
                return;
            }
            match shell.open(&path, sort) {
                Ok(()) => say_copies_stay_copies(&path, &tx),
                Err(error) => {
                    let _ = tx.send(AppEvent::OpenFailed { path, error });
                }
            }
        });
    }

    pub(crate) fn ask_shell(
        &self,
        name: &str,
        task: impl FnOnce(&dyn crate::shell::Shell) -> Result<(), String> + Send + 'static,
    ) {
        let shell = Arc::clone(&self.services.shell);
        let tx = self.events_tx.clone();
        spawn_thread(name, move || {
            if let Err(error) = task(&*shell) {
                let _ = tx.send(AppEvent::Notice(Err(error)));
            }
        });
    }

    pub(crate) fn open_files(&self, mut paths: Vec<PathBuf>, cx: &mut App) {
        if paths.len() < 2 {
            if let Some(path) = paths.pop() {
                self.open_file(path, cx);
            }
            return;
        }
        let (packed, paths): (Vec<_>, Vec<_>) = paths
            .into_iter()
            .partition(|path| arke_core::archive_path::in_archive(path));
        self.open_packed(packed, cx);
        let (shortcuts, files): (Vec<_>, Vec<_>) =
            paths.into_iter().partition(|p| is_shortcut_file(p));
        for path in shortcuts {
            self.open_file(path, cx);
        }
        if files.len() < 2 {
            for path in files {
                self.open_file(path, cx);
            }
            return;
        }
        for path in &files {
            crate::search_history::SearchHistory::record(path, false, cx);
        }
        let shell = Arc::clone(&self.services.shell);
        let tx = self.events_tx.clone();
        let sort = self.sort;
        spawn_thread("shell-open", move || {
            let (folders, files): (Vec<PathBuf>, Vec<PathBuf>) = files
                .into_iter()
                .partition(|p| as_folder(p).is_some() && opens_here(&*shell, p));
            if !folders.is_empty() {
                let folders = folders.iter().filter_map(|p| as_folder(p)).collect();
                let how = EnterIn::Tab { activate: true };
                let _ = tx.send(AppEvent::EnterArchives { folders, how });
            }
            let (ours, files): (Vec<_>, Vec<_>) =
                files.into_iter().partition(|p| shell.opens_with_arke(p));
            for path in ours {
                let error = crate::shell::ShellError::OpensWithArke;
                let _ = tx.send(AppEvent::OpenFailed { path, error });
            }
            if files.is_empty() {
                return;
            }
            let failed = shell.open_many(&files, Some(sort));
            for path in &files {
                if failed.iter().all(|(not, _)| not != path) {
                    say_copies_stay_copies(path, &tx);
                }
            }
            for (path, error) in failed {
                let _ = tx.send(AppEvent::OpenFailed { path, error });
            }
        });
    }

    pub(super) fn on_row_mouse_down(
        &mut self,
        ix: usize,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.locked_row(ix) {
            self.press.name = None;
            self.press.rename = None;
            self.press.row = true;
            return;
        }
        if self.stick_press(ix, is_double_click(event.click_count), window, cx) {
            self.press.row = true;
            return;
        }
        let list_was_focused = self.list_focus.is_focused(window);
        let on_name = self.press.name.take() == Some(ix);
        let on_location = self.take_location_press(ix);
        let marquee_base = self.blank_press_base(ix, on_name, event, window, cx);
        self.press.after_marquee = false;
        window.focus(&self.list_focus, cx);
        self.press.row = true;
        self.press.hover_pick.clear();
        let m = selection_modifiers(event.modifiers);
        self.press.rename_wait = None;
        self.press.rename = None;
        let alt_props_opened = std::mem::take(&mut self.press.alt_props_opened);
        if !cfg!(target_os = "macos")
            && on_name
            && list_was_focused
            && event.click_count == 1
            && !event.first_mouse
            && !(m.control || m.shift || m.alt || m.platform)
            && self.renaming.is_none()
            && !crate::prefs::single_click()
            && let Some(name) = self.hover_key(ix)
            && self.is_only_selected(&name)
        {
            self.press.rename = Some(name);
        }
        if self.search.mode {
            self.search_press(ix, m, event.click_count);
        } else if let Some(view) = self.view() {
            self.similar.unfocus();
            self.press.on_release =
                press_selection(&mut self.selection, &view, ix, m, event.click_count)
                    .map(|what| (ix, what));
            if m.shift {
                self.drop_hidden_selection();
            }
            self.cursor = Some(ix);
            self.scroll_to_cursor = None;
        }
        #[cfg(target_os = "macos")]
        let double = {
            let now = std::time::Instant::now();
            let previous = self.press.mac_click.take();
            let path = self.path_at(ix).map(|(path, _)| path);
            let same = previous.as_ref().is_some_and(|(old, time)| {
                path.as_ref() == Some(old)
                    && now.duration_since(*time)
                        <= crate::platform::macos::access::double_click_interval()
            });
            if !same && !m.shift && !m.control && !m.platform && !m.alt {
                self.press.mac_click = path.map(|p| (p, now));
            }
            same || (event.click_count == 2 && previous.is_none() && !m.platform)
        };
        #[cfg(not(target_os = "macos"))]
        let double = is_double_click(event.click_count);
        if double && !m.control && !m.shift && !crate::prefs::single_click() {
            if m.alt {
                if !alt_props_opened {
                    self.open_properties(self.menu_targets(), cx);
                }
            } else if on_location {
                self.open_hit_location(ix, cx);
            } else {
                self.open_index(ix, cx);
            }
        }
        if is_double_click(event.click_count) && m.control {
            self.open_row_in_tab(ix, m.shift, cx);
        }
        if let Some(base) = marquee_base {
            self.start_marquee(event.position, base, m.control, Some(ix));
        }
        cx.notify();
    }

    pub(super) fn on_row_released(
        &mut self,
        ix: usize,
        event: &gpui::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self.press.rename.take() else {
            return;
        };
        if event.click_count() != 1 || self.hover_key(ix).is_none_or(|n| n != name) {
            return;
        }
        let wait = crate::platform::sys::double_click_time();
        self.press.rename_wait = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.press.rename_wait = None;
                if this.renaming.is_none()
                    && this.list_focus.is_focused(window)
                    && this.is_only_selected(&name)
                {
                    this.start_rename(name, window, cx);
                }
            });
        }));
    }

    fn is_only_selected(&self, name: &str) -> bool {
        let selection = if self.search.mode {
            if !self.search_pick.picked {
                return false;
            }
            &self.search_pick.selection
        } else {
            &self.selection
        };
        selection.len() == 1 && selection.contains(name)
    }

    pub(super) const fn on_name_pressed(&mut self, ix: usize) {
        self.press.name = Some(ix);
    }

    pub(super) fn on_row_click(
        &mut self,
        ix: usize,
        event: &gpui::ClickEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = selection_modifiers(event.modifiers());
        if self.locked_row(ix) {
            return true;
        }
        let previous = self.press.last_open.take();
        if crate::prefs::single_click()
            && m.alt
            && !m.control
            && !m.shift
            && self.renaming.is_none()
        {
            if !is_double_click(event.click_count()) {
                self.press.on_release = None;
                self.press.alt_props_opened = true;
                self.open_properties(self.menu_targets(), cx);
            }
            return true;
        }
        if !crate::prefs::single_click() || m.control || m.shift || m.alt || self.renaming.is_some()
        {
            return false;
        }
        self.press.on_release = None;
        let here = (
            self.path_at(ix).map(|(path, _)| path),
            self.current_path().map(Path::to_path_buf),
        );
        if event.click_count() > 1
            && let (Some(item), folder) = &here
            && previous.as_ref() == Some(&(item.clone(), folder.clone()))
        {
            self.press.last_open = previous;
            return true;
        }
        if self.take_location_click(ix) {
            self.open_hit_location(ix, cx);
        } else {
            self.open_index(ix, cx);
        }
        self.press.last_open = here.0.map(|item| (item, here.1));
        true
    }

    pub(super) fn release_selection(&mut self, ix: usize, clicks: usize) -> bool {
        let Some((_, what)) = self.press.on_release.filter(|(on, _)| *on == ix) else {
            return false;
        };
        let changed = if self.search.mode {
            self.search_release(ix, what, clicks)
        } else {
            self.view()
                .is_none_or(|view| release_selection(&mut self.selection, &view, ix, what, clicks))
        };
        if changed {
            self.press.on_release = None;
        }
        changed
    }

    pub(super) fn on_row_middle_down(&mut self, ix: usize, activate: bool, cx: &mut Context<Self>) {
        self.open_row_in_tab(ix, activate, cx);
    }

    fn open_row_in_tab(&self, ix: usize, activate: bool, cx: &mut Context<Self>) {
        if self.locked_row(ix) {
            return;
        }
        match self.path_at(ix) {
            Some((path, true)) => cx.emit(ExplorerEvent::OpenInNewTab { path, activate }),
            Some((path, false)) => self.open_archives_in(&[path], EnterIn::Tab { activate }),
            None => {}
        }
    }

    pub(super) fn on_list_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.list_focus.is_focused(window) {
            return;
        }
        self.press.rename_wait = None;
        if self.confirm_dialog.is_open() {
            return;
        }
        let Some(text) = typed_text(event) else {
            return;
        };
        if (text.eq_ignore_ascii_case("k") && self.video_toggle_play(cx))
            || (text.eq_ignore_ascii_case("f") && self.video_toggle_fullscreen(cx))
        {
            cx.stop_propagation();
            return;
        }
        if text == " " && self.similar_focused() {
            self.toggle_similar(cx);
            cx.stop_propagation();
            return;
        }
        self.key_typed(text, event.is_held, cx);
    }
}

impl PointList for Explorer {
    fn hover_pick(&mut self) -> &mut HoverPick {
        &mut self.press.hover_pick
    }

    fn hover_key(&self, ix: usize) -> Option<Arc<str>> {
        if self.search.mode {
            return self.search_hit(Some(ix)).map(|hit| Arc::clone(&hit.rel));
        }
        self.view()
            .and_then(|v| v.get(ix).map(|e| Arc::clone(&e.name)))
    }

    fn may_point(&self, _: &App) -> bool {
        self.renaming.is_none() && self.marquee.is_none() && self.context_menu.open.is_none()
    }

    fn pick_hovered(&mut self, ix: usize, key: &str, cx: &mut Context<Self>) {
        if self.hover_key(ix).is_none_or(|now| &*now != key) {
            return;
        }
        if self.search.mode {
            let at_cursor = self.search.cursor == Some(ix);
            if self.search_pick.picked && stays_picked(&self.search_pick.selection, key, at_cursor)
            {
                return;
            }
            self.search_select_only(ix);
        } else {
            let Some(view) = self.view() else { return };
            if stays_picked(&self.selection, key, self.cursor == Some(ix)) {
                return;
            }
            self.selection.select_only(&view, ix);
            self.cursor = Some(ix);
        }
        self.press.on_release = None;
        cx.notify();
    }
}
