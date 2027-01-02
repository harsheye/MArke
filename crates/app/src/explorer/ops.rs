// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use arke_core::Selection;
use arke_core::archive_path::{holding_file, in_archive};
use arke_core::site::off_disk;
use gpui::{App, Context, KeyBinding, ScrollStrategy, Window, actions};

use super::dnd::Writable;
use super::restore_undo::RestoreUndo;
use super::{AppEvent, Explorer, spawn_thread};
use crate::finish_first::deliver;
use crate::shell::WindowRef;
use crate::shell::{
    BinAnswer, FileOp, ItemFailure, Landing, OpOutcome, OpProgress, Placed, SettledOp, ShellError,
    Undo,
};

mod batch_names;
mod clipboard;
mod create;
mod rename;
mod taken_name;
mod undo;

use batch_names::BatchRename;
pub(crate) use clipboard::CutMarks;
pub(crate) use create::NewItem;
use create::PendingCreate;
#[cfg(test)]
pub(crate) use rename::typing_problem;
use rename::{RenameAgain, all_failed_for, name_can_be_retyped};
pub(crate) use rename::{RenameEnd, RenameInFlight, Renaming, commit_problem};
use taken_name::Instead;
pub(crate) use taken_name::TakenName;
use undo::{Again, renamed_back, renames_undone};
pub(crate) use undo::{RedoStack, UndoHistory};

actions!(
    explorer,
    [
        CopyFiles,
        CutFiles,
        PasteFiles,
        MoveHere,
        PasteShortcut,
        DeleteFiles,
        DeletePermanently,
        RenameFile,
        RenameNext,
        RenamePrev,
        NewFolder,
        UndoFileOp,
        RedoFileOp,
    ]
);

