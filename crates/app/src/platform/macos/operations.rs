//! The shared Unix file engine, with Finder's Trash and Arke's progress and conflict UI.
use crate::shell::{FileOp, OpOutcome, OpProgress, SettledOp, ShellError, Undo};
use arke_platform::mac_file_ops::{self as file_ops, Bin, Rules, Words};
use objc2_foundation::{NSFileManager, NSURL};
use rust_i18n::t;
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

const RULES: Rules = Rules {
    cross_mounts: false,
    ..Rules::USER
};
struct Trash;
impl Bin for Trash {
    fn put(&self, path: &Path) -> io::Result<PathBuf> {
        objc2::rc::autoreleasepool(|_| {
            let url = NSURL::from_file_path(path).ok_or(io::ErrorKind::InvalidInput)?;
            let mut result = None;
            NSFileManager::defaultManager()
                .trashItemAtURL_resultingItemURL_error(&url, Some(&mut result))
                .map_err(|e| io::Error::other(e.localizedDescription().to_string()))?;
            result
                .and_then(|u| u.to_file_path())
                .ok_or_else(|| io::Error::other("Trash returned no restore path"))
        })
    }
}

/// The app's words the operations put in failures.
fn words() -> Words {
    Words {
        into_itself: t!("fail.into_itself").into_owned(),
    }
}

/// Runs `op`: a copy or move goes under its items' own names, and one whose name is taken is
/// refused. Background thread.
pub(crate) fn run(
    op: &FileOp,
    progress: &Arc<OpProgress>,
) -> (Result<OpOutcome, ShellError>, Option<Undo>) {
    debug_assert!(
        !arke_core::fs::is_ui_thread(),
        "file operations must not run on the UI thread"
    );
    if matches!(op, FileOp::Delete { recycle: false, .. }) {
        return (Err(ShellError::Unsupported), None);
    }
    let (result, undo) = file_ops::run_with(op, progress, &Trash, &words(), RULES);
    (result.map_err(ShellError::from), undo)
}

/// Runs a copy or move whose name conflicts were settled with the user. Background thread.
pub(crate) fn run_settled(
    op: &SettledOp,
    progress: &Arc<OpProgress>,
) -> (Result<OpOutcome, ShellError>, Option<Undo>) {
    debug_assert!(
        !arke_core::fs::is_ui_thread(),
        "file operations must not run on the UI thread"
    );
    let (result, undo) = file_ops::run_settled_with(op, progress, &words(), RULES);
    (result.map_err(ShellError::from), undo)
}

/// Undoes an operation: puts items back (out of the trash for a delete), or takes away the items
/// it made. Background thread.
pub(crate) fn undo(undo: &Undo, progress: &Arc<OpProgress>) -> Result<OpOutcome, ShellError> {
    debug_assert!(
        !arke_core::fs::is_ui_thread(),
        "undo must not run on the UI thread"
    );
    file_ops::undo(undo, progress, &Trash, &words()).map_err(ShellError::from)
}
