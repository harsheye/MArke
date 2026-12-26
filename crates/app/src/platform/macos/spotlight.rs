//! One bounded, cancellable Spotlight filename query on the global search worker.
//! Results are untrusted hints. Recheck scope, disk identity and metadata before display.
use super::volumes;
use arke_core::index::{self, BuildRules, IndexHit};
use std::{
    collections::{BTreeMap, HashSet},
    ffi::OsStr,
    io::Read,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub(crate) struct Scope {
    pub roots: Vec<PathBuf>,
    pub ids: BTreeMap<PathBuf, String>,
    pub rules: BuildRules,
}

fn lookup(roots: &[PathBuf], term: &str, cancel: &AtomicBool) -> Option<Vec<u8>> {
    if roots.is_empty()
        || term.is_empty()
        || term.starts_with('-')
        || term.len() > 512
        || cancel.load(Ordering::Relaxed)
    {
        return None;
    }
    let mut cmd = Command::new("/usr/bin/mdfind");
    cmd.arg("-0");
    for root in roots {
        cmd.arg("-onlyin").arg(root);
    }
    let mut child = cmd
        .arg("-name")
        .arg(term)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let pipe = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = std::thread::Builder::new()
        .name("spotlight-output".into())
        .spawn(move || {
            let mut buf = Vec::new();
            if pipe.take(2 * 1024 * 1024).read_to_end(&mut buf).is_ok() {
                let _ = tx.send(buf);
            }
        });
    let deadline = Instant::now() + Duration::from_millis(750);
    let bytes = loop {
        if reader.is_err() || cancel.load(Ordering::Relaxed) || Instant::now() >= deadline {
            break None;
        }
        match rx.recv_timeout(Duration::from_millis(12)) {
            Ok(bytes) => break Some(bytes),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break None,
            Err(_) => {}
        }
    };
    // A full pipe or a canceled request must never leave mdfind running.
    if !matches!(child.try_wait(), Ok(Some(_))) {
        let _ = child.kill();
    }
    let _ = child.wait();
    bytes
}

impl Scope {
    fn hit(&self, path: &Path, term: &str) -> Option<IndexHit> {
        let root = self.roots.iter().find(|r| path.starts_with(r))?;
        let rel = path.strip_prefix(root).ok()?;
        let name = path.file_name()?.to_str()?;
        if rel.as_os_str().is_empty()
            || name.starts_with('.')
            || !name.to_lowercase().contains(term)
            || self.rules.is_inside_excluded(path)
            || !volumes::matches(path, self.ids.get(root))
        {
            return None;
        }
        for part in rel.parent()?.components() {
            let dir = part.as_os_str().to_str()?.to_ascii_lowercase();
            if index::mac_opaque_folder(&dir)
                || index::is_skipped_dir(&dir)
                || (self.rules.skip_build_dirs
                    && (index::is_named_build_dir(&dir)
                        || matches!(dir.as_str(), "target" | "bin" | "obj")))
            {
                return None;
            }
        }
        // Suppress stale paths, aliases escaping the root and symlink substitutions.
        if path.canonicalize().ok()? != path {
            return None;
        }
        let meta = path.symlink_metadata().ok()?;
        Some(IndexHit::new(
            path.to_owned(),
            meta.is_dir(),
            if meta.is_file() { meta.len() } else { 0 },
            meta.modified().ok(),
            Vec::new(),
            0,
        ))
    }

    pub(crate) fn supplement(
        &mut self,
        term: &str,
        found: &mut crate::global_search::Found,
        limit: usize,
        cancel: &AtomicBool,
    ) {
        if found.exact.len() >= limit {
            return;
        }
        self.roots.retain(|r| {
            volumes::matches(r, self.ids.get(r)) && r.is_absolute() && std::fs::read_dir(r).is_ok()
        });
        let Some(bytes) = lookup(&self.roots, term, cancel) else {
            return;
        };
        let needle = term.to_lowercase();
        let mut seen: HashSet<_> = found.exact.iter().map(|h| h.path.clone()).collect();
        let mut added = Vec::new();
        for item in bytes.split_inclusive(|b| *b == 0).take(4000) {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let Some(raw) = item.strip_suffix(&[0]) else {
                break;
            };
            let path = Path::new(OsStr::from_bytes(raw));
            if !seen.contains(path)
                && let Some(hit) = self.hit(path, &needle)
            {
                seen.insert(hit.path.clone());
                added.push(hit);
                if found.exact.len() + added.len() >= limit {
                    break;
                }
            }
        }
        found.exact.extend(volumes::readable_hits(added, cancel));
        if let Some(similar) = &mut found.similar {
            similar.retain(|h| !seen.contains(&h.path));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spotlight_scope() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let mut scope = Scope {
            roots: vec![root.clone()],
            ids: Default::default(),
            rules: Default::default(),
        };
        std::fs::write(root.join("Test.PDF"), "abc").unwrap();
        assert_eq!(scope.hit(&root.join("Test.PDF"), "test").unwrap().size, 3);
        assert!(scope.hit(&root.join("Test.PDF"), "other").is_none());
        scope.rules.excluded.push(root.clone());
        assert!(scope.hit(&root.join("Test.PDF"), "test").is_none());
        assert!(
            scope
                .hit(Path::new("/Applications/Safari.app"), "safari")
                .is_none()
        );
        assert!(lookup(&scope.roots, "test", &AtomicBool::new(true)).is_none());
    }
    #[test]
    #[ignore = "requires a working Spotlight index and Calculator installed"]
    fn spotlight_system_lookup() {
        let mut scope = Scope {
            roots: vec![PathBuf::from("/System/Applications")],
            ids: Default::default(),
            rules: Default::default(),
        };
        let mut found = crate::global_search::Found::default();
        for _ in 0..2 {
            scope.supplement("Calculator", &mut found, 100, &AtomicBool::new(false));
        }
        assert_eq!(
            found
                .exact
                .iter()
                .filter(|h| h.path == Path::new("/System/Applications/Calculator.app"))
                .count(),
            1
        );
    }
}