pub(crate) fn bind_keys(cx: &mut App) {
    let root = Some("Explorer");
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-c", CopyFiles, root),
        KeyBinding::new("cmd-x", CutFiles, root),
        KeyBinding::new("cmd-v", PasteFiles, root),
        KeyBinding::new("cmd-alt-v", MoveHere, root),
        KeyBinding::new("cmd-backspace", DeleteFiles, root),
        KeyBinding::new("backspace", DeleteFiles, root),
        KeyBinding::new("shift-delete", DeletePermanently, root),
        KeyBinding::new("shift-backspace", DeletePermanently, root),
        KeyBinding::new("cmd-enter", RenameFile, root),
        KeyBinding::new("cmd-shift-n", NewFolder, root),
        KeyBinding::new("cmd-shift-z", gpui::NoAction, Some("TextInput")),
        KeyBinding::new("cmd-backspace", gpui::NoAction, Some("TextInput")),
        KeyBinding::new("backspace", gpui::NoAction, Some("TextInput")),
        KeyBinding::new("shift-backspace", gpui::NoAction, Some("TextInput")),
        KeyBinding::new("shift-delete", gpui::NoAction, Some("TextInput")),
        KeyBinding::new("cmd-alt-v", gpui::NoAction, Some("TextInput")),
        KeyBinding::new("cmd-enter", gpui::NoAction, Some("TextInput")),
    ]);
    cx.bind_keys([
        KeyBinding::new("ctrl-y", gpui::NoAction, Some("TextInput")),
        KeyBinding::new("ctrl-shift-z", gpui::NoAction, Some("TextInput")),
        KeyBinding::new("tab", RenameNext, Some("RenameBox")),
        KeyBinding::new("shift-tab", RenamePrev, Some("RenameBox")),
    ]);
    #[cfg(target_os = "macos")]
    for place in &["Explorer", "Sidebar", "HomePage", "RecycleBin"] {
        let place = Some(*place);
        cx.bind_keys([
            KeyBinding::new("cmd-z", UndoFileOp, place),
            KeyBinding::new("cmd-shift-z", RedoFileOp, place),
        ]);
    }
}

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent switches for what follows an operation, each read on its own"
)]
pub(crate) struct OpFollowUp {
    dest: Option<PathBuf>,
    select: Vec<Arc<str>>,
    select_if_still: bool,
    rename: Option<(Arc<str>, bool)>,
    deleted: Option<(Vec<Arc<str>>, usize)>,
    undo: Option<Undo>,
    job: Option<u64>,
    announce: Option<Announce>,
    subject: Option<(String, usize)>,
    pub(super) op: Option<Box<FileOp>>,
    redo: Option<Box<(&'static str, FileOp)>>,
    redone: Option<&'static str>,
    handed_off: bool,
    touched: Option<PathBuf>,
    arrive: Option<(PathBuf, Vec<Arc<str>>)>,
    elevated: bool,
    refused: bool,
    reruns: Option<Box<Reruns>>,
    fill: Option<crate::shell::NewFill>,
    renamed_back: Vec<(PathBuf, PathBuf)>,
    undoing: Option<(u64, &'static str)>,
    undone_in: Vec<PathBuf>,
    into_new: Option<PathBuf>,
    merged: Option<PathBuf>,
    merged_gone: bool,
    instead: Option<Instead>,
    restore: Option<RestoreUndo>,
    purge: Vec<PathBuf>,
    rename_again: Option<Box<RenameAgain>>,
    batch: Option<Box<BatchRename>>,
}

impl OpFollowUp {
    fn around_unlisted(mut self, op: FileOp, fs: &dyn arke_core::Fs) -> (Self, FileOp) {
        let FileOp::RenameMany { items } = &op else {
            return (self, op);
        };
        let Some(batch) = self.batch.take() else {
            return (self, op);
        };
        let Some(names) = batch.names_around_unlisted(fs, items) else {
            return (self, op);
        };
        if !self.select.is_empty() {
            self.select = batch.rows(&names);
        }
        let items = batch.renames(&names);
        (self, FileOp::RenameMany { items })
    }

    fn pasting(&mut self, paths: &[PathBuf]) {
        self.select = paths
            .iter()
            .filter_map(|p| p.file_name())
            .map(|n| Arc::from(n.to_string_lossy().as_ref()))
            .collect();
        self.subject = paths
            .first()
            .and_then(|p| p.file_name())
            .map(|n| (n.to_string_lossy().into_owned(), paths.len()));
    }

    pub(crate) fn purge_part(follow: &Self) -> Self {
        Self {
            dest: follow.dest.clone(),
            deleted: follow.deleted.clone(),
            ..Self::default()
        }
    }

    fn after_bin_ask(
        mut self,
        op: FileOp,
        answered: Option<super::bin_ask::Answered>,
        result: &Result<OpOutcome, ShellError>,
    ) -> (Self, FileOp) {
        let (answer, over, paths) = match (answered, op) {
            (Some((answer, over)), FileOp::Delete { paths, recycle })
                if recycle && answer != BinAnswer::Cancel =>
            {
                (answer, over, paths)
            }
            (_, op) => return (self, op),
        };
        let staying: HashSet<&PathBuf> = over.iter().collect();
        let fitting: Vec<PathBuf> = paths
            .into_iter()
            .filter(|path| !staying.contains(path))
            .collect();
        self.announce = self
            .announce
            .filter(|_| !fitting.is_empty())
            .map(|_| Announce::Recycled(fitting.len()));
        let op = FileOp::Delete {
            paths: fitting,
            recycle: true,
        };
        self.subject = op.subject();
        let went_on = matches!(result, Ok(OpOutcome::Done) | Err(ShellError::Items { .. }));
        if answer == BinAnswer::Fitting {
            self.deleted = None;
        } else if went_on {
            self.purge = over;
        }
        (self, op)
    }

    pub(crate) fn recycled(self, count: usize) -> Self {
        Self {
            announce: Some(Announce::Recycled(count)),
            ..self
        }
    }
}

#[derive(Default)]
pub(crate) struct Running {
    count: usize,
    pub(crate) progress: Option<(Arc<crate::shell::OpProgress>, &'static str)>,
    earlier: Vec<(Arc<crate::shell::OpProgress>, &'static str)>,
}

impl Running {
    pub(crate) const fn count(&self) -> usize {
        self.count
    }

    const fn start(&mut self) {
        self.count += 1;
    }

    fn show(&mut self, progress: Arc<crate::shell::OpProgress>, verb: &'static str) {
        if let Some(shown) = self.progress.take()
            && !Arc::ptr_eq(&shown.0, &progress)
        {
            self.earlier.push(shown);
        }
        self.progress = Some((progress, verb));
    }

    fn finish(&mut self, ended: Option<&Arc<crate::shell::OpProgress>>) {
        self.count = self.count.saturating_sub(1);
        if let Some(ended) = ended {
            self.earlier.retain(|(p, _)| !Arc::ptr_eq(p, ended));
            if self
                .progress
                .as_ref()
                .is_some_and(|(shown, _)| Arc::ptr_eq(shown, ended))
            {
                self.progress = self.earlier.pop();
            }
        }
        if self.count == 0 {
            self.progress = None;
            self.earlier.clear();
        }
    }
}

pub(super) struct Awaited {
    rename_when_appears: Option<(Arc<str>, bool)>,
    rename_after_compress: Option<Arc<str>>,
    create: Option<PendingCreate>,
    pub(crate) reselect: Option<(Vec<Arc<str>>, usize)>,
    rename_again: Option<RenameAgain>,
}

impl Awaited {
    pub(super) const fn new() -> Self {
        Self {
            rename_again: None,
            rename_when_appears: None,
            rename_after_compress: None,
            create: None,
            reselect: None,
        }
    }

    pub(super) fn forget(&mut self) {
        *self = Self::new();
    }

    pub(super) fn rename_archive(&mut self, name: Arc<str>) {
        self.rename_after_compress = Some(name);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Announce {
    Recycled(usize),
}

impl Announce {
    pub(crate) fn text(self) -> String {
        match self {
            Self::Recycled(count) => tn!("notice.recycled", count).into_owned(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct JobEnv {
    shell: Arc<dyn crate::shell::Shell>,
    fs: Arc<dyn arke_core::Fs>,
    asks: flume::Sender<AppEvent>,
    owner: Option<WindowRef>,
    serialize: bool,
    verify: bool,
    external_copy: Option<crate::external::Command>,
    merged: Option<PathBuf>,
    tags: crate::tags::Follower,
}

pub(crate) fn changes_share_list(op: &FileOp) -> bool {
    use arke_core::net::{bare_server, is_share_root};
    let into_server = |dest: &Path| bare_server(dest).is_some();
    let any_share = |paths: &[PathBuf]| paths.iter().any(|p| is_share_root(p));
    match op {
        FileOp::Copy { dest, .. } => into_server(dest),
        FileOp::Move { sources, dest, .. } => into_server(dest) || any_share(sources),
        FileOp::Delete { paths, .. } => any_share(paths),
        FileOp::Rename { path, .. } => is_share_root(path),
        FileOp::RenameMany { items } => items.iter().any(|(p, _)| is_share_root(p)),
        FileOp::NewFolder { parent, .. } | FileOp::NewFile { parent, .. } => into_server(parent),
    }
}

fn into_itself(op: &FileOp) -> Vec<ItemFailure> {
    let (FileOp::Copy { sources, dest } | FileOp::Move { sources, dest }) = op else {
        return Vec::new();
    };
    sources
        .iter()
        .filter(|source| arke_core::path::is_within(dest, source))
        .map(|source| {
            ItemFailure::new(
                source.clone(),
                arke_core::failure::FailReason::Other,
                t!("fail.into_itself").into_owned(),
            )
        })
        .collect()
}

type JobOutcome = (
    Result<OpOutcome, ShellError>,
    Option<Undo>,
    bool,
    Option<Vec<Arc<str>>>,
    Option<Box<Reruns>>,
);

#[derive(Default)]
struct Reruns {
    lossy: Option<SettledOp>,
    denied: Option<SettledOp>,
}

impl Reruns {
    fn of(settled: &SettledOp, failed: &[ItemFailure]) -> Option<Box<Self>> {
        let reruns = Self {
            lossy: lossy_rerun(settled, failed),
            denied: denied_rerun(settled, failed),
        };
        (reruns.lossy.is_some() || reruns.denied.is_some()).then(|| Box::new(reruns))
    }
}

pub(crate) enum Names {
    Ask(super::Answers),
    Placed(Box<SettledOp>),
}

fn landed(settled: &SettledOp, created: &[PathBuf]) -> Vec<Arc<str>> {
    use arke_core::path::key as path_key;
    let (FileOp::Copy { sources, dest } | FileOp::Move { sources, dest }) = &settled.op else {
        return Vec::new();
    };
    let home = path_key(dest);
    let tops: std::collections::HashMap<String, &Landing> = settled
        .items
        .iter()
        .filter(|item| path_key(&item.folder) == home)
        .map(|item| (path_key(&item.source), &item.landing))
        .collect();
    let name_of = |path: &Path| {
        path.file_name()
            .map(|n| Arc::<str>::from(n.to_string_lossy().as_ref()))
    };
    let beside: std::collections::HashMap<String, Arc<str>> =
        if tops.values().any(|l| **l == Landing::Duplicate) {
            settled_copies(settled, created)
                .into_iter()
                .filter_map(|(source, copy)| Some((path_key(&source), name_of(&copy?)?)))
                .collect()
        } else {
            std::collections::HashMap::new()
        };
    sources
        .iter()
        .filter_map(|source| match tops.get(&path_key(source)) {
            Some(Landing::Renamed(name)) => Some(Arc::from(name.as_str())),
            Some(Landing::Duplicate) => beside.get(&path_key(source)).cloned(),
            _ => name_of(source),
        })
        .collect()
}

fn settled_copies(settled: &SettledOp, created: &[PathBuf]) -> Vec<(PathBuf, Option<PathBuf>)> {
    use arke_core::path::key as path_key;
    let FileOp::Copy { dest, .. } = &settled.op else {
        return Vec::new();
    };
    let known: HashSet<String> = settled
        .items
        .iter()
        .filter_map(|item| item.target().map(|t| path_key(&t)))
        .collect();
    let others: Vec<PathBuf> = created
        .iter()
        .filter(|c| !known.contains(&path_key(c)))
        .cloned()
        .collect();
    let beside: Vec<PathBuf> = settled
        .items
        .iter()
        .filter(|item| item.landing == Landing::Duplicate)
        .map(|item| item.source.clone())
        .collect();
    let mut named = pair_copies(&beside, dest, &others).into_iter();
    settled
        .items
        .iter()
        .map(|item| match item.target() {
            Some(target) => (item.source.clone(), Some(target)),
            None => named.next().unwrap_or_else(|| (item.source.clone(), None)),
        })
        .collect()
}

impl JobEnv {
    pub(crate) fn outside_pane(
        services: &super::Services,
        owner: Option<WindowRef>,
        cx: &App,
    ) -> Self {
        let (asks, _) = flume::unbounded();
        Self {
            shell: Arc::clone(&services.shell),
            fs: Arc::clone(&services.fs),
            asks,
            owner,
            serialize: false,
            verify: false,
            external_copy: None,
            merged: None,
            tags: crate::tags::Follower::of(cx),
        }
    }

    pub(super) fn tell(&self, event: AppEvent) {
        let _ = self.asks.send(event);
    }

    pub(crate) fn rename(&self, op: &FileOp, as_admin: bool) -> RenameEnd {
        let progress = Arc::new(OpProgress::default());
        let (result, undo) = if as_admin {
            let names = Names::Ask(Vec::new());
            (self.run_elevated(op, &progress, &names).0, None)
        } else {
            let (result, undo, ..) = self.run(op, &progress);
            (result, undo)
        };
        let refused = progress.refused.load(std::sync::atomic::Ordering::Relaxed);
        RenameEnd {
            result,
            undo,
            refused,
        }
    }

    fn turn(
        &self,
        claim: crate::op_queue::Claim,
        sources: &[PathBuf],
        progress: &OpProgress,
    ) -> Result<crate::op_queue::Turn<'static>, OpOutcome> {
        let fs = &*self.fs;
        crate::op_queue::enter(claim, self.serialize, progress, || {
            crate::op_queue::transfer_is_small(fs, sources)
        })
        .ok_or(OpOutcome::Cancelled)
    }

    fn op_turn(
        &self,
        op: &FileOp,
        progress: &OpProgress,
    ) -> Result<crate::op_queue::Turn<'static>, OpOutcome> {
        let drives = self.drives(&op_paths(op));
        let sources: &[PathBuf] = match op {
            FileOp::Copy { sources, .. } | FileOp::Move { sources, .. } => sources,
            _ => &[],
        };
        self.turn(crate::op_queue::Claim::of_op(op, drives), sources, progress)
    }

    fn drives(&self, paths: &[PathBuf]) -> Vec<String> {
        crate::op_queue::drive_keys(&*self.shell, paths.iter().map(PathBuf::as_path))
    }

    fn run(&self, op: &FileOp, progress: &Arc<OpProgress>) -> JobOutcome {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.run_job(op, progress)))
            .unwrap_or_else(|_| (Err(job_crashed()), None, false, None, None))
    }

    fn run_clipboard_object(
        &self,
        dest: &Path,
        progress: &Arc<OpProgress>,
    ) -> (Result<OpOutcome, ShellError>, Option<Undo>) {
        let _turn = match self.turn_into(dest, progress) {
            Ok(turn) => turn,
            Err(outcome) => return (Ok(outcome), None),
        };
        crate::platform::sys::paste_clipboard_object(dest, self.owner, progress)
    }

    fn turn_into(
        &self,
        dest: &Path,
        progress: &Arc<OpProgress>,
    ) -> Result<crate::op_queue::Turn<'static>, OpOutcome> {
        let claim = crate::op_queue::Claim::new(
            self.drives(&[dest.to_path_buf()]),
            std::iter::once(dest),
            crate::op_queue::Load::Heavy,
        );
        self.turn(claim, &[], progress)
    }

    fn settle(
        &self,
        op: &FileOp,
        progress: &Arc<OpProgress>,
        earlier: &[(super::conflicts::Conflict, super::conflicts::Choice)],
    ) -> Result<SettledOp, OpOutcome> {
        let settled =
            super::conflicts::settle_with_user(op, &*self.fs, progress, &self.asks, earlier)?;
        let Some(folder) = &self.merged else {
            return settled.ok_or(OpOutcome::Done);
        };
        let mut settled = match settled {
            Some(settled) => settled,
            None if matches!(op, FileOp::Move { sources, .. } if sources.is_empty()) => {
                SettledOp::plain(op.clone())
            }
            None => return Err(OpOutcome::Done),
        };
        settled.emptied.push(folder.clone());
        Ok(settled)
    }

    fn run_job(&self, op: &FileOp, progress: &Arc<OpProgress>) -> JobOutcome {
        if changes_share_list(op) {
            let refused = std::io::Error::other(t!("error.share_list").into_owned());
            return (Err(refused.into()), None, false, None, None);
        }
        let failed = into_itself(op);
        if !failed.is_empty() {
            return (Err(ShellError::Items { failed }), None, false, None, None);
        }
        if let Some(barred) = crate::remote_shell::barred(op) {
            return (Err(barred), None, false, None, None);
        }
        if let Some(refused) = self.shell.refuses(op) {
            return (Err(refused), None, false, None, None);
        }
        let paths = op_paths(op);
        let remote = paths.iter().any(|p| off_disk(p));
        if let Some(program) = &self.external_copy
            && !remote
            && program.takes(op)
        {
            match program.hand_off(&*self.shell, op) {
                Ok(()) => return (Ok(OpOutcome::Done), None, true, None, None),
                Err(err) => log::warn!(
                    "the external copy program ({}) did not start, copying in Arke: {err}",
                    program.program.display()
                ),
            }
        }
        let turn = if op.listed() {
            match self.op_turn(op, progress) {
                Ok(turn) => Some(turn),
                Err(outcome) => return (Ok(outcome), None, false, None, None),
            }
        } else {
            None
        };
        if !matches!(op, FileOp::Copy { .. } | FileOp::Move { .. }) {
            let (result, undo) = self.run_in_place(op, progress);
            return (result, undo, false, None, None);
        }
        let settled = match self.settle(op, progress, &[]) {
            Ok(settled) => settled,
            Err(OpOutcome::Done) => {
                return (Ok(OpOutcome::Done), None, false, Some(Vec::new()), None);
            }
            Err(outcome) => return (Ok(outcome), None, false, None, None),
        };
        if let Some(turn) = &turn {
            turn.makes(&settled);
        }
        let (result, undo) = self.shell.file_op_settled(&settled, self.owner, progress);
        self.tell_tags(&settled, &result, undo.as_ref());
        let result = self.verified(&settled, remote, result, undo.as_ref(), progress);
        let reruns = match &result {
            Err(ShellError::Items { failed }) => Reruns::of(&settled, failed),
            _ => None,
        };
        let created = match &undo {
            Some(Undo::Remove(created)) => created.as_slice(),
            _ => &[],
        };
        let names = landed(&settled, created);
        (result, undo, false, Some(names), reruns)
    }

    fn run_in_place(
        &self,
        op: &FileOp,
        progress: &Arc<OpProgress>,
    ) -> (Result<OpOutcome, ShellError>, Option<Undo>) {
        let renamed: Vec<&PathBuf> = match op {
            FileOp::Rename { path, .. } => vec![path],
            FileOp::RenameMany { items } => items.iter().map(|(path, _)| path).collect(),
            _ => Vec::new(),
        };
        if renamed.is_empty() && matches!(op, FileOp::RenameMany { .. }) {
            return (Ok(OpOutcome::Done), None);
        }
        let busy: Vec<PathBuf> = renamed
            .into_iter()
            .filter(|path| crate::op_queue::is_being_filled(&*self.fs, path))
            .cloned()
            .collect();
        if busy.is_empty() {
            return self.in_place_now(op, progress);
        }
        log::info!("not renamed, still being copied into: {busy:?}");
        let rest: Vec<(PathBuf, String)> = match op {
            FileOp::RenameMany { items } => items
                .iter()
                .filter(|(path, _)| !busy.contains(path))
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
        let (result, undo) = if rest.is_empty() {
            (Ok(OpOutcome::Done), None)
        } else {
            self.in_place_now(&FileOp::RenameMany { items: rest }, progress)
        };
        let mut failed: Vec<ItemFailure> = busy.into_iter().map(still_busy).collect();
        let result = match result {
            Ok(OpOutcome::Done) => Err(ShellError::Items { failed }),
            Err(ShellError::Items { failed: others }) => {
                failed.extend(others);
                Err(ShellError::Items { failed })
            }
            other => other,
        };
        (result, undo)
    }

    fn in_place_now(
        &self,
        op: &FileOp,
        progress: &Arc<OpProgress>,
    ) -> (Result<OpOutcome, ShellError>, Option<Undo>) {
        let (result, undo) = self.shell.file_op_tracked(op, self.owner, progress);
        self.tell_tags(&SettledOp::plain(op.clone()), &result, undo.as_ref());
        (result, undo)
    }

    fn tell_tags(
        &self,
        op: &SettledOp,
        result: &Result<OpOutcome, ShellError>,
        undo: Option<&Undo>,
    ) {
        let copies = |created: &[PathBuf]| settled_copies(op, created);
        self.tags.done(op, result, undo, copies);
    }

    fn verified(
        &self,
        settled: &SettledOp,
        remote: bool,
        result: Result<OpOutcome, ShellError>,
        undo: Option<&Undo>,
        progress: &Arc<OpProgress>,
    ) -> Result<OpOutcome, ShellError> {
        if self.verify
            && !remote
            && matches!(settled.op, FileOp::Copy { .. })
            && matches!(result, Ok(OpOutcome::Done))
            && let Some(Undo::Remove(created)) = undo
            && let Err(failed) = verify_copies(settled_copies(settled, created), progress)
        {
            return Err(failed);
        }
        result
    }

    fn run_settled(
        &self,
        settled: &SettledOp,
        progress: &Arc<OpProgress>,
    ) -> (Result<OpOutcome, ShellError>, Option<Undo>) {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let turn = match self.op_turn(&settled.op, progress) {
                Ok(turn) => turn,
                Err(outcome) => return (Ok(outcome), None),
            };
            turn.makes(settled);
            let remote = op_paths(&settled.op).iter().any(|p| off_disk(p));
            let (result, undo) = self.shell.file_op_settled(settled, self.owner, progress);
            self.tell_tags(settled, &result, undo.as_ref());
            let result = self.verified(settled, remote, result, undo.as_ref(), progress);
            (result, undo)
        }))
        .unwrap_or_else(|_| (Err(job_crashed()), None))
    }

    pub(super) fn run_elevated(
        &self,
        op: &FileOp,
        progress: &Arc<OpProgress>,
        names: &Names,
    ) -> (Result<OpOutcome, ShellError>, Option<Vec<Arc<str>>>) {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let turn = match self.op_turn(op, progress) {
                Ok(turn) => turn,
                Err(outcome) => return (Ok(outcome), None),
            };
            let settled = match names {
                Names::Placed(settled) => {
                    remove_empty_starts(settled);
                    (**settled).clone()
                }
                Names::Ask(earlier) if matches!(op, FileOp::Copy { .. } | FileOp::Move { .. }) => {
                    match self.settle(op, progress, earlier) {
                        Ok(settled) => settled,
                        Err(outcome) => return (Ok(outcome), None),
                    }
                }
                Names::Ask(_) => SettledOp::plain(op.clone()),
            };
            turn.makes(&settled);
            let result = self.shell.file_op_elevated(&settled, self.owner, progress);
            self.tell_tags(&settled, &result, None);
            (result, Some(landed(&settled, &[])))
        }))
        .unwrap_or_else(|_| (Err(job_crashed()), None))
    }

