//! macOS keeps the user's home Trash and a per-user directory on each local volume.
//! Finder owns Put Back metadata. Never guess an original destination.
use super::volumes;
use crate::shell::{RecycledItem, ShellError};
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

pub(crate) fn list(found: &mut dyn FnMut(Vec<RecycledItem>) -> bool) -> Result<(), ShellError> {
    // SAFETY: reads only the process's effective uid.
    let uid = unsafe { marke_effective_uid() }.to_string();
    let mut roots = vec![crate::paths::home().join(".Trash")];
    for volume in volumes::snapshot().iter() {
        if !volume.remote && volume.root.starts_with("/Volumes") {
            roots.push(volume.root.join(".Trashes").join(&uid));
        }
    }
    read_roots(&roots, found).map_err(Into::into)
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
    if root
        .parent()
        .is_some_and(|p| p.ends_with(".Trashes") && p.is_symlink())
        || root.is_symlink()
    {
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
}
