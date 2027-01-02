// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use arke_core::net::FailKind;
use arke_core::{
    DeltaOutcome, DirModel, Entry, Gen, History, IoEvent, Location, NavKind, Selection, SortSpec,
};
use gpui::{Context, ScrollStrategy};

use super::{
    AppEvent, DeltaMerge, ErrorAction, Explorer, ExplorerEvent, FailedNav, PendingNav, StartClock,
    cloud, short_path, spawn_thread,
};
use crate::shell::{Place, PlaceKind};

fn refused_text(path: &Path, error: String, kind: FailKind) -> String {
    if kind == FailKind::Offline {
        return error;
    }
    t!("error.open_failed", name = short_path(path), error = error).into_owned()
}

fn refused_action(path: &Path, kind: FailKind) -> Option<ErrorAction> {
    match kind {
        FailKind::Offline => Some(ErrorAction::Retry(path.to_path_buf())),
        FailKind::NeedsLogin => Some(ErrorAction::Login(path.to_path_buf())),
        FailKind::Declined | FailKind::Other => None,
    }
}

impl Explorer {
    #[expect(clippy::too_many_lines, reason = "one short arm per background event")]
    pub(super) fn handle_event(&mut self, event: AppEvent, cx: &mut Context<Self>) {
        match event {
            AppEvent::Places(mut places) => {
                crate::quick_access::refresh(&self.services.shell, places.clone(), cx);
                crate::quick_access::note_default_folders(&places, cx);
                for place in &mut places {
                    if !matches!(
                        place.kind,
                        PlaceKind::Drive {
                            remote: true,
                            space: None
                        }
                    ) {
                        continue;
                    }
                    let known = self.places.iter().find_map(|old| match old.kind {
                        PlaceKind::Drive {
                            remote: true,
                            space: Some(known),
                        } if old.path == place.path => Some(known),
                        _ => None,
                    });
                    if let PlaceKind::Drive { space, .. } = &mut place.kind {
                        *space = known;
                    }
                }
                self.set_places(places.into());
                self.refresh_network_space();
                crate::drive_looks::refresh(&self.services.shell, &self.places, cx);
                self.folder_view_on_places(cx);
                cx.notify();
            }
            AppEvent::ShellCommandDone => {
                let places = self.places.to_vec();
                crate::quick_access::refresh_after_command(&self.services.shell, places, cx);
            }
            AppEvent::DiskSpace(spaces) => {
                let news = |place: &Place| match place.kind {
                    crate::shell::PlaceKind::Drive { space, .. } => spaces
                        .iter()
                        .find(|(root, _)| *root == place.path)
                        .map(|(_, now)| *now)
                        .filter(|now| space != Some(*now)),
                    _ => None,
                };
                if self.places.iter().any(|p| news(p).is_some()) {
                    for place in Arc::make_mut(&mut self.places) {
                        if let Some(now) = news(place)
                            && let crate::shell::PlaceKind::Drive { space, .. } = &mut place.kind
                        {
                            *space = Some(now);
                        }
                    }
                    cx.notify();
                }
            }
            AppEvent::DriveReached { root, reached } => {
                crate::drive_looks::set_unconnected(&root, !reached, cx);
            }
            AppEvent::DriveLocked(path) => self.drive_is_locked(&path, cx),
            AppEvent::DriveNotLocked => self.restore_after_failed_drive(cx),
            AppEvent::DriveBroken { root, fault } => self.drive_is_broken(&root, &fault, cx),
            AppEvent::DiscUnlisted { root, blank } => self.disc_is_unlisted(&root, blank, cx),
            AppEvent::FolderGone { gone, to } => self.leave_gone_folder(&gone, to, cx),
            AppEvent::DriveUnlocked(path) => {
                crate::drive_looks::set_locked(&path, false, cx);
                cx.notify();
                let waiting = self.failed.as_ref().is_some_and(|f| f.path == path)
                    || self.error_action == Some(ErrorAction::Unlock(path.clone()));
                if waiting {
                    self.error = None;
                    self.error_action = None;
                    self.navigate(path, NavKind::New, cx);
                }
            }
            AppEvent::FolderAccess { path, access } => self.folder_access_known(path, access, cx),
            AppEvent::AccessAsked { path, result } => self.access_asked(path, result, cx),
            AppEvent::OpenFailed {
                path,
                error: crate::shell::ShellError::Elsewhere(server),
            } => {
                self.redirect_ask = Some((path, server));
                cx.notify();
            }
            AppEvent::OpenFailed { path, error } => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                self.error = Some(
                    t!(
                        "error.open_failed",
                        name = name.to_string_lossy(),
                        error = error
                    )
                    .into_owned(),
                );
                cx.notify();
            }
            AppEvent::OpenFolder(path) => self.navigate(path, NavKind::New, cx),
            AppEvent::EnterArchives { folders, how } => Self::enter_archives(folders, how, cx),
            AppEvent::ArchiveFacts {
                dir,
                folder,
                generation,
                facts,
            } => self.handle_archive_facts(&dir, &folder, generation, facts, cx),
            AppEvent::ArchiveOpens {
                generation,
                path,
                folder,
            } => self.archive_opens(generation, path, folder, cx),
            AppEvent::ShortcutTarget {
                from,
                target,
                token,
            } => {
                if self.retry_token == token {
                    if !self.shortcut_targets.contains(&target) {
                        self.shortcut_targets.push(target.clone());
                    }
                    self.shortcut_origins.retain(|(f, _)| *f != from);
                    self.shortcut_origins.push((from, target.clone()));
                    self.navigate(target, NavKind::New, cx);
                }
            }
            AppEvent::RevealPath(path) => match arke_core::path::folder_and_name(&path) {
                Some((parent, name)) => {
                    self.navigate_selecting(parent, NavKind::New, Some(name.into()), cx);
                }
                None => self.navigate(path, NavKind::New, cx),
            },
            AppEvent::Io(event) => self.handle_io(event, cx),
            AppEvent::CloudScan {
                dir,
                version,
                rows,
                scan,
            } => self.handle_cloud_scan(dir, version, rows, scan, cx),
            AppEvent::CloudFolderHint(dir) => self.cloud_folder_hint(&dir),
            AppEvent::CloudPinned(paths) => self.cloud_pinned(&paths),
            AppEvent::CloudItems {
                dir,
                checked,
                found,
            } => self.handle_cloud_items(&dir, &checked, &found, cx),
            AppEvent::CloudRechecked {
                dir,
                generation,
                version,
                changed,
                counts,
            } => {
                let recheck = cloud::Rechecked {
                    generation,
                    version,
                    changed,
                    counts,
                };
                self.cloud_rechecked(&dir, recheck, cx);
            }
            AppEvent::ShellSelected { dir, names } => {
                self.select_in_folder(&dir, names, cx);
            }
            AppEvent::Search(results) => self.handle_search(results, cx),
            AppEvent::ClipboardSet {
                result,
                cut,
                count,
                parent,
                names,
            } => self.handle_clipboard_set(result, cut, count, parent, names, cx),
            AppEvent::CutLeft { from, seq, left } => {
                super::ops::CutMarks::keep(from, seq, &left, cx);
            }
            AppEvent::OpFinished {
                verb,
                result,
                follow,
            } => self.handle_op_finished(verb, result, *follow, cx),
            AppEvent::ConflictAsk(ask) => self.handle_conflict_ask(ask, cx),
            AppEvent::BinAsk(ask) => self.handle_bin_ask(ask, cx),
            AppEvent::Notice(Ok(msg)) => {
                self.notice.text = Some(msg);
                cx.notify();
            }
            AppEvent::Made { verb, items } => {
                let undo = crate::shell::Undo::Remove(items);
                super::ops::UndoHistory::push(cx, verb, undo, None, true);
            }
            AppEvent::Notice(Err(msg)) => {
                self.error = Some(msg);
                cx.notify();
            }
            AppEvent::ExtractProgress { job, progress } => {
                self.handle_extract_progress(job, progress, cx);
            }
            AppEvent::FolderSize { dir, name, bytes, progress, scan } => {
                if !scan.load(std::sync::atomic::Ordering::Relaxed) {
                    self.handle_folder_size(&dir, name, bytes, progress, cx);
                }
            }
            AppEvent::AskedFolderSize { dir, name, bytes } => {
                self.handle_asked_size(&dir, name, bytes, cx);
            }
            AppEvent::StatusFolderTotal { request, bytes } => {
                self.handle_status_total(request, bytes, cx);
            }
            AppEvent::CompressDone {
                job,
                result,
                name,
                dest,
                placed,
            } => {
                if !self.placing_refused(job, &placed, cx) {
                    let undo = !matches!(placed, super::menu::Placed::AsAdmin(_));
                    self.handle_compress_done(job, result, name, dest, undo, cx);
                }
            }
            AppEvent::ExtractDone {
                job,
                result,
                folder,
                placed,
                undo,
            } => {
                if !self.placing_refused(job, &placed, cx) {
                    self.handle_extract_done(job, result, folder, undo, cx);
                }
            }
            AppEvent::ArchiveJobPlacing(job) => {
                crate::op_center::OpCenter::placing(cx, job);
                cx.notify();
            }
            AppEvent::ArchiveJobDropped(job) => self.handle_archive_job_dropped(job, cx),
            AppEvent::ArchiveUnlocked => self.handle_archive_unlocked(cx),
            event @ (AppEvent::Preview { .. }
            | AppEvent::PreviewUnpacked { .. }
            | AppEvent::PanePdfPage(_)
            | AppEvent::PreviewText { .. }
            | AppEvent::PreviewCreated { .. }
            | AppEvent::PreviewMedia { .. }
            | AppEvent::PreviewProgram { .. }
            | AppEvent::PreviewPicture { .. }
            | AppEvent::PreviewMarkdown { .. }
            | AppEvent::PreviewFolderTotal { .. }
            | AppEvent::ZoomImage { .. }
            | AppEvent::ZoomSvg { .. }) => self.preview_result(event, cx),
            AppEvent::PathFolders {
                request,
                dir,
                folders,
            } => self.handle_path_folders(request, &dir, folders, cx),
            AppEvent::ParentIo { column, event } => self.handle_parent_io(column, event, cx),
            AppEvent::LinkTargets { generation, found } => {
                self.handle_link_targets(generation, found, cx);
            }
            AppEvent::ShellMenu(event) => self.handle_shell_menu_event(event, cx),
            AppEvent::Tree { node, rel, event } => self.handle_tree_io(node, &rel, event, cx),
            AppEvent::PhotoHeaders { job, batch } => self.photo_headers_arrived(job, batch, cx),
            AppEvent::MediaReads { token, found } => self.reads_arrived(token, found, cx),
        }
    }

    pub(super) fn handle_io(&mut self, event: IoEvent, cx: &mut Context<Self>) {
        let current = self.dir_service.current_gen();
        match event {
            IoEvent::Listing {
                generation,
                path,
                entries,
                sorted_by,
                complete,
                hidden_count,
                timing,
                cached,
            } if generation == current => {
                if let Some(pending) = self.pending.take_if(|p| p.generation == generation) {
                    let folder_view = pending.folder_view;
                    let kind = pending.kind;
                    let stepped = self.commit_navigation(pending, &path, sorted_by);
                    self.folder_view_on_commit(folder_view, cx);
                    cx.emit(ExplorerEvent::Navigated {
                        path: path.clone(),
                        stepped,
                        kind,
                    });
                }
                let Some(model) = self.model.as_mut().filter(|m| m.generation == generation) else {
                    return;
                };
                let outcome = model.set_snapshot(entries, sorted_by, complete);
                self.hidden_count = hidden_count;
                self.showing_cached = cached;
                if complete {
                    self.refresh_landed(generation, cx);
                    self.last_timing = Some(timing);
                    if self.metrics.first_listing.is_none() {
                        if self.metrics.first_frame.is_some()
                            && self.metrics.timed_listing != Some(generation)
                        {
                            self.metrics.clock = StartClock::Untimed;
                        }
                        self.metrics.listing_ready = true;
                        self.metrics.listed.get_or_insert_with(Instant::now);
                    }
                    if let Some(view) = self.view() {
                        if self.scroll_to_cursor.is_some() {
                            self.selection.adopt_case(&view);
                        }
                        self.selection.retain_existing(&view);
                    }
                }
                if outcome == DeltaOutcome::NeedsRescan {
                    self.reload(cx);
                    return;
                }
                self.after_content_change(cx);
                if complete {
                    if !cached {
                        crate::drive_looks::answered(&path, cx);
                    }
                    self.folder_view_on_listed(cx);
                    self.hand_over_printers();
                }
            }
            IoEvent::ListFailed {
                generation,
                path,
                error,
                kind,
            } if generation == current => {
                self.list_failed(path, error, kind, cx);
            }
            IoEvent::Delta { generation, delta } if generation == current => {
                self.folder_contents_changed(cx);
                self.apply_folder_delta(generation, delta, cx);
            }
            IoEvent::IsFile { generation, path } if generation == current => {
                self.arrived_at_file(path, cx);
            }
            IoEvent::InArchive { generation, place } if generation == current => {
                self.go_on_to(place, cx);
            }
            IoEvent::FolderShortcut { generation, path } if generation == current => {
                self.arrived_at_folder_shortcut(path, cx);
            }
            IoEvent::NeedsRescan { generation } if generation == current => {
                self.folder_contents_changed(cx);
                self.announce_rescan(cx);
                self.reload(cx);
            }
            _ => {}
        }
    }

    pub(super) fn apply_folder_delta(
        &mut self,
        generation: Gen,
        mut delta: arke_core::Delta,
        cx: &mut Context<Self>,
    ) {
        self.keep_localized_names(&mut delta);
        let back = self.selection_coming_back(&delta);
        if let Some(merge) = self
            .delta_merge
            .as_mut()
            .filter(|m| m.generation == generation)
        {
            merge.backlog.push(delta);
            return;
        }
        self.announce_folders(&delta, cx);
        self.tags_appeared(&delta, cx);
        let anchor = self.scroll_anchor(None);
        let Some(model) = self.model.as_mut().filter(|m| m.generation == generation) else {
            return;
        };
        if model.delta_too_big(&delta) {
            self.merge_in_background(generation, delta, cx);
            return;
        }
        let removed = delta.removed.clone();
        if model.apply_delta(delta) == DeltaOutcome::NeedsRescan {
            self.announce_rescan(cx);
            self.reload(cx);
            return;
        }
        self.note_vanished_selection(&removed);
        self.selection.remove_names(&removed);
        self.after_content_change(cx);
        self.reselect_returned(back);
        self.restore_scroll_anchor(anchor);
    }

    fn announce_folders(&self, delta: &arke_core::Delta, cx: &mut Context<Self>) {
        let Some(dir) = self.current_path() else {
            return;
        };
        let new: Vec<Arc<str>> = delta
            .upserts
            .iter()
            .filter(|e| e.is_dir_like() && !e.is_hidden())
            .map(|e| Arc::clone(&e.name))
            .collect();
        if delta.removed.is_empty() && new.is_empty() {
            return;
        }
        cx.emit(ExplorerEvent::FoldersChanged {
            dir: dir.to_path_buf(),
            gone: delta.removed.clone(),
            new,
        });
    }

    fn announce_rescan(&self, cx: &mut Context<Self>) {
        if let Some(dir) = self.current_path() {
            cx.emit(ExplorerEvent::FolderRescanned(dir.to_path_buf()));
        }
    }

    fn selection_coming_back(&mut self, delta: &arke_core::Delta) -> Option<Arc<str>> {
        let (name, at) = self.vanished_selection.as_ref()?;
        if at.elapsed() > Duration::from_secs(2) {
            self.vanished_selection = None;
            return None;
        }
        if !delta.upserts.iter().any(|e| e.name == *name) {
            return None;
        }
        self.vanished_selection.take().map(|(name, _)| name)
    }

    fn note_vanished_selection(&mut self, removed: &[Arc<str>]) {
        if self.search.mode || self.selection.len() != 1 {
            return;
        }
        if let Some(name) = self.selection.names().next()
            && removed.contains(name)
        {
            self.vanished_selection = Some((Arc::clone(name), Instant::now()));
        }
    }

    fn reselect_returned(&mut self, back: Option<Arc<str>>) {
        let Some(name) = back else { return };
        if !self.selection.is_empty() {
            return;
        }
        let Some(view) = self.view() else { return };
        if let Some(ix) = view.iter().position(|e| e.name == name) {
            self.selection.select_only(&view, ix);
            self.cursor = Some(ix);
        }
    }

    fn merge_in_background(
        &mut self,
        generation: Gen,
        delta: arke_core::Delta,
        cx: &mut Context<Self>,
    ) {
        let Some(model) = self.model.as_ref().filter(|m| m.generation == generation) else {
            return;
        };
        let entries = Arc::clone(&model.entries);
        let (spec, version) = (model.sorted_by, model.version);
        let removed = delta.removed.clone();
        let task = cx.spawn(async move |this, cx| {
            let merged = cx
                .background_executor()
                .spawn(async move { arke_core::model::merged(&entries, &delta, spec) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.finish_merge(generation, version, merged, &removed, cx);
            });
        });
        self.delta_merge = Some(DeltaMerge {
            generation,
            backlog: Vec::new(),
            _task: task,
        });
    }

    fn finish_merge(
        &mut self,
        generation: Gen,
        version: u64,
        merged: Vec<Entry>,
        removed: &[Arc<str>],
        cx: &mut Context<Self>,
    ) {
        let Some(merge) = self.delta_merge.take_if(|m| m.generation == generation) else {
            return;
        };
        let anchor = self.scroll_anchor(None);
        let Some(model) = self.model.as_mut().filter(|m| m.generation == generation) else {
            return;
        };
        if !model.replace_merged(version, merged) {
            self.reload(cx);
            return;
        }
        self.selection.remove_names(removed);
        self.after_content_change(cx);
        self.restore_scroll_anchor(anchor);
        for delta in merge.backlog {
            self.apply_folder_delta(generation, delta, cx);
        }
    }

    fn list_failed(
        &mut self,
        path: PathBuf,
        error: String,
        kind: FailKind,
        cx: &mut Context<Self>,
    ) {
        self.refresh_failed();
        let failed_nav = self.pending.take();
        let restore = failed_nav
            .as_ref()
            .is_some_and(|p| p.kind != NavKind::Refresh);
        if let Some(pending) = failed_nav {
            self.folder_view_on_fail(pending.folder_view, cx);
        }
        self.show_loading = false;
        self.loading_task = None;
        #[cfg(target_os = "macos")]
        if !restore && self.current_path() == Some(path.as_path()) && kind == FailKind::Other {
            self.model = None;
            self.selection.clear();
        }
        if self.model.is_none() {
            self.failed = Some(FailedNav {
                path: path.clone(),
                reason: error,
            });
        } else if kind == FailKind::Declined {
            self.error = None;
        } else {
            self.error = Some(refused_text(&path, error, kind));
        }
        self.error_action = match kind {
            FailKind::Declined if self.failed.is_some() => Some(ErrorAction::Retry(path.clone())),
            _ => refused_action(&path, kind),
        };
        let offline = kind == FailKind::Offline;
        if offline && let Some(failed) = self.failed.as_mut() {
            failed.reason.push_str(&t!("error.auto_retry"));
        } else if offline && let Some(error) = self.error.as_mut() {
            error.push_str(&t!("error.auto_retry"));
        }
        if restore
            && self.model.is_some()
            && let Some(page) = self.page
        {
            cx.emit(ExplorerEvent::PageBack(page));
        }
        let drive_failed = kind == FailKind::Other && arke_core::path::parent(&path).is_none();
        let ask_first = restore && drive_failed && self.model.is_some();
        if restore
            && !ask_first
            && let Some(back) = self.current_path().map(Path::to_path_buf)
        {
            self.navigate(back, NavKind::Refresh, cx);
        }
        if kind == FailKind::Other && !drive_failed {
            self.ask_folder_access(path.clone());
        }
        if drive_failed {
            crate::drive_check::check(&self.services.shell, cx);
        }
        if self.places.iter().any(|place| {
            let mapped = matches!(
                place.kind,
                crate::shell::PlaceKind::Drive { remote: true, .. }
            );
            mapped && path.starts_with(&place.path)
        }) {
            self.refresh_network_space();
        }
        if offline {
            self.schedule_auto_retry(path, cx);
        } else if drive_failed {
            self.ask_if_locked(path, ask_first);
        } else if kind == FailKind::Other && !restore && self.current_path() == Some(path.as_path())
        {
            self.ask_if_gone(path);
        }
        cx.notify();
    }

    pub(crate) fn expand_failed(
        &mut self,
        path: &Path,
        error: String,
        kind: FailKind,
        cx: &mut Context<Self>,
    ) {
        self.error = Some(refused_text(path, error, kind));
        self.error_action = refused_action(path, kind);
        cx.notify();
    }

    fn ask_if_gone(&self, path: PathBuf) {
        let fs = Arc::clone(&self.services.fs);
        let tx = self.events_tx.clone();
        spawn_thread("folder-gone", move || {
            let mut missing = false;
            for _ in 0..10 {
                match fs.stat(&path) {
                    Ok(_) => return,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        missing = true;
                        break;
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
            if !missing {
                return;
            }
            let above = |path: &PathBuf| arke_core::path::folder_of(path);
            let to = std::iter::successors(above(&path), above)
                .find(|p| fs.stat(p).is_ok_and(|e| e.is_dir_like()));
            if let Some(to) = to {
                let _ = tx.send(AppEvent::FolderGone { gone: path, to });
            }
        });
    }

    fn leave_gone_folder(&mut self, gone: &Path, to: PathBuf, cx: &mut Context<Self>) {
        if self.current_path() != Some(gone) || self.pending.is_some() {
            return;
        }
        self.error = None;
        self.error_action = None;
        self.navigate(to, NavKind::New, cx);
    }

    fn ask_if_locked(&self, root: PathBuf, restore: bool) {
        let shell = Arc::clone(&self.services.shell);
        let tx = self.events_tx.clone();
        spawn_thread("drive-locked", move || {
            let network = shell
                .net_probe()
                .is_some_and(|probe| probe.unc(&root).is_some());
            if network {
                if restore {
                    let _ = tx.send(AppEvent::DriveNotLocked);
                }
            } else if shell.is_drive_locked(&root) {
                let _ = tx.send(AppEvent::DriveLocked(root));
            } else if let Some(fault) = shell.drive_fault(&root) {
                let _ = tx.send(if shell.is_optical(&root) {
                    log::info!("the disc in {} can't be listed: {fault:?}", root.display());
                    let blank = shell.disc_media(&root) == crate::shell::DiscMedia::Blank;
                    AppEvent::DiscUnlisted { root, blank }
                } else {
                    AppEvent::DriveBroken { root, fault }
                });
            } else if restore {
                let _ = tx.send(AppEvent::DriveNotLocked);
            }
        });
    }

    fn restore_after_failed_drive(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        if let Some(back) = self.current_path().map(Path::to_path_buf) {
            self.navigate(back, NavKind::Refresh, cx);
        }
    }

    fn drive_is_locked(&mut self, path: &Path, cx: &mut Context<Self>) {
        crate::drive_looks::set_locked(path, true, cx);
        let action = ErrorAction::Unlock(path.to_path_buf());
        self.drive_page(path, t!("error.drive_locked").into_owned(), action, cx);
    }

    fn drive_is_broken(
        &mut self,
        path: &Path,
        fault: &crate::shell::DriveFault,
        cx: &mut Context<Self>,
    ) {
        use crate::shell::DriveFault;
        let reason = match fault {
            DriveFault::Unformatted => t!("error.drive_unformatted").into_owned(),
            DriveFault::Unreadable(why) => t!("error.drive_unreadable", error = why).into_owned(),
        };
        let action = ErrorAction::BrokenDrive(path.to_path_buf());
        self.drive_page(path, reason, action, cx);
    }

    fn disc_is_unlisted(&mut self, path: &Path, blank: bool, cx: &mut Context<Self>) {
        let reason = if blank {
            t!("list.blank_disc")
        } else {
            t!("error.disc_unlisted")
        };
        let action = ErrorAction::UnlistedDisc(path.to_path_buf());
        self.drive_page(path, reason.into_owned(), action, cx);
        if blank && self.failed.as_ref().is_some_and(|f| f.path == path) {
            self.blank_disc = Some(path.to_path_buf());
        }
    }

    fn drive_page(
        &mut self,
        path: &Path,
        reason: String,
        action: ErrorAction,
        cx: &mut Context<Self>,
    ) {
        if let Some(failed) = self.failed.as_mut().filter(|f| f.path == path) {
            failed.reason = reason;
        } else if self.pending.is_none()
            && self.model.is_some()
            && self
                .error
                .as_ref()
                .is_some_and(|e| e.contains(&short_path(path)))
        {
            self.land_on_drive_page(path, reason, action, cx);
            return;
        } else {
            return;
        }
        self.error_action = Some(action);
        cx.notify();
    }

    fn land_on_drive_page(
        &mut self,
        path: &Path,
        reason: String,
        action: ErrorAction,
        cx: &mut Context<Self>,
    ) {
        let from = self.here();
        let to = Location::Folder(path.to_path_buf());
        let stepped = from.as_ref().is_some_and(|from| *from != to);
        self.history.commit(NavKind::New, from, &to);
        self.page = None;
        self.model = None;
        self.selection = Selection::default();
        self.cursor = None;
        self.stop_filling_tags();
        self.tree_clear();
        self.filter.result = None;
        self.error = None;
        self.failed = Some(FailedNav {
            path: path.to_path_buf(),
            reason,
        });
        self.error_action = Some(action);
        cx.emit(ExplorerEvent::Navigated {
            path: path.to_path_buf(),
            stepped,
            kind: NavKind::New,
        });
        cx.notify();
    }

    fn arrived_at_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let refresh = self
            .pending
            .as_ref()
            .is_some_and(|p| p.kind == NavKind::Refresh);
        match super::enter::as_folder(&path) {
            Some(folder) if !refresh => self.arrived_at_archive(path, folder),
            _ => self.arrived_at_plain_file(path, cx),
        }
    }

    pub(super) fn arrived_at_plain_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let pending = self.pending.take();
        let kind = pending.as_ref().map_or(NavKind::New, |p| p.kind);
        if let Some(pending) = pending {
            self.folder_view_on_fail(pending.folder_view, cx);
        }
        self.show_loading = false;
        self.loading_task = None;
        let kind = if kind == NavKind::Refresh {
            NavKind::New
        } else {
            self.open_file(path.clone(), cx);
            kind
        };
        match (arke_core::path::parent(&path), path.file_name()) {
            (Some(parent), Some(name)) => {
                let name: Arc<str> = name.to_string_lossy().into();
                self.navigate_selecting(parent, kind, Some(name), cx);
            }
            _ => {
                if let Some(back) = self.current_path().map(Path::to_path_buf) {
                    self.navigate(back, NavKind::Refresh, cx);
                }
            }
        }
        cx.notify();
    }

    fn arrived_at_folder_shortcut(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.refresh_failed();
        let pending = self.pending.take();
        let restore = pending.as_ref().is_some_and(|p| p.kind != NavKind::Refresh);
        if let Some(pending) = pending {
            self.folder_view_on_fail(pending.folder_view, cx);
        }
        self.show_loading = false;
        self.loading_task = None;
        if restore && let Some(back) = self.current_path().map(Path::to_path_buf) {
            self.navigate(back, NavKind::Refresh, cx);
        }
        let lnk = path.join("target.lnk");
        let shell = Arc::clone(&self.services.shell);
        let tx = self.events_tx.clone();
        let token = self.retry_token;
        spawn_thread("folder-shortcut", move || {
            if let Some((target, _)) = shell.shortcut_target(&lnk) {
                let _ = tx.send(AppEvent::ShortcutTarget {
                    from: path,
                    target,
                    token,
                });
            } else if let Err(error) = shell.open(&lnk, None) {
                let _ = tx.send(AppEvent::OpenFailed { path: lnk, error });
            }
        });
        cx.notify();
    }

    pub(super) fn after_content_change(&mut self, cx: &mut Context<Self>) {
        self.tree_prune();
        self.tree_apply_restore(cx);
        self.ensure_sorted(cx);
        self.ensure_filtered(cx);
        self.try_reselect_after_delete();
        self.resolve_cursor();
        cx.notify();
    }

    fn commit_navigation(&mut self, pending: PendingNav, path: &Path, sorted_by: SortSpec) -> bool {
        self.failed = None;
        let previous = self.model.as_ref().map(|m| m.path.clone());
        let from_page = self.page.is_some();
        let from = self.here();
        let to = Location::Folder(path.to_path_buf());
        let stepped = pending.kind == NavKind::New
            && !pending.fresh
            && from.as_ref().is_some_and(|from| *from != to);
        if pending.fresh {
            self.history = History::default();
        } else {
            self.history.commit(pending.kind, from, &to);
            if pending.kind != NavKind::Refresh && previous.is_some() {
                self.page = None;
            }
        }
        if pending.kind != NavKind::Refresh {
            let mut keep = pending.select;
            if keep.is_empty()
                && !self.has_level_pick()
                && let Some(came_from) = previous
                    .as_deref()
                    .filter(|_| !from_page)
                    .and_then(|prev| child_toward(path, prev))
            {
                keep.push(came_from);
            }
            self.scroll_to_top();
            self.scroll_to_cursor = (!keep.is_empty()).then_some(ScrollStrategy::Center);
            self.selection = Selection::default();
            self.arrival_focus = keep.first().cloned();
            if !keep.is_empty() {
                let first = Arc::clone(&keep[0]);
                self.selection.select_names(keep);
                self.selection.set_cursor_name(Some(first));
            }
            self.cursor = None;
            self.stop_filling_tags();
            self.tree_clear();
        } else if !pending.select.is_empty() {
            let keep = pending.select;
            let first = Arc::clone(&keep[0]);
            self.scroll_to_cursor = Some(ScrollStrategy::Center);
            self.selection = Selection::default();
            self.selection.select_names(keep);
            self.selection.set_cursor_name(Some(first));
            self.cursor = None;
        }
        let arrived = DirModel::new(path.to_path_buf(), pending.generation, sorted_by);
        if let Some(left) = self.model.replace(arrived) {
            arke_core::model::free_aside(left.entries);
        }
        self.filter.result = None;
        self.show_loading = false;
        self.loading_task = None;
        stepped
    }

    pub(super) fn resolve_cursor(&mut self) {
        let Some(view) = self.view() else {
            self.cursor = None;
            return;
        };
        self.cursor = self.selection.cursor_index(&view, self.cursor);
        if self.cursor.is_none()
            && self.scroll_to_cursor.is_some()
            && self.selection.adopt_case(&view)
        {
            self.cursor = self.selection.cursor_index(&view, None);
        }
        if let Some(strategy) = self.scroll_to_cursor
            && let Some(ix) = self.cursor
        {
            self.scroll_to_index(ix, strategy);
            self.scroll_to_cursor = None;
        }
    }
}

fn child_toward(dir: &Path, inner: &Path) -> Option<Arc<str>> {
    if inner.parent() == Some(dir) {
        return inner
            .file_name()
            .map(|n| Arc::from(n.to_string_lossy().as_ref()));
    }
    if !arke_core::path::is_within(inner, dir) || arke_core::path::same(inner, dir) {
        return None;
    }
    let (dir, inner) = (arke_core::path::shown(dir), arke_core::path::shown(inner));
    let depth = dir
        .components()
        .filter(|c| matches!(c, std::path::Component::Normal(_)))
        .count();
    inner
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(name) => Some(name),
            _ => None,
        })
        .nth(depth)
        .map(|name| Arc::from(name.to_string_lossy().as_ref()))
}