    pub(super) fn move_in(
        &self,
        op: &FileOp,
        progress: &Arc<OpProgress>,
    ) -> Result<OpOutcome, ShellError> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let settled = match self.settle(op, progress, &[]) {
                Ok(settled) => settled,
                Err(outcome) => return Ok(outcome),
            };
            let (result, undo) = self.shell.file_op_settled(&settled, self.owner, progress);
            self.tell_tags(&settled, &result, undo.as_ref());
            result
        }))
        .unwrap_or_else(|_| Err(job_crashed()))
    }

    fn unmake_folder(&self, folder: &Path) -> Result<(), ShellError> {
        if !in_archive(folder) {
            return std::fs::remove_dir(folder).map_err(ShellError::from);
        }
        let made = Undo::Remove(vec![folder.to_path_buf()]);
        self.shell.undo(&made, self.owner).map(drop)
    }

    fn make_folder_again(&self, folder: &Path) {
        if !in_archive(folder) {
            let _ = std::fs::create_dir(folder);
            return;
        }
        let (Some(parent), Some(name)) = (folder.parent(), folder.file_name()) else {
            return;
        };
        let op = FileOp::NewFolder {
            parent: parent.to_path_buf(),
            name: name.to_string_lossy().into_owned(),
        };
        if let Err(e) = self.shell.file_op_undoable(&op, self.owner).0 {
            log::info!("redo: {} isn't made again: {e}", folder.display());
        }
    }

    fn undo(&self, undo: &Undo, progress: &Arc<OpProgress>) -> Result<OpOutcome, ShellError> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let drives = self.drives(&crate::op_queue::undo_paths(undo));
            let sources: Vec<PathBuf> = match undo {
                Undo::PutBack(items) => items.iter().map(|i| PathBuf::from(&i.now)).collect(),
                Undo::Remove(_) => Vec::new(),
            };
            let claim = crate::op_queue::Claim::of_undo(undo, drives);
            let _turn = match self.turn(claim, &sources, progress) {
                Ok(turn) => turn,
                Err(outcome) => return Ok(outcome),
            };
            let result = self.shell.undo_tracked(undo, self.owner, progress);
            self.tags.undone(undo, &result);
            result
        }))
        .unwrap_or_else(|_| Err(job_crashed()))
    }
}

fn stage_and_move_virtual(
    drop: crate::platform::VirtualDrop,
    dest: PathBuf,
    env: &JobEnv,
    progress: &Arc<OpProgress>,
    follow: &mut OpFollowUp,
) -> Result<OpOutcome, ShellError> {
    match super::new_drop_folder() {
        Err(e) => Err(e.into()),
        Ok(stage) => {
            let result = move_virtual_drop(drop, &stage, dest, env, progress, follow);
            if !follow.handed_off {
                let _ = std::fs::remove_dir_all(&stage);
            }
            result
        }
    }
}

fn move_virtual_drop(
    mut drop: crate::platform::VirtualDrop,
    stage: &Path,
    dest: PathBuf,
    env: &JobEnv,
    progress: &Arc<OpProgress>,
    follow: &mut OpFollowUp,
) -> Result<OpOutcome, ShellError> {
    use std::sync::atomic::Ordering;
    let feedback = drop.feedback();
    let extracted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        drop.extract(stage, progress)
    }))
    .map_err(|_panic| job_crashed())?;
    if extracted.cancelled {
        return Ok(OpOutcome::Cancelled);
    }
    if extracted.top.is_empty() {
        return extracted
            .failed
            .map_or(Ok(OpOutcome::Done), |e| Err(ShellError::from(e)));
    }
    follow.arrive = Some((
        dest.clone(),
        extracted
            .top
            .iter()
            .filter_map(|p| p.file_name())
            .map(|n| Arc::from(n.to_string_lossy().as_ref()))
            .collect(),
    ));
    progress.reset_work();
    let written = progress.done.swap(0, Ordering::Relaxed);
    let op = FileOp::Move {
        sources: extracted.top,
        dest,
    };
    let ran = crate::platform::sys::run_on_file_op_thread(|| env.run(&op, progress));
    let (result, undo, handed_off, landed, _) =
        ran.unwrap_or_else(|err| (Err(err.into()), None, false, None, None));
    if matches!(result, Ok(OpOutcome::Done)) {
        progress.done.store(written, Ordering::Relaxed);
        if extracted.failed.is_none()
            && let Some(feedback) = feedback
        {
            feedback.copied();
        }
    }
    if let (Some(names), Some((_, arrive))) = (landed, follow.arrive.as_mut()) {
        *arrive = names;
    }
    follow.handed_off = handed_off;
    follow.undo = undo.map(|undo| match undo {
        Undo::PutBack(items) => Undo::Remove(
            items
                .into_iter()
                .map(|item| PathBuf::from(item.now))
                .collect(),
        ),
        removed @ Undo::Remove(_) => removed,
    });
    match (result, extracted.failed) {
        (Ok(OpOutcome::Done), Some(failed)) => Err(failed.into()),
        (result, _) => result,
    }
}

pub(crate) fn still_busy(path: PathBuf) -> ItemFailure {
    ItemFailure::new(
        path,
        arke_core::failure::FailReason::StillBusy,
        String::new(),
    )
}

fn job_crashed() -> ShellError {
    std::io::Error::other(t!("ops.crashed").into_owned()).into()
}

pub(crate) fn retry_of(op: &FileOp, error: &ShellError) -> Option<FileOp> {
    use arke_core::failure::FailReason;
    let ShellError::Items { failed } = error else {
        return None;
    };
    let FileOp::Delete { paths, recycle } = op else {
        return None;
    };
    let again: Vec<PathBuf> = failed
        .iter()
        .filter(|f| {
            !matches!(
                f.reason,
                FailReason::BadName
                    | FailReason::BadNameInside
                    | FailReason::NoRecycleBin
                    | FailReason::TooBigForBin
                    | FailReason::PathTooLong
                    | FailReason::NameTooLong
                    | FailReason::Gone
            )
        })
        .map(|f| f.path.clone())
        .collect();
    let paths = arke_core::failure::retry_targets(paths, &again);
    (!paths.is_empty()).then_some(FileOp::Delete {
        paths,
        recycle: *recycle,
    })
}

fn kept_from_bin(failure: &crate::shell::ItemFailure) -> Option<super::confirm::NoBinWhy> {
    use arke_core::failure::FailReason;
    match failure.reason {
        FailReason::TooBigForBin => Some(super::confirm::NoBinWhy::TooBig),
        FailReason::NoRecycleBin => Some(super::confirm::NoBinWhy::NoBin),
        _ => None,
    }
}

fn reruns(rerun: &SettledOp, failure: &crate::shell::ItemFailure) -> bool {
    failure.reason == arke_core::failure::FailReason::PropertiesLost
        && rerun.items.iter().any(|item| {
            arke_core::path::is_within(&arke_core::path::unverbatim(&failure.path), &item.source)
        })
}

pub(crate) fn lossy_rerun(
    settled: &SettledOp,
    failed: &[crate::shell::ItemFailure],
) -> Option<SettledOp> {
    use arke_core::failure::FailReason;
    let lost: Vec<PathBuf> = failed
        .iter()
        .filter(|f| f.reason == FailReason::PropertiesLost)
        .map(|f| arke_core::path::unverbatim(&f.path))
        .collect();
    Some(SettledOp {
        drop_properties: true,
        ..rerun_of(settled, &lost)?
    })
}

pub(crate) fn denied_rerun(settled: &SettledOp, failed: &[ItemFailure]) -> Option<SettledOp> {
    use arke_core::failure::FailReason;
    use arke_core::path::key as path_key;
    let (FileOp::Copy { sources, .. } | FileOp::Move { sources, .. }) = &settled.op else {
        return None;
    };
    let denied: Vec<PathBuf> = failed
        .iter()
        .filter(|f| f.reason == FailReason::AccessDenied)
        .map(|f| source_of(settled, &arke_core::path::unverbatim(&f.path)))
        .collect();
    let rerun = rerun_of(settled, &denied)?;
    let handed: HashSet<String> = sources.iter().map(|s| path_key(s)).collect();
    rerun
        .items
        .iter()
        .any(|item| !handed.contains(&path_key(&item.source)))
        .then_some(rerun)
}

fn source_of(settled: &SettledOp, path: &Path) -> PathBuf {
    use arke_core::path::is_within;
    let items = &settled.items;
    if items.iter().any(|item| is_within(path, &item.source)) {
        return path.to_path_buf();
    }
    if path.parent().is_none_or(|p| p.as_os_str().is_empty()) {
        let named = |item: &&Placed| {
            item.source
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(path.as_os_str()))
        };
        return items
            .iter()
            .find(named)
            .map_or_else(|| path.to_path_buf(), |item| item.source.clone());
    }
    items
        .iter()
        .find_map(|item| {
            let target = item.target().filter(|target| is_within(path, target))?;
            let inside = path.components().skip(target.components().count());
            Some(inside.fold(item.source.clone(), |at, part| at.join(part)))
        })
        .unwrap_or_else(|| path.to_path_buf())
}

fn remove_empty_starts(settled: &SettledOp) {
    let targets = settled
        .items
        .iter()
        .filter(|item| item.landing == Landing::Free)
        .filter_map(Placed::target);
    for target in targets.filter(|target| !off_disk(target)) {
        if std::fs::symlink_metadata(&target).is_ok_and(|found| found.is_dir()) {
            let _ = std::fs::remove_dir(&target);
        }
    }
}

