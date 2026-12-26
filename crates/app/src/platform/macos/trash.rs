//! macOS keeps the user's home Trash and a per-user directory on each local volume.
//! Finder owns Put Back metadata. Never guess an original destination.
use super::volumes;
use crate::shell::{OpOutcome, OpProgress, RecycledItem, ShellError};
use arke_platform::mac_file_ops::{self as file_ops, Words};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

unsafe extern "C" {
    fn marke_effective_uid() -> u32;
    fn marke_open_trash();
}

pub(crate) fn open_in_finder() {
    // SAFETY: no arguments, queues Finder activation on the main thread.
    unsafe { marke_open_trash() }
}

fn trash_roots() -> Vec<PathBuf> {
    // SAFETY: reads only the process's effective uid.
    let uid = unsafe { marke_effective_uid() }.to_string();
    let mut roots = vec![crate::paths::home().join(".Trash")];
    for volume in volumes::snapshot().iter() {
        if !volume.remote && !volume.readonly && volume.root.starts_with("/Volumes") {
            roots.push(volume.root.join(".Trashes").join(&uid));
        }
    }
    roots
}

pub(crate) fn list(found: &mut dyn FnMut(Vec<RecycledItem>) -> bool) -> Result<(), ShellError> {
    read_roots(&trash_roots(), found).map_err(Into::into)
}

pub(crate) fn purge(items: &[RecycledItem], progress: &OpProgress) -> Result<OpOutcome, ShellError> {
    purge_in_roots(&trash_roots(), items, progress)
}

fn is_symlink_trash(root: &Path) -> bool {
    root.parent()
        .is_some_and(|p| p.ends_with(".Trashes") && p.is_symlink())
        || root.is_symlink()
}

fn purge_in_roots(
    roots: &[PathBuf],
    items: &[RecycledItem],
    progress: &OpProgress,
) -> Result<OpOutcome, ShellError> {
    let valid_roots: Vec<&PathBuf> = roots.iter().filter(|r| !is_symlink_trash(r)).collect();
    let mut paths = Vec::with_capacity(items.len());
    for item in items {
        let path = PathBuf::from(&item.now);
        let in_trash = path.file_name().is_some()
            && path
                .parent()
                .is_some_and(|parent| valid_roots.iter().any(|root| root.as_path() == parent));
        if !in_trash {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Item is outside Trash",
            )
            .into());
        }
        paths.push(path);
    }
    let words = Words {
        into_itself: String::new(),
    };
    file_ops::purge_paths(&paths, progress, &words).map_err(ShellError::from)
}

fn read_roots(
    roots: &[PathBuf],
    found: &mut dyn FnMut(Vec<RecycledItem>) -> bool,
) -> io::Result<()> {
    let mut failure = None;
    for root in roots {
        match read_bin(root, found) {
            Ok(false) => break,
            Ok(true) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                let message = if e.kind() == io::ErrorKind::PermissionDenied {
                    "macOS blocked access to Trash. Open it in Finder or allow Marke in Full Disk Access and reopen Marke.".to_owned()
                } else {
                    format!("Could not read Trash on {} ({e})", root.display())
                };
                failure.get_or_insert_with(|| io::Error::new(e.kind(), message));
            }
        }
    }
    failure.map_or(Ok(()), Err)
}

