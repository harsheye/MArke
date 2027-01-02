//! Darwin returns metadata for a batch of directory entries in one syscall.
//! Only directories need names. Never open file contents or follow symlinks.
use crate::fs::SizeItem;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::{
    ffi::OsStringExt,
    fs::{MetadataExt, OpenOptionsExt},
};
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

const COMMON: u32 = libc::ATTR_CMN_RETURNED_ATTRS
    | libc::ATTR_CMN_NAME
    | libc::ATTR_CMN_OBJTYPE
    | libc::ATTR_CMN_MODTIME
    | libc::ATTR_CMN_FILEID;
const FILE: u32 = libc::ATTR_FILE_LINKCOUNT | libc::ATTR_FILE_ALLOCSIZE;

// getattrlistbulk packs fields on four-byte boundaries in attribute order.
// Directory and file attributes share the tail following the common fields.
#[repr(C, packed(4))]
#[derive(Clone, Copy)]
struct Header {
    length: u32,
    returned: [u32; 5],
    offset: i32,
    name_len: u32,
    kind: u32,
    seconds: i64,
    nanos: i64,
    inode: u64,
}

fn decode(row: &[u8], seen: &mut HashSet<u64>) -> Option<SizeItem> {
    row.get(..size_of::<Header>())?;
    // SAFETY: checked length, all bit patterns valid for these integer fields.
    let h = unsafe { row.as_ptr().cast::<Header>().read_unaligned() };
    let returned = h.returned;
    if returned[0] & COMMON != COMMON {
        return None;
    }
    let tail = row.get(size_of::<Header>()..)?;
    match h.kind {
        1 => {
            // VREG
            if returned[3] & FILE != FILE {
                return None;
            }
            let links = u32::from_ne_bytes(tail.get(..4)?.try_into().ok()?);
            let bytes = u64::from_ne_bytes(tail.get(4..12)?.try_into().ok()?);
            if links > 1 && !seen.insert(h.inode) {
                return Some(SizeItem::Skip);
            }
            Some(SizeItem::File(bytes))
        }
        2 => {
            // VDIR
            if returned[2] & libc::ATTR_DIR_MOUNTSTATUS == 0 {
                return None;
            }
            let flags = u32::from_ne_bytes(tail.get(..4)?.try_into().ok()?);
            if flags & libc::DIR_MNTSTATUS_MNTPOINT != 0 {
                return Some(SizeItem::Skip);
            }
            let start =
                std::mem::offset_of!(Header, offset).checked_add_signed(h.offset as isize)?;
            let name = row
                .get(start..)?
                .get(..h.name_len as usize)?
                .strip_suffix(&[0])?;
            if name.is_empty() || name == b"." || name == b".." || name.contains(&b'/') {
                return None;
            }
            let modified = u64::try_from(h.seconds)
                .ok()
                .and_then(|s| UNIX_EPOCH.checked_add(Duration::new(s, h.nanos as u32)));
            Some(SizeItem::Dir {
                name: OsString::from_vec(name.to_vec()),
                modified,
            })
        }
        _ => Some(SizeItem::Skip),
    }
}

pub(crate) fn scan(
    dir: &Path,
    seen: &mut HashSet<u64>,
    each: &mut dyn FnMut(SizeItem),
) -> io::Result<()> {
    let fd = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)?;
    let mut attrs = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: COMMON,
        volattr: 0,
        dirattr: libc::ATTR_DIR_MOUNTSTATUS,
        fileattr: FILE,
        forkattr: 0,
    };
    // Reuse the bulk buffer across directories on each size worker.
    thread_local! {
        static BUFFER: std::cell::RefCell<[u8; 32768]> = const { std::cell::RefCell::new([0; 32768]) };
    }
    BUFFER.with(|slot| {
        if let Ok(mut buf) = slot.try_borrow_mut() {
            scan_bulk(dir, seen, each, &fd, &mut attrs, &mut *buf)
        } else {
            scan_bulk(dir, seen, each, &fd, &mut attrs, &mut [0; 32768])
        }
    })
}

fn scan_bulk(
    dir: &Path,
    seen: &mut HashSet<u64>,
    each: &mut dyn FnMut(SizeItem),
    fd: &std::fs::File,
    attrs: &mut libc::attrlist,
    buf: &mut [u8],
) -> io::Result<()> {
    let mut first = true;
    loop {
        // SAFETY: the descriptor remains open and both pointers refer to live,
        // writable storage for the full duration of this synchronous call.
        let count = unsafe {
            libc::getattrlistbulk(
                fd.as_raw_fd(),
                std::ptr::from_mut(&mut *attrs).cast(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                0,
            )
        };
        if count == 0 {
            return Ok(());
        }
        if count < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            if first {
                return fallback(dir, fd.metadata()?.dev(), seen, each);
            }
            each(SizeItem::Unreadable);
            return Ok(());
        }
        let mut rest = &buf[..];
        for _ in 0..count {
            let len = rest
                .first_chunk::<4>()
                .map_or(0, |n| u32::from_ne_bytes(*n) as usize);
            if len < 4 || len > rest.len() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let (row, next) = rest.split_at(len);
            rest = next;
            match decode(row, seen) {
                Some(item) => each(item),
                None if first => return fallback(dir, fd.metadata()?.dev(), seen, each),
                None => each(SizeItem::Unreadable),
            }
            first = false;
        }
    }
}

fn fallback(
    dir: &Path,
    device: u64,
    seen: &mut HashSet<u64>,
    each: &mut dyn FnMut(SizeItem),
) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let Ok((e, m)) = entry.and_then(|e| e.metadata().map(|m| (e, m))) else {
            each(SizeItem::Unreadable);
            continue;
        };
        if m.dev() != device {
            continue;
        }
        if m.is_dir() {
            each(SizeItem::Dir {
                name: e.file_name(),
                modified: m.modified().ok(),
            });
        } else if m.is_file() && (m.nlink() == 1 || seen.insert(m.ino())) {
            each(SizeItem::File(m.blocks() * 512));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    #[test]
    fn mac_allocated_tree() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let child = root.join("child");
        std::fs::create_dir(&child).unwrap();
        let file = child.join("sparse");
        let f = std::fs::File::create(&file).unwrap();
        f.set_len(1 << 30).unwrap();
        std::fs::write(child.join("plain"), b"contents").unwrap();
        std::fs::hard_link(child.join("plain"), child.join("alias")).unwrap();
        std::os::unix::fs::symlink(root, child.join("cycle")).unwrap();
        let expected = (f.metadata().unwrap().blocks()
            + child.join("plain").metadata().unwrap().blocks())
            * 512;
        let mut found = Vec::new();
        let size = crate::dirsize::display_size_tree(
            &crate::fs::RealFs,
            root,
            2,
            &AtomicBool::new(false),
            &mut |s| found.push(s),
        )
        .unwrap();
        assert_eq!((size.bytes, size.files, size.partial), (expected, 2, false));
        assert_eq!(found[0].modified, child.metadata().unwrap().modified().ok());
        assert_eq!(found[0].size, size);
        for depth in [0, 1, 2] {
            let mut progress = 0;
            let walk = crate::dirsize::SizeWalk {
                cancel: &AtomicBool::new(false),
                turn: None,
                known: &|_, _| None,
            };
            let actual = crate::dirsize::display_size_with_progress(
                &crate::fs::RealFs, root, depth, &walk, &mut |_| {}, &mut |delta| progress += delta,
            );
            assert_eq!(actual, Some(size));
            assert_eq!(progress, expected);
        }
    }
}