fn rerun_of(settled: &SettledOp, lost: &[PathBuf]) -> Option<SettledOp> {
    use arke_core::path::{is_within, key as path_key};
    let (FileOp::Copy { dest, .. } | FileOp::Move { dest, .. }) = &settled.op else {
        return None;
    };
    let is_move = settled.is_move();
    let mut items: Vec<Placed> = Vec::new();
    let mut emptied: Vec<PathBuf> = Vec::new();
    let mut placed_keys = HashSet::new();
    for path in lost {
        let key = path_key(path);
        if !placed_keys.insert(key.clone())
            || lost
                .iter()
                .any(|other| path_key(other) != key && is_within(path, other))
        {
            continue;
        }
        let placed = if let Some(item) = settled
            .items
            .iter()
            .find(|item| path_key(&item.source) == key)
        {
            item.clone()
        } else {
            let Some(item) = settled
                .items
                .iter()
                .find(|item| is_within(path, &item.source))
            else {
                continue;
            };
            let Some(target) = item.target() else {
                continue;
            };
            let depth = item.source.components().count();
            let rel: PathBuf = path.components().skip(depth).collect();
            let Some(folder) = target.join(rel).parent().map(Path::to_path_buf) else {
                continue;
            };
            if is_move {
                emptied.extend(
                    path.ancestors()
                        .skip(1)
                        .take_while(|dir| is_within(dir, &item.source))
                        .map(Path::to_path_buf),
                );
            }
            Placed {
                source: path.clone(),
                folder,
                landing: Landing::Free,
            }
        };
        if is_move {
            emptied.extend(
                settled
                    .emptied
                    .iter()
                    .filter(|dir| is_within(path, dir))
                    .cloned(),
            );
        }
        items.push(placed);
    }
    if items.is_empty() {
        return None;
    }
    emptied.sort_by_key(|dir| std::cmp::Reverse(dir.components().count()));
    let mut seen = HashSet::new();
    emptied.retain(|dir| seen.insert(path_key(dir)));
    let sources: Vec<PathBuf> = items.iter().map(|item| item.source.clone()).collect();
    let dest = dest.clone();
    let op = if is_move {
        FileOp::Move { sources, dest }
    } else {
        FileOp::Copy { sources, dest }
    };
    Some(SettledOp {
        op,
        items,
        replaced: settled.replaced.clone(),
        emptied,
        drop_properties: false,
    })
}

pub(crate) struct PropertiesAsk {
    pub(crate) rerun: SettledOp,
    pub(crate) failed: Vec<crate::shell::ItemFailure>,
    dest: Option<PathBuf>,
}

const CHANGE_NOTICE_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

impl Explorer {
    fn expect_change_notice(&mut self, cx: &mut Context<Self>) {
        let Some(model) = self.model.as_ref() else {
            return;
        };
        let (generation, version) = (model.generation, model.version);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CHANGE_NOTICE_WAIT).await;
            let _ = this.update(cx, |this, cx| {
                let Some(model) = this.model.as_ref() else {
                    return;
                };
                if model.generation == generation && model.version == version {
                    log::info!(
                        "no change notice for {} after an operation there: listing it again",
                        model.path.display()
                    );
                    this.reload(cx);
                }
            });
        })
        .detach();
    }
}

fn sends_no_changes(path: &Path) -> bool {
    arke_core::remote::is_remote(path) || arke_core::net::is_wsl(&holding_file(path))
}

pub(crate) fn removed_paths(op: &FileOp, result: &Result<OpOutcome, ShellError>) -> Vec<PathBuf> {
    let (FileOp::Delete { paths, .. } | FileOp::Move { sources: paths, .. }) = op else {
        return Vec::new();
    };
    match result {
        Ok(OpOutcome::Done) => paths.clone(),
        Err(ShellError::Items { failed }) => paths
            .iter()
            .filter(|p| {
                !failed
                    .iter()
                    .any(|f| arke_core::path::is_within(&f.path, p))
            })
            .cloned()
            .collect(),
        _ => Vec::new(),
    }
}

fn renamed_paths(
    op: &FileOp,
    undo: Option<&Undo>,
    result: &Result<OpOutcome, ShellError>,
) -> Vec<(PathBuf, PathBuf)> {
    let asked = match op {
        FileOp::Rename { path, new_name } => vec![(path.clone(), path.with_file_name(new_name))],
        FileOp::RenameMany { items } => items
            .iter()
            .map(|(path, new_name)| (path.clone(), path.with_file_name(new_name)))
            .collect(),
        _ => return Vec::new(),
    };
    match undo {
        Some(undo) => renames_undone(undo)
            .into_iter()
            .map(|(now, before)| (before, now))
            .collect(),
        None if matches!(result, Ok(OpOutcome::Done)) => asked,
        None => Vec::new(),
    }
}

fn failure_log(
    verb: &str,
    error: &ShellError,
    op: Option<&FileOp>,
    ran: &[&str],
    drive_type: impl Fn(char) -> u32,
) -> String {
    use arke_core::failure::FailReason;
    use arke_platform::op_summary::{PathKind, failure_line, path_kind};
    let known = std::cell::RefCell::new(Vec::<(char, u32)>::new());
    let drive = |letter: char| {
        let cached = known
            .borrow()
            .iter()
            .find(|(l, _)| *l == letter)
            .map(|(_, kind)| *kind);
        if let Some(kind) = cached {
            return kind;
        }
        let kind = drive_type(letter);
        known.borrow_mut().push((letter, kind));
        kind
    };
    let place = op
        .and_then(|op| match op {
            FileOp::Copy { dest, .. } | FileOp::Move { dest, .. } => Some(dest.clone()),
            other => op_paths(other).into_iter().next(),
        })
        .map_or(PathKind::Unknown, |path| path_kind(&path, drive));
    let mut causes: Vec<(Option<u32>, FailReason, PathKind)> = match error {
        ShellError::Items { failed } | ShellError::Stopped { failed, .. } => failed
            .iter()
            .map(|f| (f.code, f.reason, path_kind(&f.path, drive)))
            .collect(),
        ShellError::Os(e) => vec![(Some(e.code().cast_unsigned()), FailReason::Other, place)],
        ShellError::Path { path, source } => vec![(
            Some(source.code().cast_unsigned()),
            FailReason::Other,
            path_kind(path, drive),
        )],
        ShellError::Io(e) => vec![(
            e.raw_os_error().map(i32::cast_unsigned),
            arke_core::failure::from_io(e),
            place,
        )],
        _ => Vec::new(),
    };
    if causes.is_empty() {
        causes.push((None, FailReason::Other, place));
    }
    failure_line(verb, &causes, ran)
}

fn op_paths(op: &FileOp) -> Vec<PathBuf> {
    match op {
        FileOp::Copy { sources, dest } | FileOp::Move { sources, dest } => sources
            .iter()
            .chain(std::iter::once(dest))
            .cloned()
            .collect(),
        FileOp::Delete { paths, .. } => paths.clone(),
        FileOp::Rename { path, .. } => vec![path.clone()],
        FileOp::RenameMany { items } => items.iter().map(|(p, _)| p.clone()).collect(),
        FileOp::NewFolder { parent, .. } | FileOp::NewFile { parent, .. } => vec![parent.clone()],
    }
}

fn admin_paths(op: &FileOp) -> Vec<PathBuf> {
    let mut paths = op_paths(op);
    let dest = match op {
        FileOp::Copy { dest, .. } => Some(dest),
        FileOp::Move { sources, dest } if sources.iter().all(|p| in_archive(p)) => Some(dest),
        _ => None,
    };
    if let Some(dest) = dest {
        paths.retain(|path| path == dest || !in_archive(path));
    }
    paths
}

pub(crate) fn pair_copies(
    sources: &[PathBuf],
    dest: &Path,
    created: &[PathBuf],
) -> Vec<(PathBuf, Option<PathBuf>)> {
    let folder = arke_core::path::key;
    let dest = folder(dest);
    let top: Vec<&PathBuf> = created
        .iter()
        .filter(|c| c.parent().is_some_and(|p| folder(p) == dest))
        .collect();
    if top.len() == sources.len() {
        return sources
            .iter()
            .cloned()
            .zip(top.into_iter().cloned().map(Some))
            .collect();
    }
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    sources
        .iter()
        .map(|source| {
            let copy = top
                .iter()
                .find(|c| name(c) == name(source))
                .map(|c| (*c).clone());
            (source.clone(), copy)
        })
        .collect()
}

fn verify_copies(
    pairs: Vec<(PathBuf, Option<PathBuf>)>,
    progress: &OpProgress,
) -> Result<(), ShellError> {
    use arke_core::verify::Problem;
    use std::sync::atomic::Ordering;
    progress.verifying.store(true, Ordering::Relaxed);
    progress.set_work(arke_platform::types::Work {
        done: 0,
        total: progress.bytes_total.load(Ordering::Relaxed),
        in_bytes: true,
    });
    let mut failed = Vec::new();
    let count = pairs.len();
    for (source, copy) in pairs {
        let Some(copy) = copy else {
            let name = source
                .file_name()
                .map_or_default(|n| n.to_string_lossy().into_owned());
            failed.push(t!("verify.reason_missing", name = name).into_owned());
            continue;
        };
        let found = arke_core::verify::compare(&source, &copy, &progress.cancel, &mut |n| {
            progress.add_work_done(n);
            progress.wait_if_paused();
        });
        for mismatch in found {
            let name = mismatch.path.display().to_string();
            failed.push(
                match mismatch.problem {
                    Problem::Missing => t!("verify.reason_missing", name = name),
                    Problem::Size => t!("verify.reason_size", name = name),
                    Problem::Content => t!("verify.reason_content", name = name),
                    Problem::Unreadable(why) => {
                        t!("verify.reason_unreadable", name = name, error = why)
                    }
                }
                .into_owned(),
            );
        }
    }
    progress.verifying.store(false, Ordering::Relaxed);
    if failed.is_empty() {
        log::info!("verified {count} copies");
        Ok(())
    } else {
        log::warn!("verify after copy: {} items differ", failed.len());
        Err(ShellError::Verify { failed })
    }
}

fn external_copy(line: &str) -> Option<crate::external::Command> {
    match crate::external::Command::parse(line, crate::external::Use::Copy)? {
        Ok(program) => Some(program),
        Err(err) => {
            log::warn!("the external copy program setting can't be used, copying in Arke: {err}");
            None
        }
    }
}

impl Explorer {
    pub(super) fn job_env(&self, transfer: bool, cx: &mut App) -> JobEnv {
        let tags = crate::tags::Follower::of(cx);
        let settings = &crate::settings::SettingsStore::global(cx).read(cx).settings;
        JobEnv {
            shell: Arc::clone(&self.services.shell),
            fs: Arc::clone(&self.services.fs),
            asks: self.events_tx.clone(),
            owner: self.owner,
            serialize: settings.queue_same_drive,
            verify: settings.verify_copies,
            external_copy: transfer
                .then(|| external_copy(&settings.external_copy))
                .flatten(),
            merged: None,
            tags,
        }
    }

    pub(crate) fn owner_from(window: &Window) -> Option<WindowRef> {
        crate::shell::window_ref(window)
    }

    pub(super) fn selected_targets(&self) -> Vec<(PathBuf, Arc<str>)> {
        if self.search.mode {
            return self
                .selected_hits()
                .into_iter()
                .map(|(path, hit)| (path, Arc::clone(&hit.entry.name)))
                .collect();
        }
        if let Some((model, picked)) = self.level_pick() {
            return vec![(model.path.join(&*picked.name), Arc::clone(&picked.name))];
        }
        let (Some(model), Some(view)) = (self.model.as_ref(), self.view()) else {
            return Vec::new();
        };
        view.iter()
            .filter(|e| self.selection.contains(&e.name))
            .map(|e| (model.path.join(&*e.name), Arc::clone(&e.name)))
            .collect()
    }

    #[cfg(target_family = "wasm")]
    pub(crate) fn selected_paths(&self, most: usize) -> Vec<PathBuf> {
        let targets = self.selected_targets();
        targets
            .into_iter()
            .take(most)
            .map(|(path, _)| path)
            .collect()
    }


    pub(super) fn copy_to_peer(
        &mut self,
        _: &super::CopyToPeer,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pane.peer.is_some() {
            self.transfer_to_peer(false, cx);
        } else {
            cx.propagate();
        }
    }

    pub(super) fn move_to_peer(
        &mut self,
        _: &super::MoveToPeer,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pane.peer.is_some() {
            self.transfer_to_peer(true, cx);
        } else {
            cx.propagate();
        }
    }

    pub(crate) fn transfer_to_peer(&mut self, is_move: bool, cx: &mut Context<Self>) {
        let Some(dest) = self.pane.peer.clone() else {
            return;
        };
        let sources: Vec<PathBuf> = self
            .selected_targets()
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        if !sources.is_empty() && sources.iter().all(|p| p.parent() == Some(dest.as_path())) {
            self.notice.text = Some(t!("ops.same_folder").into_owned());
            cx.notify();
            return;
        }
        self.transfer_paths(sources, dest, is_move, cx);
    }