fn read_bin(root: &Path, found: &mut dyn FnMut(Vec<RecycledItem>) -> bool) -> io::Result<bool> {
    if is_symlink_trash(root) {
        return Err(io::Error::other(
            "Unexpected symbolic link at Trash directory",
        ));
    }
    let mut batch = Vec::with_capacity(128);
    let mut failure = None;
    for entry in fs::read_dir(root)? {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                failure = Some(e);
                continue;
            }
        };
        let name = entry.file_name();
        if name == ".DS_Store" || name == ".localized" {
            continue;
        }
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => {
                failure = Some(e);
                continue;
            }
        };
        let path = entry.path();
        let Some(now) = path.to_str() else {
            failure = Some(io::Error::other(
                "A name cannot be displayed. Open Trash in Finder.",
            ));
            continue;
        };
        batch.push(RecycledItem {
            now: now.to_owned(),
            name: name.to_string_lossy().into_owned(),
            from: PathBuf::new(),
            // The Mac header explicitly labels this as the modification date.
            deleted: meta.modified().ok(),
            size: if meta.is_dir() { 0 } else { meta.len() },
            is_dir: meta.is_dir(),
        });
        if batch.len() == 128 && !found(std::mem::take(&mut batch)) {
            return Ok(false);
        }
    }
    if !batch.is_empty() && !found(batch) {
        return Ok(false);
    }
    failure.map_or(Ok(true), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mac_trash_lists_local_and_volume_items_without_following_links() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join(".Trash");
        let external = tmp.path().join(".Trashes/501");
        fs::create_dir(&home).unwrap();
        fs::create_dir_all(&external).unwrap();
        fs::write(home.join(".DS_Store"), b"metadata").unwrap();
        fs::write(home.join(".notes"), b"abc").unwrap();
        fs::create_dir(external.join("Folder")).unwrap();
        std::os::unix::fs::symlink(&home, external.join("Alias")).unwrap();
        let mut rows = Vec::new();
        read_roots(
            &[home, external, tmp.path().join("missing")],
            &mut |batch| {
                rows.extend(batch);
                true
            },
        )
        .unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().any(|r| r.name == ".notes" && r.size == 3));
        assert!(rows.iter().any(|r| r.name == "Folder" && r.is_dir));
        assert!(rows.iter().any(|r| r.name == "Alias" && !r.is_dir));
    }
    #[test]
    fn mac_trash_reports_list_errors_and_stops_on_cancel() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("file");
        fs::write(&file, b"").unwrap();
        assert!(read_roots(&[file.clone()], &mut |_| true).is_err());
        for n in 0..130 {
            fs::write(tmp.path().join(n.to_string()), b"").unwrap();
        }
        let mut count = 0;
        read_roots(&[tmp.path().to_path_buf(), file], &mut |batch| {
            count += batch.len();
            false
        })
        .unwrap();
        assert_eq!(count, 128);
    }

    #[test]
    fn mac_trash_purges_only_items_inside_trash_roots() {
        let tmp = tempfile::tempdir().unwrap();
        let home_trash = tmp.path().join(".Trash");
        let outside = tmp.path().join("keep.txt");
        fs::create_dir(&home_trash).unwrap();
        fs::write(&outside, b"important").unwrap();
        let trashed_file = home_trash.join("gone.txt");
        let trashed_dir = home_trash.join("folder");
        fs::write(&trashed_file, b"bye").unwrap();
        fs::create_dir(&trashed_dir).unwrap();
        fs::write(trashed_dir.join("nested.txt"), b"nested").unwrap();

        let items = vec![
            RecycledItem {
                now: trashed_file.to_string_lossy().into_owned(),
                name: "gone.txt".into(),
                from: PathBuf::new(),
                deleted: None,
                size: 3,
                is_dir: false,
            },
            RecycledItem {
                now: trashed_dir.to_string_lossy().into_owned(),
                name: "folder".into(),
                from: PathBuf::new(),
                deleted: None,
                size: 0,
                is_dir: true,
            },
        ];
        let progress = OpProgress::default();
        assert_eq!(
            purge_in_roots(std::slice::from_ref(&home_trash), &items, &progress).unwrap(),
            OpOutcome::Done
        );
        assert!(!trashed_file.exists());
        assert!(!trashed_dir.exists());

        let escape = vec![RecycledItem {
            now: outside.to_string_lossy().into_owned(),
            name: "keep.txt".into(),
            from: PathBuf::new(),
            deleted: None,
            size: 9,
            is_dir: false,
        }];
        assert!(purge_in_roots(&[home_trash], &escape, &progress).is_err());
        assert!(outside.exists());
    }
}
