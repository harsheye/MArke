use crate::shell::{FileOp, OpOutcome, OpProgress, SettledOp, ShellError, Undo};
use arke_platform::mac_file_ops::{self as file_ops, Bin, Rules, Words};
use objc2_foundation::{NSFileManager, NSURL};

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

fn words() -> Words {
    Words {
        into_itself: t!("fail.into_itself").into_owned(),
    }
}

pub(crate) fn run(
    op: &FileOp,
    progress: &Arc<OpProgress>,
) -> (Result<OpOutcome, ShellError>, Option<Undo>) {
    debug_assert!(
        !arke_core::fs::is_ui_thread(),
        "file operations must not run on the UI thread"
    );
    let (result, undo) = file_ops::run_with(op, progress, &Trash, &words(), RULES);
    (result.map_err(ShellError::from), undo)
}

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

pub(crate) fn undo(undo: &Undo, progress: &Arc<OpProgress>) -> Result<OpOutcome, ShellError> {
    debug_assert!(
        !arke_core::fs::is_ui_thread(),
        "undo must not run on the UI thread"
    );
    file_ops::undo(undo, progress, &Trash, &words()).map_err(ShellError::from)
}

#[cfg(test)]
#[test]
fn mac_trash_failure_leaves_the_source_in_place() {
    struct Unavailable;
    impl Bin for Unavailable {
        fn put(&self, _: &Path) -> io::Result<PathBuf> {
            Err(io::ErrorKind::PermissionDenied.into())
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("keep");
    std::fs::write(&path, b"still here").unwrap();
    let op = FileOp::Delete {
        paths: vec![path.clone()],
        recycle: true,
    };
    let (result, undo) = file_ops::run_with(&op, &Arc::default(), &Unavailable, &words(), RULES);
    assert!(result.is_err() && undo.is_none());
    assert_eq!(std::fs::read(path).unwrap(), b"still here");
}