    pub(crate) fn run_transfer(
        &mut self,
        sources: Vec<PathBuf>,
        dest: PathBuf,
        is_move: bool,
        cx: &mut Context<Self>,
    ) {
        self.run_transfer_with(sources, dest, is_move, Writable::default(), cx);
    }

    pub(super) fn run_told_transfer(
        &mut self,
        sources: Vec<PathBuf>,
        dest: PathBuf,
        is_move: bool,
        cx: &mut Context<Self>,
    ) {
        let job = self.run_transfer_with(sources, dest, is_move, Writable::default(), cx);
        if let Some(job) = job {
            crate::op_center::OpCenter::tell_end(cx, job);
        }
    }

    pub(super) fn run_dropped_copy(
        &mut self,
        sources: Vec<PathBuf>,
        dest: PathBuf,
        writable: Writable,
        cx: &mut Context<Self>,
    ) {
        self.run_transfer_with(sources, dest, false, writable, cx);
    }

    fn run_transfer_with(
        &mut self,
        sources: Vec<PathBuf>,
        dest: PathBuf,
        is_move: bool,
        writable: Writable,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let touched = Some(dest.clone());
        let names: Vec<Arc<str>> = sources
            .iter()
            .filter_map(|p| p.file_name())
            .map(|n| Arc::from(n.to_string_lossy().as_ref()))
            .collect();
        let arrive = Some((dest.clone(), names));
        let op = if is_move {
            FileOp::Move { sources, dest }
        } else {
            FileOp::Copy { sources, dest }
        };
        let env = self.job_env(true, cx);
        let tx = self.events_tx.clone();
        self.running.start();
        let (job, progress) = self.track_op(op.verb(), op.subject(), true, cx);
        spawn_thread("transfer", move || {
            let verb = op.verb();
            let sources: &[PathBuf] = match &op {
                FileOp::Copy { sources, .. } | FileOp::Move { sources, .. } => sources,
                _ => &[],
            };
            let dropped = super::dnd::settle(sources, &progress);
            let (result, undo, handed_off, landed, reruns) = if dropped.is_some() {
                env.run(&op, &progress)
            } else {
                (Ok(OpOutcome::Cancelled), None, false, None, None)
            };
            let result = match (dropped, &landed, &arrive) {
                (Some(dropped), Some(names), Some((dest, _))) if !handed_off => {
                    dropped.checked(result, sources, dest, names)
                }
                _ => result,
            };
            if !writable.is_empty()
                && matches!(result, Ok(OpOutcome::Done))
                && let (Some(names), Some((dest, _))) = (&landed, &arrive)
            {
                writable.unlock_copies(dest, names);
            }
            let arrive = match (landed, arrive) {
                (Some(names), Some((dir, _))) => Some((dir, names)),
                (_, arrive) => arrive,
            };
            deliver(
                &tx,
                AppEvent::OpFinished {
                    verb,
                    result,
                    follow: Box::new(OpFollowUp {
                        undo,
                        job,
                        op: Some(Box::new(op)),
                        handed_off,
                        touched,
                        arrive,
                        reruns,
                        ..OpFollowUp::default()
                    }),
                },
            );
        });
        cx.notify();
        job
    }

    pub(crate) fn drop_virtual_files(
        &mut self,
        drop: crate::platform::VirtualDrop,
        dest: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let env = self.job_env(true, cx);
        let tx = self.events_tx.clone();
        self.running.start();
        let (job, progress) = self.track_op("op.copy", drop.subject(), true, cx);
        spawn_thread("virtual drop", move || {
            let _com = crate::platform::sys::drop_thread();
            let mut follow = OpFollowUp {
                job,
                touched: Some(dest.clone()),
                ..OpFollowUp::default()
            };
            let result = stage_and_move_virtual(drop, dest, &env, &progress, &mut follow);
            deliver(
                &tx,
                AppEvent::OpFinished {
                    verb: "op.copy",
                    result,
                    follow: Box::new(follow),
                },
            );
        });
        cx.notify();
    }


    pub(crate) fn delete_files(
        &mut self,
        _: &DeleteFiles,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.delete(true, window, cx);
    }

    pub(super) fn delete_permanently(
        &mut self,
        _: &DeletePermanently,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.delete(false, window, cx);
    }

    fn delete(&mut self, recycle: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.shows_shelf() {
            self.take_selected_off_shelf(cx);
            return;
        }
        let targets = self.selected_targets();
        if targets.is_empty() {
            return;
        }
        let (paths, names): (Vec<_>, Vec<_>) = targets.into_iter().unzip();
        let here = !self.search.mode && self.level_pick().is_none();
        let reselect = here.then(|| {
            let ix = self.place_once_gone(&names);
            (names, ix)
        });
        self.delete_paths(paths, recycle, reselect, window, cx);
    }

    fn place_once_gone(&self, names: &[Arc<str>]) -> usize {
        let Some(view) = self.view() else {
            return 0;
        };
        let gone: HashSet<&str> = names.iter().map(|n| &**n).collect();
        let goes = |name: &str| {
            std::iter::successors(Some(name), |n| arke_core::tree::parent(n))
                .any(|n| gone.contains(n))
        };
        let cursor = self
            .cursor
            .or_else(|| view.iter().rposition(|e| gone.contains(&*e.name)))
            .unwrap_or(0);
        view.iter().take(cursor).filter(|e| !goes(&e.name)).count()
    }

    pub(crate) fn delete_dropped(
        &mut self,
        paths: Vec<PathBuf>,
        recycle: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        !paths.is_empty() && self.delete_paths(paths, recycle, None, window, cx)
    }

