// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

#[cfg(target_os = "macos")]
use crate::platform::macos;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;
#[cfg(not(target_os = "macos"))]
use std::time::UNIX_EPOCH;

use crate::shell::{
    ClipboardFiles, FileOp, OpOutcome, OpProgress, Place, SettledOp, Shell, ShellError, ShellMenu,
    Undo, WindowRef,
};

#[derive(Default)]
pub(crate) struct SystemShell;

impl Shell for SystemShell {
    #[cfg(target_os = "macos")]
    fn kept_tags(&self, path: &Path) -> Vec<crate::shell::Mark> {
        macos::tags::read(path).unwrap_or_default()
    }
    #[cfg(target_os = "macos")]
    fn keep_tags(&self, path: &Path, now: &[crate::shell::Mark], ours: &dyn Fn(&str) -> bool) {
        if let Err(err) = macos::tags::write(path, now, ours) {
            log::debug!("Tag data kept in the journal only ({err})");
        }
    }
    #[cfg(target_os = "macos")]
    fn file_id(&self, path: &Path) -> Option<crate::shell::FileId> {
        use std::os::unix::fs::MetadataExt as _;
        let metadata = path.symlink_metadata().ok()?;
        Some(crate::shell::FileId {
            volume: metadata.dev(),
            item: metadata.ino().into(),
        })
    }

    #[cfg(target_os = "macos")]
    fn recycle_bin(
        &self,
        found: &mut dyn FnMut(Vec<crate::shell::RecycledItem>) -> bool,
    ) -> Result<usize, ShellError> {
        macos::trash::list(found).map(|()| 0)
    }

    #[cfg(target_os = "macos")]
    fn recycle_restore(
        &self,
        _: &[crate::shell::RecycledItem],
        _: Option<WindowRef>,
    ) -> Result<OpOutcome, ShellError> {
        Err(ShellError::Unsupported)
    }

    #[cfg(target_os = "macos")]
    fn recycle_purge(
        &self,
        items: &[crate::shell::RecycledItem],
        progress: &OpProgress,
    ) -> Result<OpOutcome, ShellError> {
        macos::trash::purge(items, progress)
    }

    #[cfg(target_os = "macos")]
    fn choose_app(&self, path: &Path, _: Option<WindowRef>) -> Result<(), ShellError> {
        macos::open::dispatch(path, None, false, true)
    }

    #[cfg(target_os = "macos")]
    fn type_apps(&self, path: &Path, _: u32) -> Vec<crate::shell::TypeApp> {
        macos::open::apps(path)
    }

    #[cfg(target_os = "macos")]
    fn open_with_type_app(
        &self,
        path: &Path,
        id: &str,
        _: Option<arke_core::SortSpec>,
    ) -> Result<bool, ShellError> {
        if !Path::new(id).is_dir() {
            return Ok(false);
        }
        macos::open::dispatch(path, Some(Path::new(id)), false, false)?;
        Ok(true)
    }

    #[cfg(target_os = "macos")]
    fn load_places(&self) -> Vec<Place> {
        macos::places()
    }

