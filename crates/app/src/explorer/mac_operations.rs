//! Real shell integration with disposable paths. Never touch the general pasteboard.
use super::conflicts::{Choice, scan, settle};
use crate::{
    platform::SystemShell,
    shell::{FileOp, OpOutcome, OpProgress, Shell},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};

fn copy(source: &Path, dest: &Path) -> FileOp {
    FileOp::Copy {
        sources: vec![source.into()],
        dest: dest.into(),
    }
}
fn execute(op: FileOp) -> crate::shell::Undo {
    let (result, undo) = SystemShell.file_op_undoable(&op, None);
    assert_eq!(result.unwrap(), OpOutcome::Done);
    undo.unwrap()
}
#[test]
fn folder_metadata_and_progress() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("bundle");
    let dest = root.path().join("dest");
    fs::create_dir(&dir).unwrap();
    fs::create_dir(&dest).unwrap();
    let file = dir.join(".hidden");
    let bytes = vec![17u8; 9 * 1024 * 1024];
    fs::write(&file, &bytes).unwrap();
    fs::write(file.join("..namedfork/rsrc"), b"resource").unwrap();
    std::os::unix::fs::symlink(".hidden", dir.join("link")).unwrap();
    assert!(
        std::process::Command::new("/usr/bin/xattr")
            .args(["-w", "local.Arke.test", "marker"])
            .arg(&file)
            .status()
            .unwrap()
            .success()
    );
    let progress = Arc::<OpProgress>::default();
    let (result, _) = SystemShell.file_op_tracked(&copy(&dir, &dest), None, &progress);
    assert_eq!(result.unwrap(), OpOutcome::Done);
    let target = dest.join("bundle/.hidden");
    assert_eq!(fs::read(&target).unwrap(), bytes);
    assert_eq!(
        fs::read(target.join("..namedfork/rsrc")).unwrap(),
        b"resource"
    );
    assert_eq!(
        fs::read_link(dest.join("bundle/link")).unwrap(),
        Path::new(".hidden")
    );
    assert_eq!(
        std::process::Command::new("/usr/bin/xattr")
            .args(["-p", "local.Arke.test"])
            .arg(&target)
            .output()
            .unwrap()
            .stdout,
        b"marker\n"
    );
    assert_eq!(progress.bytes.load(Relaxed), bytes.len() as u64);
    assert_eq!(progress.work_done.load(Relaxed), bytes.len() as u64);
}
#[test]
fn conflict_choices_and_late_changes() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("a.txt");
    let dest = root.path().join("dest");
    fs::create_dir(&dest).unwrap();
    let target = dest.join("a.txt");
    fs::write(&file, "incoming").unwrap();
    fs::write(&target, "keep").unwrap();
    let op = copy(&file, &dest);
    let scanned = scan(&arke_core::RealFs, &op, &AtomicBool::new(false)).unwrap();
    assert_eq!(scanned.conflicts.len(), 1);
    assert!(settle(&scanned, &[Choice::Skip]).is_none());
    let run = |choice| {
        SystemShell
            .file_op_settled(&settle(&scanned, &[choice]).unwrap(), None, &Arc::default())
            .0
    };
    run(Choice::KeepBoth).unwrap();
    assert_eq!(
        fs::read_to_string(dest.join("a (2).txt")).unwrap(),
        "incoming"
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
    run(Choice::Replace).unwrap();
    assert_eq!(fs::read_to_string(&target).unwrap(), "incoming");
    fs::write(&target, "changed later").unwrap();
    assert!(run(Choice::Replace).is_err());
    assert_eq!(fs::read_to_string(target).unwrap(), "changed later");
}
#[test]
fn cancel_paused_copy() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("source");
    let dest = root.path().join("dest");
    fs::create_dir(&dest).unwrap();
    let size = 128 * 1024 * 1024;
    fs::File::create(&file).unwrap().set_len(size).unwrap();
    let op = copy(&file, &dest);
    let progress = Arc::<OpProgress>::default();

    let worker = progress.clone();
    let job = std::thread::spawn(move || SystemShell.file_op_tracked(&op, None, &worker));
    let start = std::time::Instant::now();
    while progress.bytes.load(Relaxed) == 0 && !job.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::yield_now();
    }
    progress.pause.set(true);
    std::thread::sleep(Duration::from_millis(50));
    assert!((1..size).contains(&progress.bytes.load(Relaxed)));
    assert!(!job.is_finished());
    progress.request_cancel();
    progress.pause.set(false);
    assert_eq!(job.join().unwrap().0.unwrap(), OpOutcome::Cancelled);
    assert_eq!(fs::read_dir(dest).unwrap().count(), 0);
    assert_eq!(file.metadata().unwrap().len(), size);
}
fn move_roundtrip(dest: PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("original.txt");
    fs::write(&file, "contents").unwrap();
    let undo = execute(FileOp::Move {
        sources: vec![file.clone()],
        dest: dest.clone(),
    });
    assert!(!file.exists());
    assert_eq!(
        fs::read_to_string(dest.join("original.txt")).unwrap(),
        "contents"
    );
    SystemShell.undo(&undo, None).unwrap();
    assert_eq!(fs::read_to_string(file).unwrap(), "contents");
    assert!(!dest.join("original.txt").exists());
}
#[test]
fn move_rename_and_undo() {
    let root = tempfile::tempdir().unwrap();
    move_roundtrip(root.path().into());
    let file = root.path().join("item");
    fs::write(&file, "data").unwrap();
    for name in ["new", "ITEM"] {
        let undo = execute(FileOp::Rename {
            path: file.clone(),
            new_name: name.into(),
        });
        assert_eq!(
            fs::read_dir(root.path())
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .file_name(),
            name
        );
        SystemShell.undo(&undo, None).unwrap();
        assert!(file.exists());
    }
}
#[test]
#[ignore = "Requires a disposable second volume supplied by the macOS integration runner"]
fn external_volume() {
    let root = tempfile::tempdir_in(std::env::var_os("ARKE_TEST_VOLUME").unwrap()).unwrap();
    move_roundtrip(root.path().into());
}
#[test]
#[ignore = "Uses the real macOS Trash with a generated disposable file"]
fn trash_and_restore() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join(format!(
        "arke-trash-check-{}",
        root.path().file_name().unwrap().to_string_lossy()
    ));
    fs::write(&file, "test").unwrap();
    let undo = execute(FileOp::Delete {
        paths: vec![file.clone()],
        recycle: true,
    });
    assert!(!file.exists());
    SystemShell.undo(&undo, None).unwrap();
    assert_eq!(fs::read_to_string(file).unwrap(), "test");
}