    fn delete_paths(
        &mut self,
        paths: Vec<PathBuf>,
        recycle: bool,
        reselect: Option<(Vec<Arc<str>>, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if paths.iter().any(|p| self.refused_in_archive(p, cx)) {
            return false;
        }
        let recycle = recycle && !paths.iter().any(|p| off_disk(p));
        let follow = OpFollowUp {
            dest: self.current_path().map(PathBuf::from),
            deleted: reselect,
            announce: recycle.then_some(Announce::Recycled(paths.len())),
            ..OpFollowUp::default()
        };
        let ask = recycle
            && crate::settings::SettingsStore::global(cx)
                .read(cx)
                .settings
                .confirm_recycle;
        let (paths, no_bin): (Vec<PathBuf>, Vec<PathBuf>) = if recycle {
            let shell = Arc::clone(&self.services.shell);
            split_by_recycle_bin(paths, |p| shell.has_recycle_bin(p))
        } else {
            (paths, Vec::new())
        };
        if !no_bin.is_empty() {
            self.ask_no_recycle_bin(
                paths,
                no_bin,
                super::confirm::NoBinWhy::NoBin,
                follow,
                window,
                cx,
            );
        } else if !recycle {
            self.ask_delete_permanently(paths, follow, window, cx);
        } else if ask {
            self.ask_recycle(paths, follow, window, cx);
        } else {
            self.run_op(FileOp::Delete { paths, recycle }, follow, cx);
            return true;
        }
        false
    }

    pub(super) fn try_reselect_after_delete(&mut self) {
        let Some((names, ix)) = &self.awaited.reselect else {
            return;
        };
        let Some(view) = self.view() else { return };
        if names.iter().any(|n| view.iter().any(|e| e.name == *n)) {
            return;
        }
        let ix = *ix;
        self.awaited.reselect = None;
        let on_screen = self
            .skip_collapsed(ix, true)
            .or_else(|| self.skip_collapsed(ix, false));
        if let Some(ix) = on_screen {
            self.selection.select_only(&view, ix);
            self.cursor = Some(ix);
            if self.photos_active() {
                self.photo_keep_in_sight(ix);
            } else {
                self.scroll_to_index(ix, ScrollStrategy::Nearest);
            }
        }
    }


    fn track_op(
        &mut self,
        verb: &'static str,
        subject: Option<(String, usize)>,
        listed: bool,
        cx: &mut Context<Self>,
    ) -> (Option<u64>, Arc<crate::shell::OpProgress>) {
        let (job, progress) = if listed {
            let (id, progress) = crate::op_center::OpCenter::begin(cx, verb, subject);
            (Some(id), progress)
        } else {
            (None, Arc::new(crate::shell::OpProgress::default()))
        };
        self.running.show(Arc::clone(&progress), verb);
        (job, progress)
    }

    pub(crate) fn follow_drop_copies(
        subject: Option<(String, usize)>,
        told: flume::Receiver<crate::remote_shell::DropCopy>,
        cx: &mut Context<Self>,
    ) {
        use crate::remote_shell::DropCopy;
        const VERB: &str = "op.copy";
        cx.spawn(async move |this, cx| {
            let Ok(DropCopy::Started(progress)) = told.recv_async().await else {
                return;
            };
            let ended = Arc::clone(&progress);
            let Ok(job) = this.update(cx, |this, cx| {
                let shown = Arc::clone(&progress);
                let job = crate::op_center::OpCenter::begin_with(cx, VERB, subject, shown);
                this.running.start();
                this.running.show(progress, VERB);
                cx.notify();
                job
            }) else {
                return;
            };
            let Ok(DropCopy::Ended(result)) = told.recv_async().await else {
                return;
            };
            let left = this.update(cx, |this, cx| {
                this.running.finish(Some(&ended));
                crate::op_center::OpCenter::finish(cx, job, VERB, &result);
                if let Err(err) = &result {
                    this.show_op_failure(VERB, err, None, None, Some(job), cx);
                }
                cx.notify();
            });
            if left.is_err() {
                log::debug!("the pane a drop was downloaded for is gone");
            }
        })
        .detach();
    }

    fn show_op_failure(
        &mut self,
        verb: &'static str,
        error: &ShellError,
        op: Option<&FileOp>,
        denied: Option<SettledOp>,
        job: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        self.scroll_to_cursor = None;
        let ran = job.map(|id| crate::op_center::OpCenter::ran(cx, id));
        log::warn!(
            "{}",
            failure_log(
                verb,
                error,
                op,
                ran.as_deref().unwrap_or_default(),
                crate::platform::sys::drive_type
            )
        );
        let list = crate::shell::failure_list(error);
        if let (Some(job), Some(list)) = (job, list.clone()) {
            crate::op_center::OpCenter::set_failures(cx, job, list);
        }
        let placed = denied.map(Box::new);
        let elevate = match &placed {
            Some(placed) => op.map(|_| placed.op.clone()),
            None => op.and_then(|op| super::elevate::elevation_of(op, error)),
        }
        .filter(|op| self.services.shell.can_elevate(&admin_paths(op)));
        let rest;
        let (error, list) = match elevate {
            Some(elevate) => {
                let pane = cx.entity_id();
                match (job, op) {
                    (Some(job), Some(op)) => {
                        let done = crate::op_center::item_count(op)
                            .saturating_sub(super::elevate::failed_items(op, error));
                        crate::op_center::OpCenter::ask_admin(
                            cx, job, elevate, None, placed, done, pane,
                        );
                    }
                    _ => self.admin_ask = Some(elevate),
                }
                let Some(other) = super::elevate::other_failures(error) else {
                    return;
                };
                rest = other;
                (&rest, crate::shell::failure_list(&rest))
            }
            None => (error, list),
        };
        let retry = op.and_then(|op| retry_of(op, error));
        if let (Some(job), Some(op)) = (job, retry.clone()) {
            crate::op_center::OpCenter::set_retry(cx, job, op);
        }
        let summary = match (error, op) {
            (
                ShellError::Items { failed },
                Some(
                    FileOp::Delete { paths: roots, .. }
                    | FileOp::Copy { sources: roots, .. }
                    | FileOp::Move { sources: roots, .. },
                ),
            ) => crate::shell::items_failed_in(failed, roots),
            _ => error.to_string(),
        };
        let text = t!("ops.failed", op = t!(verb), error = summary).into_owned();
        self.error_failures = list.map(|list| (text.clone(), list));
        self.error = Some(text);
        self.error_action = retry.map(|op| super::ErrorAction::RetryOp(Box::new(op)));
        self.error_keys.take();
    }

    pub(crate) fn retry_op(&mut self, op: FileOp, cx: &mut Context<Self>) {
        self.error = None;
        self.error_action = None;
        let announce = match &op {
            FileOp::Delete {
                paths,
                recycle: true,
            } => Some(Announce::Recycled(paths.len())),
            _ => None,
        };
        let follow = OpFollowUp {
            dest: self.current_path().map(PathBuf::from),
            announce,
            ..OpFollowUp::default()
        };
        self.run_op(op, follow, cx);
    }

    pub(super) fn run_elevated(
        &mut self,
        op: FileOp,
        job: Option<(u64, Arc<crate::shell::OpProgress>)>,
        names: Names,
        cx: &mut Context<Self>,
    ) {
        let env = self.job_env(false, cx);
        let tx = self.events_tx.clone();
        self.running.start();
        self.notice.text = None;
        let verb = op.verb();
        let (job, progress) = match job {
            Some((id, progress)) => {
                self.running.show(Arc::clone(&progress), verb);
                (Some(id), progress)
            }
            None => self.track_op(verb, op.subject(), false, cx),
        };
        let dest = match &op {
            FileOp::Copy { dest, .. } | FileOp::Move { dest, .. } => Some(dest.clone()),
            _ => None,
        };
        let select = match &op {
            FileOp::Rename { new_name, .. } => vec![Arc::from(new_name.as_str())],
            FileOp::NewFolder { name, .. } | FileOp::NewFile { name, .. } => {
                vec![Arc::from(name.as_str())]
            }
            _ => Vec::new(),
        };
        let follow = OpFollowUp {
            dest: self.current_path().map(PathBuf::from),
            select,
            elevated: true,
            ..OpFollowUp::default()
        };
        spawn_thread("file-op-elevated", move || {
            let listening = super::bin_ask::listen(&op, &progress, &tx, &env.fs);
            let (result, landed) = env.run_elevated(&op, &progress, &names);
            let (follow, op) = follow.after_bin_ask(op, listening.answered(), &result);
            let refused = progress.refused.load(std::sync::atomic::Ordering::Relaxed);
            deliver(
                &tx,
                AppEvent::OpFinished {
                    verb,
                    result,
                    follow: Box::new(OpFollowUp {
                        job,
                        arrive: dest.zip(landed),
                        op: Some(Box::new(op)),
                        refused,
                        ..follow
                    }),
                },
            );
        });
        cx.notify();
    }

    pub(super) fn run_without_properties(&mut self, ask: PropertiesAsk, cx: &mut Context<Self>) {
        use arke_core::path::key as path_key;
        let PropertiesAsk { rerun, dest, .. } = ask;
        let env = self.job_env(false, cx);
        let tx = self.events_tx.clone();
        self.running.start();
        self.notice.text = None;
        let verb = rerun.op.verb();
        let (job, progress) = self.track_op(verb, rerun.op.subject(), true, cx);
        let plain = match &rerun.op {
            FileOp::Copy { dest: into, .. } | FileOp::Move { dest: into, .. } => {
                let into = path_key(into);
                rerun
                    .items
                    .iter()
                    .all(|i| i.landing == Landing::Free && path_key(&i.folder) == into)
            }
            _ => false,
        };
        let follow = OpFollowUp {
            dest,
            ..OpFollowUp::default()
        };
        spawn_thread("file-op-without-properties", move || {
            let (result, undo) = env.run_settled(&rerun, &progress);
            deliver(
                &tx,
                AppEvent::OpFinished {
                    verb,
                    result,
                    follow: Box::new(OpFollowUp {
                        undo,
                        job,
                        op: plain.then(|| Box::new(rerun.op)),
                        ..follow
                    }),
                },
            );
        });
        cx.notify();
    }

    pub(super) fn skip_without_properties(
        &mut self,
        failed: &[crate::shell::ItemFailure],
        cx: &mut Context<Self>,
    ) {
        let names: Vec<String> = failed
            .iter()
            .map(|f| super::confirm::item_name(&f.path))
            .collect();
        let text = match names.as_slice() {
            [] => return,
            [one] => t!("ops.lossy_skipped_one", name = one.as_str()),
            many => t!(
                "ops.lossy_skipped_many",
                count = arke_core::format::format_count(many.len()),
                names = super::confirm::some_names(many)
            ),
        };
        self.notice.text = Some(text.into_owned());
        cx.notify();
    }

    pub(crate) fn run_op(&mut self, op: FileOp, follow: OpFollowUp, cx: &mut Context<Self>) {
        let env = JobEnv {
            merged: follow.merged.clone(),
            ..self.job_env(false, cx)
        };
        let tx = self.events_tx.clone();
        self.running.start();
        self.notice.text = None;
        if let Some(deleted) = &follow.deleted {
            self.awaited.reselect = Some(deleted.clone());
        }
        let (job, progress) = self.track_op(op.verb(), op.subject(), op.listed(), cx);
        spawn_thread("file-op", move || {
            let (follow, op) = follow.around_unlisted(op, &*env.fs);
            if let Some(folder) = &follow.into_new {
                env.make_folder_again(folder);
            }
            let listening = super::bin_ask::listen(&op, &progress, &tx, &env.fs);
            let (result, undo, _, _, reruns) = env.run(&op, &progress);
            let (follow, op) = follow.after_bin_ask(op, listening.answered(), &result);
            let follow = follow.looked_after(&op, &result, &*env.fs);
            if let (Ok(OpOutcome::Done), Some(fill), FileOp::NewFile { parent, name }) =
                (&result, &follow.fill, &op)
                && let made = made_item(undo.as_ref(), &parent.join(name))
                && let Err(e) = env.shell.fill_new_file(&made, fill)
            {
                log::warn!("new {name}: not filled: {e}");
            }
            let for_good = &progress.deleted_for_good;
            let announce = follow
                .announce
                .filter(|_| !for_good.load(std::sync::atomic::Ordering::Relaxed));
            deliver(
                &tx,
                AppEvent::OpFinished {
                    verb: op.verb(),
                    result,
                    follow: Box::new(OpFollowUp {
                        undo,
                        job,
                        op: Some(Box::new(op)),
                        reruns,
                        announce,
                        ..follow
                    }),
                },
            );
        });
        cx.notify();
    }

    pub(crate) fn select_arrived(&mut self, names: Vec<Arc<str>>, cx: &mut Context<Self>) {
        self.selection = Selection::default();
        self.selection.select_names(names);
        self.scroll_to_cursor = Some(ScrollStrategy::Nearest);
        self.resolve_cursor();
        cx.notify();
    }

    pub(crate) fn needs_user(event: &AppEvent) -> bool {
        match event {
            AppEvent::ConflictAsk(_) | AppEvent::BinAsk(_) => true,
            AppEvent::OpFinished { result, follow, .. } => {
                (result.is_err() && !follow.refused) || !follow.purge.is_empty()
            }
            AppEvent::ExtractDone { result, .. } => result.is_err(),
            AppEvent::CompressDone { result, .. } => result.is_err(),
            _ => false,
        }
    }

    pub(crate) fn adopt(&mut self, event: AppEvent, opened: bool, cx: &mut Context<Self>) {
        let failed = !matches!(event, AppEvent::ConflictAsk(_) | AppEvent::BinAsk(_));
        let archive = match &event {
            AppEvent::ExtractDone { job, result, .. } => {
                result.as_ref().err().map(|e| (*job, "op.extract", e))
            }
            AppEvent::CompressDone { job, result, .. } => {
                result.as_ref().err().map(|e| (*job, "op.compress", e))
            }
            _ => None,
        };
        if let Some((job, verb, error)) = archive {
            let failure: Result<OpOutcome, _> = Err(error);
            crate::op_center::OpCenter::finish(cx, job, verb, &failure);
            self.error = Some(error.to_string());
            cx.notify();
        } else {
            if failed {
                self.running.start();
            }
            self.handle_event(event, cx);
        }
        if failed && opened {
            self.open_ops(cx);
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one place that settles every finished operation, outcome by outcome"
    )]
    pub(super) fn handle_op_finished(
        &mut self,
        verb: &'static str,
        result: Result<OpOutcome, crate::shell::ShellError>,
        mut follow: OpFollowUp,
        cx: &mut Context<Self>,
    ) {
        if follow.deleted.is_some() && !matches!(result, Ok(OpOutcome::Done)) {
            self.awaited.reselect = None;
        }
        let purge = (!follow.purge.is_empty()).then(|| {
            let paths = std::mem::take(&mut follow.purge);
            (paths, OpFollowUp::purge_part(&follow))
        });
        let ended = follow.job.and_then(|id| {
            crate::op_center::OpCenter::jobs(cx)
                .iter()
                .find(|job| job.id == id)
                .map(|job| Arc::clone(&job.progress))
        });
        self.running.finish(ended.as_ref());
        if follow.refused {
            match follow.job {
                Some(id) => crate::op_center::OpCenter::admin_refused(cx, id),
                None => self.admin_dialog_answered(true),
            }
            cx.notify();
            return;
        }
        if follow.elevated && follow.job.is_none() {
            self.admin_dialog_answered(false);
        }
        self.refresh_disk_space();
        if matches!(verb, "recycle.restore" | "op.recycle") {
            crate::recycle_bin::bin_changed(cx);
        }
        self.recheck_shelf(cx);
        if let Some(id) = follow.job {
            if let Some(subject) = follow.subject.clone() {
                crate::op_center::OpCenter::set_subject(cx, id, subject);
            }
            let nothing_fit = purge.is_some()
                && follow
                    .op
                    .as_deref()
                    .is_some_and(|op| crate::op_center::item_count(op) == 0);
            if nothing_fit {
                crate::op_center::OpCenter::forget(cx, id);
            } else {
                crate::op_center::OpCenter::finish(cx, id, verb, &result);
            }
        }
        let redo = follow
            .op
            .as_ref()
            .zip(follow.undo.as_ref())
            .and_then(|(op, undo)| crate::shell::redo_of(op, undo));
        let undo_id = follow
            .undo
            .clone()
            .map(|undo| UndoHistory::push(cx, verb, undo, redo, follow.redone.is_none()))
            .or_else(|| follow.restore.and_then(|restore| restore.record(cx)));
        if undo_id.is_some() && (follow.into_new.is_some() || follow.merged.is_some()) {
            UndoHistory::last_moved(cx, follow.into_new.clone(), follow.merged.clone());
        }
        if undo_id.is_none() && follow.merged_gone {
            UndoHistory::push_blocked(cx, verb);
        }
        if let (Some(job), Some(undo)) = (follow.job, undo_id) {
            crate::op_center::OpCenter::set_undo(cx, job, undo);
        }
        if let (Some((id, verb)), Err(ShellError::ChangedSince { .. })) = (follow.undoing, &result)
        {
            UndoHistory::block(cx, id, verb);
        }
        if let (Some(redo), Ok(OpOutcome::Done)) = (follow.redo.clone(), &result) {
            let (original, op) = *redo;
            let (into_new, merged) = (follow.into_new.clone(), follow.merged.clone());
            let redo_id = RedoStack::push(cx, original, Again::Op(op), into_new, merged);
            if let Some(job) = follow.job {
                crate::op_center::OpCenter::set_redo(cx, job, redo_id);
            }
        }
        if let (Some(announce), Ok(OpOutcome::Done)) = (follow.announce, &result) {
            let text = announce.text();
            self.notice.undo = undo_id.map(|id| (text.clone(), id));
            self.notice.text = Some(text);
        }
        self.finish_rename_in_flight(
            follow.op.as_deref(),
            matches!(result, Ok(OpOutcome::Done)),
            cx,
        );
        let renamed = match follow.op.as_deref() {
            Some(op) => renamed_paths(op, follow.undo.as_ref(), &result),
            None => renamed_back(follow.renamed_back, &result),
        };
        if !renamed.is_empty() {
            cx.defer(move |cx| crate::workspace::follow_own_renames(&renamed, cx));
        }
        let here = follow.dest.is_none() || follow.dest.as_deref() == self.current_path();
        let current = self.current_path().map(Path::to_path_buf);
        if let Some(folder) = current.filter(|p| sends_no_changes(p)) {
            self.reload(cx);
            cx.emit(super::ExplorerEvent::RemoteChanged(folder));
        } else if follow.dest.is_some() && here && matches!(result, Ok(OpOutcome::Done)) {
            self.expect_change_notice(cx);
        }
        if let Some(other) = follow
            .touched
            .clone()
            .filter(|p| sends_no_changes(p) && Some(p.as_path()) != self.current_path())
        {
            cx.emit(super::ExplorerEvent::RemoteChanged(other));
        }
        let arrived_in = follow.arrive.iter().map(|(dir, _)| dir);
        for dir in follow.undone_in.iter().chain(arrived_in) {
            cx.emit(super::ExplorerEvent::FolderRescanned(dir.clone()));
        }
        if let (Ok(OpOutcome::Done), false, Some((dir, names))) =
            (&result, follow.handed_off, follow.arrive)
            && !names.is_empty()
        {
            if self.current_path() == Some(dir.as_path()) {
                self.select_arrived(names, cx);
            } else {
                cx.emit(super::ExplorerEvent::Arrived { dir, names });
            }
        }
        if let Some(op) = follow.op.as_deref() {
            let mut gone = removed_paths(op, &result);
            gone.extend(follow.merged.clone().filter(|_| follow.merged_gone));
            self.forget_search_hits(&gone, cx);
            if !gone.is_empty() {
                cx.emit(super::ExplorerEvent::PathsGone(gone));
            }
        }
        let recycled = matches!(
            follow.op.as_deref(),
            Some(FileOp::Delete { recycle: true, .. })
        );
        let rename_again = follow.rename_again.take();
        let Reruns { lossy, denied } = follow.reruns.take().map_or_default(|reruns| *reruns);
        let failed_op = follow.op.as_deref().filter(|_| !follow.elevated);
        match result {
            Err(ShellError::Items { failed })
                if recycled && failed.iter().any(|f| kept_from_bin(f).is_some()) =>
            {
                use super::confirm::NoBinWhy;
                let why = if failed
                    .iter()
                    .any(|f| kept_from_bin(f) == Some(NoBinWhy::NoBin))
                {
                    NoBinWhy::NoBin
                } else {
                    NoBinWhy::TooBig
                };
                let (big, rest): (Vec<_>, Vec<_>) =
                    failed.into_iter().partition(|f| kept_from_bin(f).is_some());
                let purge_follow = OpFollowUp {
                    dest: follow.dest.clone(),
                    deleted: follow.deleted.clone(),
                    ..OpFollowUp::default()
                };
                let big = big.into_iter().map(|f| f.path);
                match &mut self.too_big_ask {
                    Some((waiting, _, asked)) => {
                        waiting.extend(big);
                        if why == NoBinWhy::NoBin {
                            *asked = why;
                        }
                    }
                    None => self.too_big_ask = Some((big.collect(), purge_follow, why)),
                }
                if rest.is_empty() {
                    self.scroll_to_cursor = None;
                } else {
                    let rest = ShellError::Items { failed: rest };
                    self.show_op_failure(verb, &rest, failed_op, None, follow.job, cx);
                }
            }
            Err(ShellError::Items { failed })
                if lossy
                    .as_ref()
                    .is_some_and(|rerun| failed.iter().any(|f| reruns(rerun, f))) =>
            {
                let (lost, rest): (Vec<_>, Vec<_>) = failed
                    .into_iter()
                    .partition(|f| lossy.as_ref().is_some_and(|rerun| reruns(rerun, f)));
                if let Some(rerun) = lossy {
                    self.properties_ask.push(PropertiesAsk {
                        rerun,
                        failed: lost,
                        dest: follow.dest.clone(),
                    });
                }
                if rest.is_empty() {
                    self.scroll_to_cursor = None;
                } else {
                    let rest = ShellError::Items { failed: rest };
                    self.show_op_failure(verb, &rest, failed_op, denied, follow.job, cx);
                }
            }
            Err(error) => {
                let again = rename_again
                    .filter(|_| here && !follow.elevated && name_can_be_retyped(&error));
                match (again, follow.instead, failed_op, follow.dest) {
                    (
                        Some(again),
                        Some(instead),
                        Some(FileOp::Rename { path, new_name }),
                        Some(folder),
                    ) => {
                        let taken = TakenName {
                            path: path.clone(),
                            name: new_name.clone(),
                            instead,
                            error,
                            folder,
                            again: *again,
                        };
                        self.ask_instead(taken, follow.job, cx);
                    }
                    (again, ..) => {
                        self.show_op_failure(verb, &error, failed_op, denied, follow.job, cx);
                        if let Some(again) = again {
                            self.awaited.rename_again = Some(*again);
                        }
                    }
                }
            }
            Ok(OpOutcome::Cancelled) => {
                self.scroll_to_cursor = None;
                self.notice.text = Some(t!("ops.cancelled", op = t!(verb)).into_owned());
            }
            Ok(OpOutcome::Done) if here => {
                let moved_on = follow.select_if_still
                    && !follow.select.iter().all(|n| self.selection.contains(n));
                if !follow.select.is_empty() && !moved_on {
                    self.selection = Selection::default();
                    self.selection.select_names(follow.select);
                    self.scroll_to_cursor = Some(ScrollStrategy::Nearest);
                }
                if let Some(rename) = follow.rename {
                    self.awaited.rename_when_appears = Some(rename);
                }
                if let Some(deleted) = follow.deleted {
                    self.selection.clear();
                    self.awaited.reselect = Some(deleted);
                    self.try_reselect_after_delete();
                }
                self.resolve_cursor();
            }
            Ok(OpOutcome::Done) => {}
        }
        if let Some((paths, follow)) = purge {
            let notice = self.notice.text.take();
            let op = FileOp::Delete {
                paths,
                recycle: false,
            };
            self.run_op(op, follow, cx);
            self.notice.text = notice;
        }
        cx.notify();
    }
}

pub(super) fn split_by_recycle_bin(
    paths: Vec<PathBuf>,
    has_bin: impl Fn(&Path) -> bool,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut roots: Vec<(OsString, bool)> = Vec::new();
    paths.into_iter().partition(|path| {
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return has_bin(path.as_path());
        };
        let root = prefix.as_os_str();
        if let Some(&(_, bin)) = roots.iter().find(|(r, _)| r.as_os_str() == root) {
            return bin;
        }
        let bin = has_bin(path.as_path());
        roots.push((root.to_os_string(), bin));
        bin
    })
}