    #[cfg(target_os = "macos")]
    fn recent_files(&self, limit: usize) -> Vec<crate::home::RecentFile> {
        let home = crate::paths::home();
        let dirs = [
            "Downloads",
            "Desktop",
            "Documents",
            "Pictures",
            "Movies",
            "Music",
        ];
        let mut items = Vec::new();
        for dir_name in dirs {
            let dir = home.join(dir_name);
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten().take(300) {
                let path = entry.path();
                if path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with('.'))
                {
                    continue;
                }
                let Ok(meta) = entry.metadata() else { continue };
                if !meta.is_file() {
                    continue;
                }
                let used = meta
                    .modified()
                    .or_else(|_| meta.created())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                items.push(crate::home::RecentFile { path, used });
            }
        }
        items.sort_by(|a, b| b.used.cmp(&a.used));
        items.truncate(limit);
        items
    }

    #[cfg(not(target_os = "macos"))]
    fn load_places(&self) -> Vec<Place> {
        Vec::new()
    }

    #[cfg(target_os = "macos")]
    fn open(&self, _path: &Path, _sort: Option<arke_core::SortSpec>) -> Result<(), ShellError> {
        macos::open(_path, false)
    }

    #[cfg(not(target_os = "macos"))]
    fn open(&self, _path: &Path, _sort: Option<arke_core::SortSpec>) -> Result<(), ShellError> {
        Err(ShellError::Unsupported)
    }

    #[cfg(target_os = "macos")]
    fn expand_env(&self, input: &str) -> String {
        macos::expand(input)
    }

    #[cfg(not(target_os = "macos"))]
    fn expand_env(&self, input: &str) -> String {
        input.to_owned()
    }

    #[cfg(target_os = "macos")]
    fn format_time(&self, time: SystemTime) -> String {
        chrono::DateTime::<chrono::Local>::from(time)
            .format("%Y-%m-%d %H:%M")
            .to_string()
    }

    #[cfg(not(target_os = "macos"))]
    fn format_time(&self, time: SystemTime) -> String {
        utc_text(time)
    }

    #[cfg(target_os = "macos")]
    fn file_op(&self, op: &FileOp, _owner: Option<WindowRef>) -> Result<OpOutcome, ShellError> {
        macos::operations::run(op, &Arc::default()).0
    }

    #[cfg(target_os = "macos")]
    fn file_op_undoable(
        &self,
        op: &FileOp,
        _owner: Option<WindowRef>,
    ) -> (Result<OpOutcome, ShellError>, Option<Undo>) {
        macos::operations::run(op, &Arc::default())
    }

    #[cfg(target_os = "macos")]
    fn file_op_tracked(
        &self,
        op: &FileOp,
        _owner: Option<WindowRef>,
        progress: &Arc<OpProgress>,
    ) -> (Result<OpOutcome, ShellError>, Option<Undo>) {
        macos::operations::run(op, progress)
    }

    #[cfg(target_os = "macos")]
    fn file_op_settled(
        &self,
        op: &SettledOp,
        _owner: Option<WindowRef>,
        progress: &Arc<OpProgress>,
    ) -> (Result<OpOutcome, ShellError>, Option<Undo>) {
        macos::operations::run_settled(op, progress)
    }

    #[cfg(target_os = "macos")]
    fn undo(&self, undo: &Undo, _owner: Option<WindowRef>) -> Result<OpOutcome, ShellError> {
        macos::operations::undo(undo, &Arc::default())
    }

    #[cfg(target_os = "macos")]
    fn undo_tracked(
        &self,
        undo: &Undo,
        _owner: Option<WindowRef>,
        progress: &Arc<OpProgress>,
    ) -> Result<OpOutcome, ShellError> {
        macos::operations::undo(undo, progress)
    }

    #[cfg(target_os = "macos")]
    fn set_clipboard_files(&self, _files: &ClipboardFiles) -> Result<u32, ShellError> {
        macos::clipboard::write(_files)
    }

    #[cfg(target_os = "macos")]
    fn clipboard_files(&self) -> Result<Option<(ClipboardFiles, u32)>, ShellError> {
        macos::clipboard::read()
    }

    #[cfg(target_os = "macos")]
    fn clear_clipboard_if(&self, _seq: u32) {
        macos::clipboard::clear(_seq)
    }

    #[cfg(target_os = "macos")]
    fn clipboard_seq(&self) -> u32 {
        macos::clipboard::seq()
    }

    #[cfg(target_os = "macos")]
    fn clipboard_has_files(&self) -> bool {
        macos::clipboard::has_files()
    }

    #[cfg(not(target_os = "macos"))]
    fn file_op(&self, _op: &FileOp, _owner: Option<WindowRef>) -> Result<OpOutcome, ShellError> {
        Err(ShellError::Unsupported)
    }

    #[cfg(not(target_os = "macos"))]
    fn file_op_settled(
        &self,
        _op: &SettledOp,
        _owner: Option<WindowRef>,
        _progress: &Arc<OpProgress>,
    ) -> (Result<OpOutcome, ShellError>, Option<Undo>) {
        (Err(ShellError::Unsupported), None)
    }

    #[cfg(not(target_os = "macos"))]
    fn set_clipboard_files(&self, _files: &ClipboardFiles) -> Result<u32, ShellError> {
        Err(ShellError::Unsupported)
    }

    #[cfg(not(target_os = "macos"))]
    fn clipboard_files(&self) -> Result<Option<(ClipboardFiles, u32)>, ShellError> {
        Ok(None)
    }

    #[cfg(not(target_os = "macos"))]
    fn clear_clipboard_if(&self, _seq: u32) {}

    #[cfg(not(target_os = "macos"))]
    fn clipboard_seq(&self) -> u32 {
        0
    }

    #[cfg(not(target_os = "macos"))]
    fn clipboard_has_files(&self) -> bool {
        false
    }

    #[cfg(target_os = "macos")]
    fn is_ejectable(&self, root: &Path) -> bool {
        macos::volumes::ejectable(root)
    }

    #[cfg(target_os = "macos")]
    fn eject_drive(&self, root: &Path) -> Result<(), ShellError> {
        macos::volumes::eject(root)
    }

    #[cfg(target_os = "macos")]
    fn is_local_disk(&self, path: &Path) -> bool {
        macos::volumes::volume(path).is_some_and(|v| !v.remote)
    }

    #[cfg(target_os = "macos")]
    fn is_fixed_disk(&self, path: &Path) -> bool {
        macos::volumes::volume(path).is_some_and(|v| !v.remote && v.internal)
    }

    #[cfg(target_os = "macos")]
    fn disk_spaces(&self, roots: &[PathBuf]) -> Vec<(PathBuf, (u64, u64))> {
        roots
            .iter()
            .filter_map(|r| Some((r.clone(), macos::volumes::volume(r)?.space?)))
            .collect()
    }

    #[cfg(not(target_os = "macos"))]
    fn is_local_disk(&self, _path: &Path) -> bool {
        false
    }

    #[cfg(not(target_os = "macos"))]
    fn is_fixed_disk(&self, _path: &Path) -> bool {
        false
    }

    #[cfg(target_os = "macos")]
    fn video_thumbnail(
        &self,
        path: &Path,
        max_side: u32,
    ) -> Result<Option<arke_core::thumbs::Thumbnail>, ShellError> {
        Ok(macos::quicklook::thumbnail(path, max_side))
    }

    #[cfg(target_os = "macos")]
    fn pdf_thumbnail(
        &self,
        path: &Path,
        max_side: u32,
    ) -> Result<Option<arke_core::thumbs::Thumbnail>, ShellError> {
        Ok(macos::quicklook::thumbnail(path, max_side).or_else(|| {
            macos::quicklook::pdf(path, 0, (max_side, max_side)).map(|page| page.image)
        }))
    }

    #[cfg(target_os = "macos")]
    fn render_pdf(
        &self,
        path: &Path,
        page: u32,
        max: (u32, u32),
    ) -> Result<crate::shell::PdfRender, ShellError> {
        macos::quicklook::pdf(path, page, max).ok_or(ShellError::Unsupported)
    }

    fn file_icon(&self, _path: &Path, _size: u32) -> Option<arke_core::thumbs::Thumbnail> {
        None
    }

    #[cfg(target_os = "macos")]
    fn shell_menu_prefetch(&self) -> bool {
        false
    }

    #[cfg(target_os = "macos")]
    fn has_shell_menu(&self, _: &[(PathBuf, bool)], _: bool) -> bool {
        false
    }

    fn shell_menu(
        &self,
        _paths: &[PathBuf],
        _background: bool,
        _extended: bool,
    ) -> Result<ShellMenu, ShellError> {
        Err(ShellError::Unsupported)
    }

    fn invoke_shell_menu(
        &self,
        _session: u64,
        _id: u32,
        _client_point: (i32, i32),
        _owner: Option<WindowRef>,
    ) -> Result<(), ShellError> {
        Err(ShellError::Unsupported)
    }

    fn release_shell_menu(&self, _session: u64) {}

    #[cfg(target_os = "macos")]
    fn set_clipboard_text(&self, text: &str) -> Result<(), ShellError> {
        macos::clipboard::text(text)
    }
    #[cfg(not(target_os = "macos"))]
    fn set_clipboard_text(&self, _text: &str) -> Result<(), ShellError> {
        Err(ShellError::Unsupported)
    }

    #[cfg(target_os = "macos")]
    fn reveal_in_explorer(&self, _path: &Path, _select: bool) -> Result<(), ShellError> {
        macos::open(_path, _select)
    }

    #[cfg(not(target_os = "macos"))]
    fn reveal_in_explorer(&self, _path: &Path, _select: bool) -> Result<(), ShellError> {
        Err(ShellError::Unsupported)
    }

    fn decode_ansi(&self, bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

#[cfg(not(target_os = "macos"))]
fn utc_text(time: SystemTime) -> String {
    let Some(secs) = time
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_secs()).ok())
    else {
        return String::new();
    };
    let (year, month, day) = arke_core::time::civil_from_days(secs.div_euclid(86_400));
    let of_day = secs.rem_euclid(86_400);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        of_day / 3600,
        of_day % 3600 / 60
    )
}
