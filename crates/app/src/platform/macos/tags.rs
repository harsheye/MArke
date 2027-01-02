use arke_core::tags::{Mark, mark_text, merged, read_mark_text};
use std::{io, path::Path};

const KEY: &str = "com.marke.tags";

pub(crate) fn read(path: &Path) -> io::Result<Vec<Mark>> {
    debug_assert!(!arke_core::fs::is_ui_thread());
    let Some(raw) = xattr::get(path, KEY)? else {
        return Ok(Vec::new());
    };
    if raw.len() > 65536 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(read_mark_text(&raw))
}

pub(crate) fn write(path: &Path, now: &[Mark], ours: &dyn Fn(&str) -> bool) -> io::Result<()> {
    let old = read(path)?;
    let next = merged(&old, now, ours);
    if next == old {
        return Ok(());
    }
    if next.is_empty() {
        return xattr::remove(path, KEY);
    }
    let data = mark_text(&next);
    if data.len() > 65536 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    xattr::set(path, KEY, data.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{platform::SystemShell, shell::Shell};
    #[test]
    fn mac_tags_follow_renames_and_preserve_unrelated_marks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("first");
        std::fs::write(&path, b"fixture").unwrap();
        let later = dir.path().join("second");
        let id = SystemShell.file_id(&path).unwrap();
        let marks = ["Travel", "Work"].map(|name| Mark {
            name: name.to_owned(),
            color: None,
        });
        write(&path, &marks, &|_| false).unwrap();
        std::fs::rename(&path, &later).unwrap();
        assert_eq!(SystemShell.file_id(&later), Some(id));
        assert_eq!(SystemShell.kept_tags(&later), marks);
        write(&later, &[], &|name| name == "Travel").unwrap();
        assert_eq!(read(&later).unwrap(), marks[1..]);
        write(&later, &[], &|_| true).unwrap();
        assert!(xattr::get(&later, KEY).unwrap().is_none());
    }
}