fn made_item(undo: Option<&Undo>, asked: &Path) -> PathBuf {
    let made = match undo {
        Some(Undo::Remove(made)) => made.first(),
        _ => None,
    };
    made.map_or_else(|| asked.to_path_buf(), Clone::clone)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn a_failed_operation_leaves_one_line_without_names() {
        use arke_core::failure::FailReason;
        let failure = |path: &str, code: u32| {
            ItemFailure::new(PathBuf::from(path), FailReason::AccessDenied, String::new())
                .with_code(code)
        };
        let error = ShellError::Items {
            failed: vec![
                failure(r"C:\Users\bob\taxes.docx", 5),
                failure(r"C:\Users\bob\notes.txt", 5),
                failure(r"C:\Users\bob\todo.md", 5),
                failure(r"\\nas\share\photos\a.jpg", 53),
            ],
        };
        let op = FileOp::Copy {
            sources: vec![PathBuf::from(r"C:\Users\bob\taxes.docx")],
            dest: PathBuf::from(r"\\nas\share\photos"),
        };
        let line = failure_log(
            "op.copy",
            &error,
            Some(&op),
            &["fast copy", "copy engine"],
            |_| 3,
        );
        assert!(!line.contains('\n'), "{line}");
        for name in ["taxes", "bob", "photos", "nas", "share", "docx"] {
            assert!(!line.contains(name), "{name}: {line}");
        }
        assert!(line.contains("op.copy"), "{line}");
        assert!(line.contains("3x 5 access denied on local drive"), "{line}");
        assert!(
            line.contains("1x 53 network path lost on UNC path"),
            "{line}"
        );
        assert!(line.contains("fast copy + copy engine"), "{line}");
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "Windows drive letters")]
    fn the_recycle_bin_is_asked_about_once_per_drive() {
        let asked = std::cell::RefCell::new(Vec::new());
        let has_bin = |p: &Path| {
            asked.borrow_mut().push(p.to_path_buf());
            !p.starts_with(r"D:\") && !p.starts_with(r"\\server\share")
        };
        let paths: Vec<PathBuf> = [
            r"C:\a\1",
            r"D:\x",
            r"C:\a\2",
            r"\\server\share\y",
            r"D:\z",
            r"C:\b\3",
            "relative",
            r"\\server\share\w",
        ]
        .map(PathBuf::from)
        .into();
        let (bin, no_bin) = split_by_recycle_bin(paths, has_bin);
        assert_eq!(
            bin,
            [r"C:\a\1", r"C:\a\2", r"C:\b\3", "relative"].map(PathBuf::from)
        );
        assert_eq!(
            no_bin,
            [r"D:\x", r"\\server\share\y", r"D:\z", r"\\server\share\w"].map(PathBuf::from)
        );
        assert_eq!(
            asked.into_inner(),
            [r"C:\a\1", r"D:\x", r"\\server\share\y", "relative"].map(PathBuf::from),
            "once per drive or share, and for each path without one"
        );
    }

    #[test]
    fn copies_pair_with_their_sources_in_order_or_by_name() {
        let a = Path::new("a");
        let sources = [a.join("x.txt"), a.join("y")];
        let renamed = [a.join("x - Copy.txt"), a.join("y - Copy")];
        assert_eq!(
            pair_copies(&sources, a, &renamed),
            [
                (sources[0].clone(), Some(renamed[0].clone())),
                (sources[1].clone(), Some(renamed[1].clone())),
            ]
        );
        let b = Path::new("b");
        let partial = [b.join("X.TXT"), b.join("X.TXT").join("inner")];
        let b_slash = format!("b{}", std::path::MAIN_SEPARATOR);
        assert_eq!(
            pair_copies(&sources, Path::new(&b_slash), &partial),
            [
                (sources[0].clone(), Some(partial[0].clone())),
                (sources[1].clone(), None),
            ]
        );
    }

    fn failure(path: &str, reason: arke_core::failure::FailReason) -> crate::shell::ItemFailure {
        crate::shell::ItemFailure::new(PathBuf::from(path), reason, "Some reason".into())
    }

    #[test]
    fn retry_and_removed_items_after_a_partial_delete() {
        use arke_core::failure::FailReason;
        let t =
            |rel: &str| -> PathBuf { rel.split('/').fold(PathBuf::from("t"), |p, n| p.join(n)) };
        let at = |rel: &str| t(rel).to_string_lossy().into_owned();
        let paths: Vec<PathBuf> = ["a.txt", "dir", "ok.txt", "x."].map(t).to_vec();
        let op = FileOp::Delete {
            paths: paths.clone(),
            recycle: true,
        };
        let partial = || ShellError::Items {
            failed: vec![
                failure(&at("a.txt"), FailReason::InUse),
                failure(&at("dir/inner/held.txt"), FailReason::AccessDenied),
                failure(&at("x."), FailReason::BadName),
            ],
        };
        assert_eq!(
            retry_of(&op, &partial()),
            Some(FileOp::Delete {
                paths: vec![t("a.txt"), t("dir")],
                recycle: true,
            })
        );
        let names_only = ShellError::Items {
            failed: vec![failure(&at("x."), FailReason::BadName)],
        };
        assert_eq!(retry_of(&op, &names_only), None);
        assert_eq!(retry_of(&op, &ShellError::Unsupported), None);

        assert_eq!(removed_paths(&op, &Err(partial())), [t("ok.txt")]);
        assert_eq!(removed_paths(&op, &Ok(OpOutcome::Done)), paths);
        assert!(removed_paths(&op, &Ok(OpOutcome::Cancelled)).is_empty());
    }

    #[test]
    fn failure_reports_name_the_items_and_say_what_to_do() {
        use crate::shell::{Holder, items_failed};
        use arke_core::failure::FailReason;
        let at = |name: &str| Path::new("t").join(name).to_string_lossy().into_owned();
        let mut held = failure(&at("report.docx"), FailReason::InUse);
        held.holders = vec![
            Holder {
                app: "Microsoft Word".into(),
                pid: 1234,
            },
            Holder {
                app: "Backup".into(),
                pid: 99,
            },
            Holder {
                app: "Indexer".into(),
                pid: 7,
            },
        ];
        let apps = format!(
            "{}{}{}{}",
            t!("fail.app_pid", app = "Microsoft Word", pid = 1234),
            t!("ops.list_separator"),
            t!("fail.app_pid", app = "Backup", pid = 99),
            t!("fail.more_apps", count = 1)
        );
        let held_text = t!("fail.in_use_by", name = "report.docx", apps = apps).into_owned();
        assert_eq!(crate::shell::failure_text(&held), held_text);
        assert_eq!(
            items_failed(std::slice::from_ref(&held)),
            format!(
                "{held_text}{}{}",
                t!("fail.sentence_gap"),
                t!("fail.hint_close")
            )
        );

        let denied = failure(&at("secret.txt"), FailReason::AccessDenied);
        assert_eq!(
            crate::shell::failure_text(&denied),
            t!("fail.access_denied", name = "secret.txt")
        );
        let other = failure(&at("odd.bin"), FailReason::Other);
        assert_eq!(
            crate::shell::failure_text(&other),
            t!("error.path", path = "odd.bin", error = "Some reason")
        );
        let many = [
            denied,
            other,
            failure(&at("long"), FailReason::PathTooLong),
            failure(&at("fourth"), FailReason::DiskFull),
        ];
        let text = items_failed(&many);
        assert!(text.contains("secret.txt") && text.contains("odd.bin") && text.contains("long"));
        assert!(!text.contains("fourth"), "only the first three: {text}");
        assert!(text.contains(&*t!("fail.more_items", count = 1)), "{text}");
        assert!(!text.contains(&*t!("fail.hint_close")), "{text}");

        let bin = [failure(r"\\server\share\x.txt", FailReason::NoRecycleBin)];
        let hint = t!("fail.hint_permanent", action = t!("cmd.delete_permanently"));
        assert!(items_failed(&bin).ends_with(&*hint));
    }

    #[test]
    fn failures_inside_a_folder_read_as_a_summary() {
        use crate::shell::{failures_summary, items_failed_in};
        use arke_core::failure::FailReason;
        let cache = Path::new("u").join(".cache");
        let hashed = |i: usize| {
            let file = cache
                .join("models")
                .join(format!("{i:04}a1b2c3d4e5f60718.bin"));
            failure(&file.to_string_lossy(), FailReason::AccessDenied)
        };
        let mut failed: Vec<_> = (0..40).map(hashed).collect();
        failed.push(failure(
            &cache.join("x.txt").to_string_lossy(),
            FailReason::InUse,
        ));
        let roots = [cache.clone(), Path::new("u").join("other")];
        let summary = failures_summary(&failed, &roots);
        assert_eq!(summary.count, 41);
        assert_eq!(summary.reason, FailReason::AccessDenied);
        assert_eq!(summary.names, [".cache"]);
        assert_eq!(summary.more, 0);
        let text = items_failed_in(&failed, &roots);
        assert!(text.contains(".cache") && text.contains("41"), "{text}");
        assert!(text.contains(&*t!("fail.why_denied")), "{text}");
        assert!(!text.contains("a1b2c3d4"), "{text}");
        let text = items_failed_in(&failed, &[]);
        assert!(
            !text.contains("a1b2c3d4") && text.contains("x.txt"),
            "{text}"
        );
    }

    #[test]
    fn failure_summary_names_and_reason() {
        use crate::shell::{failures_summary, is_internal_name};
        use arke_core::failure::FailReason;
        for internal in [
            "$RABC123.txt",
            "$I9X8Y7Z.docx",
            "~$report.docx",
            "download.tmp",
            "0f3a9c1d2b4e5678",
            "9b74c9897bac770ffc029102a200c5de.json",
        ] {
            assert!(is_internal_name(internal), "{internal}");
        }
        for plain in [
            "report.docx",
            "photo 2024.jpg",
            "20240101.log",
            "cafe.txt",
            ".cache",
        ] {
            assert!(!is_internal_name(plain), "{plain}");
        }
        let at = |name: &str| Path::new("t").join(name).to_string_lossy().into_owned();
        let failed = [
            failure(&at("$R1A2B3C.txt"), FailReason::InUse),
            failure(&at("a.txt"), FailReason::AccessDenied),
            failure(&at("b.txt"), FailReason::AccessDenied),
            failure(&at("a.txt"), FailReason::AccessDenied),
            failure(&at("c.txt"), FailReason::InUse),
            failure(&at("d.txt"), FailReason::Gone),
            failure(&at("e.txt"), FailReason::Gone),
        ];
        let summary = failures_summary(&failed, &[]);
        assert_eq!(summary.count, 7);
        assert_eq!(summary.reason, FailReason::AccessDenied);
        let tie = [
            failure(&at("p.txt"), FailReason::InUse),
            failure(&at("q.txt"), FailReason::Gone),
        ];
        assert_eq!(failures_summary(&tie, &[]).reason, FailReason::InUse);
        assert_eq!(summary.names, ["a.txt", "b.txt", "c.txt"]);
        assert_eq!(summary.more, 2);
        let none = failures_summary(&[], &[]);
        assert_eq!((none.count, none.more), (0, 0));
    }

    fn placed(source: &str, folder: &str, landing: Landing) -> Placed {
        Placed {
            source: PathBuf::from(source),
            folder: PathBuf::from(folder),
            landing,
        }
    }

    #[test]
    fn a_copy_beside_itself_lands_under_its_new_name() {
        let s = Path::new("s");
        let (a, b) = (s.join("a.txt"), Path::new("d").join("b.txt"));
        let op = SettledOp {
            items: vec![
                Placed {
                    source: a.clone(),
                    folder: s.to_path_buf(),
                    landing: Landing::Duplicate,
                },
                Placed {
                    source: b.clone(),
                    folder: s.to_path_buf(),
                    landing: Landing::Free,
                },
            ],
            ..SettledOp::plain(FileOp::Copy {
                sources: vec![a, b],
                dest: s.to_path_buf(),
            })
        };
        let created = [s.join("a - Copy.txt"), s.join("b.txt")];
        let names = |created: &[PathBuf]| -> Vec<String> {
            landed(&op, created)
                .iter()
                .map(ToString::to_string)
                .collect()
        };
        assert_eq!(names(&created), ["a - Copy.txt", "b.txt"]);
        assert_eq!(names(&[]), ["b.txt"]);
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn items_that_lost_properties_run_again_where_they_were_going() {
        use arke_core::failure::FailReason;
        let moved = SettledOp {
            items: vec![
                placed(r"C:\s\Docs", r"E:\", Landing::Free),
                placed(r"C:\s\x.txt", r"E:\", Landing::Renamed("x (2).txt".into())),
                placed(r"C:\s\Pics", r"E:\", Landing::Free),
                placed(r"C:\s\ok.txt", r"E:\", Landing::Free),
            ],
            ..SettledOp::plain(FileOp::Move {
                sources: [r"C:\s\Docs", r"C:\s\x.txt", r"C:\s\Pics", r"C:\s\ok.txt"]
                    .map(PathBuf::from)
                    .to_vec(),
                dest: PathBuf::from(r"E:\"),
            })
        };
        let failed = [
            failure(r"C:\s\Docs\sub\deep.txt", FailReason::PropertiesLost),
            failure(r"C:\s\x.txt", FailReason::PropertiesLost),
            failure(r"C:\s\Docs\sub\deep.txt", FailReason::PropertiesLost),
            failure(r"C:\s\Pics\album", FailReason::PropertiesLost),
            failure(r"C:\s\Pics\album\cover.jpg", FailReason::PropertiesLost),
            failure(r"C:\s\locked.txt", FailReason::InUse),
        ];
        let rerun = lossy_rerun(&moved, &failed).expect("runs again");
        assert!(rerun.drop_properties);
        assert_eq!(
            rerun.items,
            [
                placed(r"C:\s\Docs\sub\deep.txt", r"E:\Docs\sub", Landing::Free),
                placed(r"C:\s\x.txt", r"E:\", Landing::Renamed("x (2).txt".into())),
                placed(r"C:\s\Pics\album", r"E:\Pics", Landing::Free),
            ]
        );
        assert_eq!(
            rerun.op,
            FileOp::Move {
                sources: [r"C:\s\Docs\sub\deep.txt", r"C:\s\x.txt", r"C:\s\Pics\album"]
                    .map(PathBuf::from)
                    .to_vec(),
                dest: PathBuf::from(r"E:\"),
            }
        );
        assert_eq!(
            rerun.emptied,
            [r"C:\s\Docs\sub", r"C:\s\Docs", r"C:\s\Pics"].map(PathBuf::from),
            "deepest first"
        );

        let copied = SettledOp {
            items: vec![
                placed(r"C:\s\Docs", r"E:\", Landing::Free),
                placed(r"C:\s\Same", r"C:\s", Landing::Duplicate),
            ],
            ..SettledOp::plain(FileOp::Copy {
                sources: [r"C:\s\Docs", r"C:\s\Same"].map(PathBuf::from).to_vec(),
                dest: PathBuf::from(r"E:\"),
            })
        };
        let rerun = lossy_rerun(
            &copied,
            &[
                failure(r"C:\s\Docs\a.txt", FailReason::PropertiesLost),
                failure(r"C:\s\Same\b.txt", FailReason::PropertiesLost),
            ],
        )
        .expect("runs again");
        assert_eq!(
            rerun.items,
            [placed(r"C:\s\Docs\a.txt", r"E:\Docs", Landing::Free)]
        );
        assert!(rerun.emptied.is_empty());
        assert!(matches!(rerun.op, FileOp::Copy { .. }));
        assert_eq!(
            lossy_rerun(
                &copied,
                &[failure(r"C:\s\Same\b.txt", FailReason::PropertiesLost)]
            ),
            None
        );
        assert_eq!(
            lossy_rerun(&copied, &[failure(r"C:\s\Docs\a.txt", FailReason::InUse)]),
            None,
            "only failures for properties run again"
        );
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn only_what_was_refused_runs_again_as_administrator() {
        use arke_core::failure::FailReason;
        let copied = SettledOp {
            items: vec![
                placed(r"C:\s\Docs", r"E:\", Landing::Renamed("Docs (2)".into())),
                placed(r"C:\s\x.txt", r"E:\", Landing::Free),
                placed(r"C:\s\Same", r"C:\s", Landing::Duplicate),
            ],
            ..SettledOp::plain(FileOp::Copy {
                sources: [r"C:\s\Docs", r"C:\s\x.txt", r"C:\s\Same"]
                    .map(PathBuf::from)
                    .to_vec(),
                dest: PathBuf::from(r"E:\"),
            })
        };
        let denied = |path: &str| failure(path, FailReason::AccessDenied);
        let rerun = denied_rerun(
            &copied,
            &[
                denied(r"C:\s\Docs\sub\Rule"),
                denied(r"E:\Docs (2)\sub\rule"),
                denied(r"E:\Docs (2)\deep\b.txt"),
                denied("X.TXT"),
                failure(r"C:\s\Docs\busy.txt", FailReason::InUse),
            ],
        )
        .expect("runs again");
        assert!(!rerun.drop_properties);
        assert_eq!(
            rerun.items,
            [
                placed(r"C:\s\Docs\sub\Rule", r"E:\Docs (2)\sub", Landing::Free),
                placed(r"C:\s\Docs\deep\b.txt", r"E:\Docs (2)\deep", Landing::Free),
                placed(r"C:\s\x.txt", r"E:\", Landing::Free),
            ]
        );
        for whole in [r"C:\s\x.txt", r"E:\x.txt", r"C:\s\Docs"] {
            assert_eq!(denied_rerun(&copied, &[denied(whole)]), None, "{whole}");
        }
        assert_eq!(
            denied_rerun(&copied, &[denied(r"C:\s\Same\locked")]),
            None,
            "the system named that copy: nothing in it can be placed"
        );
    }
}
