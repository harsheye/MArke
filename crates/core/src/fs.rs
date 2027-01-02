// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

use rust_i18n::t;
use std::cell::Cell;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use crate::archive_fs::FolderFacts;
use crate::entry::{Entry, EntryKind};

pub type DirIter = Box<dyn Iterator<Item = io::Result<Entry>> + Send>;

pub trait ReadSeek: io::Read + io::Seek + Send {}
impl<T: io::Read + io::Seek + Send> ReadSeek for T {}

const OPEN_IN_MEMORY_MAX: u64 = 64 * 1024 * 1024;

pub fn read_rest(
    fs: &dyn Fs,
    path: &Path,
    head: Vec<u8>,
    max_len: u64,
    keep: &dyn Fn() -> bool,
) -> io::Result<Vec<u8>> {
    let mut file = fs.open(path)?;
    read_rest_of(&mut *file, head, max_len, keep)
}

fn read_rest_of(
    file: &mut dyn ReadSeek,
    head: Vec<u8>,
    max_len: u64,
    keep: &dyn Fn() -> bool,
) -> io::Result<Vec<u8>> {
    use io::SeekFrom;
    let len = file.seek(SeekFrom::End(0))?;
    if len > max_len {
        return Err(io::Error::other(t!("io.too_large").into_owned()));
    }
    let len = usize::try_from(len)
        .map_err(|_too_big| io::Error::other(t!("io.too_large").into_owned()))?;
    let mut bytes = head;
    file.seek(SeekFrom::Start(bytes.len() as u64))?;
    bytes.reserve_exact(len.saturating_sub(bytes.len()));
    while bytes.len() < len {
        if !keep() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "no longer wanted",
            ));
        }
        let start = bytes.len();
        let piece = start.max(1).min(len - start);
        bytes.resize(start + piece, 0);
        let got = read_full(file, &mut bytes[start..])?;
        bytes.truncate(start + got);
        if got < piece {
            break;
        }
    }
    Ok(bytes)
}

fn read_full(file: &mut dyn ReadSeek, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match file.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

pub type WatchCallback = Box<dyn Fn(WatchEvent) + Send + Sync>;

#[derive(Debug, Clone)]
pub enum WatchEvent {
    Changed(Vec<PathBuf>),
    #[cfg(target_os = "macos")]
    Arrived(Vec<PathBuf>),
    Rescan,
    Partial,
}

impl WatchEvent {
    pub fn paths(&self) -> Option<&[PathBuf]> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Arrived(paths) => Some(paths),
            Self::Changed(paths) => Some(paths),
            Self::Partial | Self::Rescan => None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Change {
    Unknown(PathBuf),
    Removed(PathBuf),
    Present(PathBuf, Entry),
}

impl Change {
    pub fn path(&self) -> &Path {
        match self {
            Self::Unknown(path) | Self::Removed(path) | Self::Present(path, _) => path,
        }
    }
}

#[derive(Debug, Clone)]
pub enum ChangeEvent {
    Changed(Vec<Change>),
    Rescan,
}

impl From<WatchEvent> for ChangeEvent {
    fn from(event: WatchEvent) -> Self {
        match event {
            #[cfg(target_os = "macos")]
            WatchEvent::Arrived(paths) => {
                Self::Changed(paths.into_iter().map(Change::Unknown).collect())
            }
            WatchEvent::Changed(paths) => {
                Self::Changed(paths.into_iter().map(Change::Unknown).collect())
            }
            WatchEvent::Rescan => Self::Rescan,
            WatchEvent::Partial => Self::Changed(Vec::new()),
        }
    }
}

pub type ChangeCallback = Box<dyn Fn(ChangeEvent) + Send + Sync>;

#[derive(Debug)]
pub enum SizeItem {
    File(u64),
    Dir {
        name: OsString,
        modified: Option<SystemTime>,
    },
    Link,
    Unreadable,
    Skip,
}

pub type Stale = Box<dyn Fn() -> bool + Send + Sync>;

pub type Outdated = Box<dyn Fn() -> bool + Send>;

pub struct Listed {
    pub entries: DirIter,
    pub outdated: Option<Outdated>,
}

impl From<DirIter> for Listed {
    fn from(entries: DirIter) -> Self {
        Self {
            entries,
            outdated: None,
        }
    }
}

pub trait Fs: Send + Sync + 'static {
    fn read_dir(&self, path: &Path) -> io::Result<DirIter>;
    fn read_dir_until(&self, path: &Path, stale: Stale) -> io::Result<Listed> {
        drop(stale);
        self.read_dir(path).map(Listed::from)
    }
    fn stat(&self, path: &Path) -> io::Result<Entry>;
    fn listed_name(&self, path: &Path) -> Option<String> {
        let _ = path;
        None
    }
    fn folds_case(&self, folder: &Path) -> bool {
        let _ = folder;
        cfg!(windows)
    }
    fn watch(&self, path: &Path, on_event: WatchCallback) -> io::Result<Box<dyn Send>>;
    fn watch_changes(&self, path: &Path, on_change: ChangeCallback) -> io::Result<Box<dyn Send>> {
        self.watch(
            path,
            Box::new(move |event| on_change(ChangeEvent::from(event))),
        )
    }
    fn read(&self, path: &Path, max_len: u64) -> io::Result<Vec<u8>>;
    fn read_head(&self, path: &Path, len: u64) -> io::Result<Vec<u8>>;
    fn open(&self, path: &Path) -> io::Result<Box<dyn ReadSeek>> {
        let bytes = self.read(path, OPEN_IN_MEMORY_MAX)?;
        Ok(Box::new(io::Cursor::new(bytes)))
    }
    fn open_sequential(&self, path: &Path) -> io::Result<Box<dyn ReadSeek>> {
        self.open(path)
    }
    fn read_link(&self, path: &Path) -> io::Result<PathBuf> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("read_link({})", path.display()),
        ))
    }
    fn scan_sizes(&self, dir: &Path, each: &mut dyn FnMut(SizeItem)) -> io::Result<()> {
        scan_sizes_by_listing(self, dir, each)
    }
    fn scan_display_sizes(
        &self,
        dir: &Path,
        _seen: &mut std::collections::HashSet<u64>,
        each: &mut dyn FnMut(SizeItem),
    ) -> io::Result<()> {
        self.scan_sizes(dir, each)
    }
    fn archive_facts(&self, folder: &Path) -> io::Result<FolderFacts> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("archive_facts({})", folder.display()),
        ))
    }
    fn watch_tree(&self, path: &Path, on_event: WatchCallback) -> io::Result<Box<dyn Send>> {
        self.watch(path, on_event)
    }
    fn held_up(&self, path: &Path) -> Option<HeldUp> {
        let _ = path;
        None
    }
    fn give_up(&self, path: &Path) {
        let _ = path;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldUp {
    DeviceRereading,
}

pub fn scan_sizes_by_listing<F: Fs + ?Sized>(
    fs: &F,
    dir: &Path,
    each: &mut dyn FnMut(SizeItem),
) -> io::Result<()> {
    for entry in fs.read_dir(dir)? {
        each(match entry {
            Ok(e) => match e.kind {
                EntryKind::File => SizeItem::File(e.size),
                EntryKind::Dir => SizeItem::Dir {
                    name: OsString::from(&*e.name),
                    modified: e.modified,
                },
                EntryKind::Link { .. } => SizeItem::Link,
            },
            Err(_) => SizeItem::Unreadable,
        });
    }
    Ok(())
}

thread_local! {
    static IS_UI_THREAD: Cell<bool> = const { Cell::new(false) };
}

pub fn mark_ui_thread() {
    IS_UI_THREAD.with(|c| c.set(true));
}

pub fn is_ui_thread() -> bool {
    IS_UI_THREAD.with(Cell::get)
}

pub fn is_network_path(path: &Path) -> bool {
    #[cfg(windows)]
    {
        crate::winfs::is_network(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

#[cfg(windows)]
pub fn set_windows_share_check(check: fn(&Path) -> bool) {
    crate::winfs::share::set_check(check);
}

pub fn old_listing() -> bool {
    static ASKED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    cfg!(windows)
        && *ASKED.get_or_init(|| asks_for_old_listing(std::env::var_os("ARKE_OLD_LISTING")))
}

fn asks_for_old_listing(value: Option<OsString>) -> bool {
    value.is_some_and(|value| !value.is_empty() && value != "0")
}

pub fn replace_file(path: &Path, tmp: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    use std::io::Write as _;
    let mut file = std::fs::File::create(tmp)?;
    file.write_all(bytes.as_ref())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(tmp, path)
}

pub fn set_modified(path: &Path, time: SystemTime) -> io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        options
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    }
    #[cfg(not(windows))]
    options.read(true);
    options.open(path)?.set_modified(time)
}

#[track_caller]
pub(crate) fn debug_assert_not_ui_thread(op: &str, path: &Path) {
    debug_assert!(
        !is_ui_thread(),
        "file system call on the UI thread: {op}({})",
        path.display()
    );
}

#[cfg(target_os = "linux")]
fn folds_case(folder: &Path) -> bool {
    use std::os::fd::AsRawFd as _;
    use std::os::unix::ffi::OsStrExt as _;
    const MSDOS: u32 = 0x4d44;
    const EXFAT: u32 = 0x2011_bab0;
    const CIFS: u32 = 0xff53_4d42;
    const SMB2: u32 = 0xfe53_4d42;
    const SMB: u32 = 0x517b;
    const CASEFOLD: libc::c_int = 0x4000_0000;
    let Ok(c_path) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else {
        return false;
    };
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `c_path` is a NUL-terminated string alive for the call, and `stat` has room for
    // the `statfs` the kernel writes.
    if unsafe { libc::statfs(c_path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return false;
    }
    // SAFETY: `statfs` returned 0, so it wrote the whole struct.
    let stat = unsafe { stat.assume_init() };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "statfs magic numbers are 32-bit; the field's width and sign vary by target"
    )]
    let kind = stat.f_type as u32;
    if matches!(kind, MSDOS | EXFAT | CIFS | SMB2 | SMB) {
        return true;
    }
    let Ok(dir) = std::fs::File::open(folder) else {
        return false;
    };
    let mut flags: libc::c_int = 0;
    // SAFETY: the descriptor is the open folder's, alive for the call, and `flags` is the int
    // FS_IOC_GETFLAGS writes.
    let asked = unsafe { libc::ioctl(dir.as_raw_fd(), libc::FS_IOC_GETFLAGS, &raw mut flags) };
    asked == 0 && flags & CASEFOLD != 0
}

#[derive(Debug, Default, Clone, Copy)]
pub struct RealFs;

impl Fs for RealFs {
    fn read_dir(&self, path: &Path) -> io::Result<DirIter> {
        debug_assert_not_ui_thread("read_dir", path);
        #[cfg(windows)]
        if let Some(listed) = crate::winfs::read_dir(path) {
            return listed;
        }
        let rd = std::fs::read_dir(path)?;
        #[cfg(unix)]
        let rd = inode_ordered(rd);
        Ok(Box::new(rd.filter_map(|item| match item {
            Ok(de) => Entry::from_dir_entry(&de).map(Ok),
            Err(err) => Some(Err(err)),
        })))
    }

    fn read_link(&self, path: &Path) -> io::Result<PathBuf> {
        debug_assert_not_ui_thread("read_link", path);
        crate::link::link_target(path)
    }

    fn stat(&self, path: &Path) -> io::Result<Entry> {
        debug_assert_not_ui_thread("stat", path);
        let meta = std::fs::symlink_metadata(path)?;
        let name = path
            .file_name()
            .map_or_default(|n| n.to_string_lossy().into_owned());
        Ok(Entry::from_metadata(&name, &meta, || path.to_path_buf()))
    }

    #[cfg(target_os = "macos")]
    fn listed_name(&self, path: &Path) -> Option<String> {
        if path.is_symlink() {
            return None;
        }
        let canonical = path.canonicalize().ok()?;
        let name = canonical.file_name()?;
        (path.file_name() != Some(name)).then(|| name.to_string_lossy().into_owned())
    }

    #[cfg(windows)]
    fn listed_name(&self, path: &Path) -> Option<String> {
        debug_assert_not_ui_thread("listed_name", path);
        let listed = crate::winfs::listed_name(path)?;
        (path.file_name() != Some(listed.as_os_str()))
            .then(|| listed.to_string_lossy().into_owned())
    }

    #[cfg(target_os = "macos")]
    fn folds_case(&self, folder: &Path) -> bool {
        use std::os::unix::ffi::OsStrExt as _;
        let Ok(path) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: path is NUL-terminated and remains alive throughout pathconf.
        unsafe { libc::pathconf(path.as_ptr(), libc::_PC_CASE_SENSITIVE) == 0 }
    }

    #[cfg(target_os = "linux")]
    fn folds_case(&self, folder: &Path) -> bool {
        debug_assert_not_ui_thread("folds_case", folder);
        folds_case(folder)
    }

    fn read(&self, path: &Path, max_len: u64) -> io::Result<Vec<u8>> {
        use std::io::Read as _;
        debug_assert_not_ui_thread("read", path);
        let file = std::fs::File::open(path)?;
        if file.metadata()?.len() > max_len {
            return Err(io::Error::other(t!("io.too_large").into_owned()));
        }
        let mut bytes = Vec::new();
        file.take(max_len).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn read_head(&self, path: &Path, len: u64) -> io::Result<Vec<u8>> {
        use std::io::Read as _;
        debug_assert_not_ui_thread("read_head", path);
        let file = std::fs::File::open(path)?;
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd as _;
            // SAFETY: the descriptor is the open file's own, alive for the call; the advice only
            // changes how this open file is read ahead.
            let _ = unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_RANDOM) };
        }
        let mut bytes = Vec::new();
        file.take(len).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn ReadSeek>> {
        debug_assert_not_ui_thread("open", path);
        Ok(Box::new(io::BufReader::new(std::fs::File::open(path)?)))
    }

    fn open_sequential(&self, path: &Path) -> io::Result<Box<dyn ReadSeek>> {
        debug_assert_not_ui_thread("open_sequential", path);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            const SEQUENTIAL_SCAN: u32 = 0x0800_0000;
            let file = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(SEQUENTIAL_SCAN)
                .open(path)?;
            Ok(Box::new(file))
        }
        #[cfg(not(windows))]
        {
            Ok(Box::new(std::fs::File::open(path)?))
        }
    }

    fn watch(&self, path: &Path, on_event: WatchCallback) -> io::Result<Box<dyn Send>> {
        debug_assert_not_ui_thread("watch", path);
        watch_with(path, notify::RecursiveMode::NonRecursive, on_event)
    }

    #[cfg(target_os = "macos")]
    fn scan_display_sizes(
        &self,
        dir: &Path,
        seen: &mut std::collections::HashSet<u64>,
        each: &mut dyn FnMut(SizeItem),
    ) -> io::Result<()> {
        debug_assert_not_ui_thread("scan_display_sizes", dir);
        crate::mac_sizes::scan(dir, seen, each)
    }

    #[cfg(windows)]
    fn scan_sizes(&self, dir: &Path, each: &mut dyn FnMut(SizeItem)) -> io::Result<()> {
        debug_assert_not_ui_thread("scan_sizes", dir);
        crate::winfs::scan_sizes(dir, each)
    }

    fn watch_tree(&self, path: &Path, on_event: WatchCallback) -> io::Result<Box<dyn Send>> {
        debug_assert_not_ui_thread("watch_tree", path);
        watch_with(path, notify::RecursiveMode::Recursive, on_event)
    }

    #[cfg(windows)]
    fn watch_changes(&self, path: &Path, on_change: ChangeCallback) -> io::Result<Box<dyn Send>> {
        debug_assert_not_ui_thread("watch_changes", path);
        let on_change: Arc<ChangeCallback> = Arc::new(on_change);
        let target = path.to_path_buf();
        let events = Arc::clone(&on_change);
        let guard = crate::watches::registry().watch(
            path,
            Box::new(move || {
                let sink = crate::winfs::Sink::Changes(Arc::clone(&events));
                let watcher = crate::winfs::DirWatcher::start(&target, false, sink)?;
                Ok(Box::new(watcher) as Box<dyn crate::watches::Armed>)
            }),
            Box::new(move || on_change(ChangeEvent::Rescan)),
        )?;
        Ok(Box::new(guard))
    }
}

#[cfg(unix)]
const INODE_ORDER_FROM: usize = 2000;

#[cfg(unix)]
fn inode_ordered(
    mut rd: std::fs::ReadDir,
) -> impl Iterator<Item = io::Result<std::fs::DirEntry>> + Send {
    use std::os::unix::fs::DirEntryExt;
    let mut first: Vec<io::Result<std::fs::DirEntry>> =
        rd.by_ref().take(INODE_ORDER_FROM + 1).collect();
    if first.len() > INODE_ORDER_FROM {
        first.extend(rd.by_ref());
        first.sort_by_key(|item| item.as_ref().map_or(0, DirEntryExt::ino));
    }
    first.into_iter().chain(rd)
}

fn watch_with(
    path: &Path,
    mode: notify::RecursiveMode,
    on_event: WatchCallback,
) -> io::Result<Box<dyn Send>> {
    let on_event: Arc<WatchCallback> = Arc::new(on_event);
    let target = path.to_path_buf();
    let events = Arc::clone(&on_event);
    let guard = crate::watches::registry().watch(
        path,
        Box::new(move || arm_watcher(&target, mode, Arc::clone(&events))),
        Box::new(move || on_event(WatchEvent::Rescan)),
    )?;
    Ok(Box::new(guard))
}

fn forward(on_event: &WatchCallback, res: notify::Result<notify::Event>) {
    match res {
        Ok(event) if event.need_rescan() => on_event(WatchEvent::Rescan),
        #[cfg(target_os = "macos")]
        Ok(event)
            if matches!(
                event.kind,
                notify::EventKind::Create(_)
                    | notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
            ) =>
        {
            on_event(WatchEvent::Arrived(event.paths))
        }
        Ok(event) => on_event(WatchEvent::Changed(event.paths)),
        Err(_) => on_event(WatchEvent::Rescan),
    }
}

#[cfg(windows)]
struct DirWatch {
    watcher: Option<notify::ReadDirectoryChangesWatcher>,
    closed: std::sync::mpsc::Receiver<notify::windows::MetaEvent>,
}

#[cfg(windows)]
impl crate::watches::Armed for DirWatch {
    fn close(mut self: Box<Self>) {
        const WAIT: std::time::Duration = std::time::Duration::from_secs(2);
        drop(self.watcher.take());
        let deadline = std::time::Instant::now() + WAIT;
        while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
            match self.closed.recv_timeout(left) {
                Ok(notify::windows::MetaEvent::SingleWatchComplete) | Err(_) => break,
                Ok(_) => {}
            }
        }
    }
}

#[cfg(windows)]
impl crate::watches::Armed for crate::winfs::DirWatcher {
    fn close(self: Box<Self>) {
        (*self).close();
    }
}

#[cfg(windows)]
fn arm_watcher(
    path: &Path,
    mode: notify::RecursiveMode,
    on_event: Arc<WatchCallback>,
) -> io::Result<Box<dyn crate::watches::Armed>> {
    use notify::Watcher;
    if mode == notify::RecursiveMode::NonRecursive {
        let sink = crate::winfs::Sink::Paths(on_event);
        return Ok(Box::new(crate::winfs::DirWatcher::start(
            path, false, sink,
        )?));
    }
    let (closed_tx, closed) = std::sync::mpsc::channel();
    #[expect(
        clippy::disallowed_types,
        reason = "notify's own API takes a std mutex here"
    )]
    let handler: Arc<std::sync::Mutex<dyn notify::EventHandler>> = Arc::new(std::sync::Mutex::new(
        move |res: notify::Result<notify::Event>| forward(&on_event, res),
    ));
    let mut watcher = notify::ReadDirectoryChangesWatcher::create(handler, closed_tx)
        .map_err(io::Error::other)?;
    watcher.watch(path, mode).map_err(io::Error::other)?;
    Ok(Box::new(DirWatch {
        watcher: Some(watcher),
        closed,
    }))
}

#[cfg(target_family = "wasm")]
use crate::told::arm_watcher;

#[cfg(not(any(windows, target_family = "wasm")))]
struct DirWatch(
    #[expect(
        dead_code,
        reason = "held to keep watching; dropping it stops the watch"
    )]
    notify::RecommendedWatcher,
);

#[cfg(not(any(windows, target_family = "wasm")))]
impl crate::watches::Armed for DirWatch {
    fn close(self: Box<Self>) {}
}

#[cfg(not(any(windows, target_family = "wasm")))]
fn arm_watcher(
    path: &Path,
    mode: notify::RecursiveMode,
    on_event: Arc<WatchCallback>,
) -> io::Result<Box<dyn crate::watches::Armed>> {
    use notify::Watcher;
    #[cfg(target_os = "linux")]
    if mode == notify::RecursiveMode::Recursive {
        return crate::tree_watch::arm(path, on_event);
    }
    #[cfg(target_os = "macos")]
    let (canonical, original) = (path.canonicalize()?, path.to_owned());
    #[cfg(target_os = "macos")]
    let path = canonical.clone();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        #[cfg(target_os = "macos")]
        let res = res.map(|mut event| {
            if canonical != original {
                for changed in &mut event.paths {
                    if let Ok(relative) = changed.strip_prefix(&canonical) {
                        *changed = original.join(relative);
                    }
                }
            }
            event
        });
        forward(&on_event, res);
    })
    .map_err(io::Error::other)?;
    watcher
        .watch(path.as_ref(), mode)
        .map_err(io::Error::other)?;
    Ok(Box::new(DirWatch(watcher)))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use parking_lot::Mutex;
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    #[test]
    fn overflowing_watch_asks_for_a_rescan_and_keeps_watching() {
        const FILES: usize = 1200;
        const WAIT: Duration = Duration::from_secs(60);
        let tmp_dir = tempfile::tempdir().unwrap();
        let dir = tmp_dir.path().to_path_buf();
        let seen: Arc<Mutex<HashSet<String>>> = Arc::default();
        let rescans = Arc::new(AtomicUsize::new(0));
        let (seen2, rescans2) = (Arc::clone(&seen), Arc::clone(&rescans));
        let created = Arc::new(AtomicBool::new(false));
        let busy = Arc::clone(&created);
        let watch = RealFs
            .watch(
                &dir,
                Box::new(move |event| {
                    while !busy.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    match event {
                        WatchEvent::Changed(paths) => seen2.lock().extend(
                            paths
                                .iter()
                                .filter_map(|p| p.file_name())
                                .map(|n| n.to_string_lossy().into_owned()),
                        ),
                        WatchEvent::Rescan => {
                            rescans2.fetch_add(1, Ordering::Relaxed);
                        }
                        WatchEvent::Partial => {}
                    }
                }),
            )
            .unwrap();
        std::fs::write(dir.join("first.txt"), b"x").unwrap();
        let padding = "x".repeat(124);
        for i in 0..FILES {
            std::fs::create_dir(dir.join(format!("extracted-{i:05}-{padding}"))).unwrap();
        }
        created.store(true, Ordering::Relaxed);
        let got = || {
            seen.lock()
                .iter()
                .filter(|n| n.starts_with("extracted-"))
                .count()
        };
        let deadline = Instant::now() + WAIT;
        while rescans.load(Ordering::Relaxed) == 0 && got() < FILES {
            assert!(
                Instant::now() < deadline,
                "changes were lost without asking for a rescan: saw {} of {FILES}",
                got()
            );
            std::thread::sleep(Duration::from_millis(20));
        }

        std::fs::write(dir.join("after.txt"), b"y").unwrap();
        let deadline = Instant::now() + WAIT;
        while !seen.lock().contains("after.txt") {
            assert!(
                Instant::now() < deadline,
                "the watch stopped after the overflow"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(watch);
    }

    #[test]
    fn a_held_folder_moves_and_one_that_stays_is_watched_again() {
        const WAIT: Duration = Duration::from_secs(10);
        let tmp_dir = tempfile::tempdir().unwrap();
        let base = tmp_dir.path().to_path_buf();
        let folder = base.join("FolderA");
        std::fs::create_dir_all(folder.join("dev")).unwrap();
        let inside = RealFs
            .watch_changes(&folder.join("dev"), Box::new(|_: ChangeEvent| {}))
            .unwrap();
        let done = base.join("Done");
        assert!(
            std::fs::rename(&folder, &done).is_err(),
            "the watch inside keeps the folder where it is"
        );
        let hold = crate::watches::hold([folder.as_path()]);
        std::fs::rename(&folder, &done).unwrap();
        drop(hold);
        assert!(done.join("dev").is_dir());
        drop(inside);

        let stays = done.join("dev");
        let (tx, rx) = flume::unbounded();
        let watch = RealFs
            .watch_changes(
                &stays,
                Box::new(move |event: ChangeEvent| {
                    let _ = tx.send(event);
                }),
            )
            .unwrap();
        let hold = crate::watches::hold([done.as_path()]);
        std::fs::write(stays.join("while-held.txt"), b"x").unwrap();
        drop(hold);
        let rescanned = rx
            .recv_timeout(WAIT)
            .is_ok_and(|event| matches!(event, ChangeEvent::Rescan));
        assert!(rescanned, "what changed while held is relisted");
        std::fs::write(stays.join("after.txt"), b"y").unwrap();
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let event = rx
                .recv_timeout(left)
                .expect("the folder is watched again after the hold");
            if let ChangeEvent::Changed(changes) = event
                && changes
                    .iter()
                    .any(|c| c.path().file_name() == Some(std::ffi::OsStr::new("after.txt")))
            {
                break;
            }
        }
        drop(watch);
    }
}

#[cfg(all(test, unix))]
mod inode_order_tests {
    use super::*;
    use std::os::unix::fs::DirEntryExt;

    #[test]
    fn a_big_folder_is_listed_in_inode_order() {
        let tmp = tempfile::tempdir().unwrap();
        let big = tmp.path().join("big");
        std::fs::create_dir(&big).unwrap();
        for i in 0..=INODE_ORDER_FROM {
            std::fs::write(big.join(format!("f{i}")), b"").unwrap();
        }
        let inodes: Vec<u64> = inode_ordered(std::fs::read_dir(&big).unwrap())
            .map(|item| item.unwrap().ino())
            .collect();
        assert_eq!(inodes.len(), INODE_ORDER_FROM + 1);
        assert!(inodes.is_sorted(), "in inode order");
        assert_eq!(RealFs.read_dir(&big).unwrap().count(), INODE_ORDER_FROM + 1);

        let small = tmp.path().join("small");
        std::fs::create_dir(&small).unwrap();
        for i in 0..10 {
            std::fs::write(small.join(format!("f{i}")), b"").unwrap();
        }
        let listed: Vec<u64> = std::fs::read_dir(&small)
            .unwrap()
            .map(|item| item.unwrap().ino())
            .collect();
        let streamed: Vec<u64> = inode_ordered(std::fs::read_dir(&small).unwrap())
            .map(|item| item.unwrap().ino())
            .collect();
        assert_eq!(streamed, listed);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod folds_case_tests {
    use super::*;

    #[test]
    fn linux_file_systems_tell_case_apart() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(!RealFs.folds_case(tmp.path()));
        assert!(!RealFs.folds_case(&tmp.path().join("missing")));
        assert!(!RealFs.folds_case(Path::new("/proc")));
    }

    #[test]
    fn a_fat_disk_folds_case() {
        let efi = Path::new("/boot/efi");
        let on_fat = std::fs::read_to_string("/proc/self/mounts").is_ok_and(|mounts| {
            mounts.lines().any(|line| {
                let mut fields = line.split(' ').skip(1);
                (fields.next(), fields.next()) == (Some("/boot/efi"), Some("vfat"))
            })
        });
        if on_fat {
            assert!(RealFs.folds_case(efi));
        }
    }
}

#[cfg(test)]
mod read_rest_tests {
    use super::read_rest_of;
    use std::cell::Cell;
    use std::io::{self, Cursor, Read, Seek, SeekFrom};

    struct Counted {
        inner: Cursor<Vec<u8>>,
        read: usize,
    }

    impl Read for Counted {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.inner.read(buf)?;
            self.read += n;
            Ok(n)
        }
    }

    impl Seek for Counted {
        fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
            self.inner.seek(pos)
        }
    }

    fn file(len: usize) -> (Vec<u8>, Counted) {
        let content: Vec<u8> = (0..len).map(|i| u8::try_from(i % 251).unwrap()).collect();
        let counted = Counted {
            inner: Cursor::new(content.clone()),
            read: 0,
        };
        (content, counted)
    }

    #[test]
    fn the_rest_is_read_in_doubling_pieces() {
        let (content, mut counted) = file(1000);
        let asked = Cell::new(0);
        let keep = || {
            asked.set(asked.get() + 1);
            true
        };
        let bytes = read_rest_of(&mut counted, content[..10].to_vec(), 1 << 20, &keep).unwrap();
        assert_eq!(bytes, content);
        assert_eq!(asked.get(), 7, "one look before each piece");
        assert_eq!(counted.read, 990, "the head isn't read again");
    }

    #[test]
    fn a_read_let_go_stops_before_the_next_piece() {
        let (content, mut counted) = file(1000);
        let asked = Cell::new(0);
        let keep = || {
            asked.set(asked.get() + 1);
            asked.get() <= 2
        };
        let err = read_rest_of(&mut counted, content[..10].to_vec(), 1 << 20, &keep).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
        assert_eq!(counted.read, 30);
    }

    #[test]
    fn a_file_too_long_is_not_read() {
        let (content, mut counted) = file(1000);
        assert!(read_rest_of(&mut counted, content[..10].to_vec(), 999, &|| true).is_err());
        assert_eq!(counted.read, 0);
        let (content, mut counted) = file(1000);
        let bytes = read_rest_of(&mut counted, content[..10].to_vec(), 1000, &|| true).unwrap();
        assert_eq!(bytes, content);
    }

    #[test]
    fn a_head_that_is_the_whole_file_reads_nothing_more() {
        let (content, mut counted) = file(10);
        let bytes = read_rest_of(&mut counted, content.clone(), 1 << 20, &|| true).unwrap();
        assert_eq!(bytes, content);
        assert_eq!(counted.read, 0);
    }
}

#[cfg(test)]
mod old_listing_tests {
    use super::asks_for_old_listing;

    #[test]
    fn the_old_listing_is_asked_for_with_anything_but_0() {
        for value in [None, Some(""), Some("0")] {
            assert!(!asks_for_old_listing(value.map(Into::into)), "{value:?}");
        }
        for value in ["1", "true"] {
            assert!(asks_for_old_listing(Some(value.into())), "{value}");
        }
    }
}

#[cfg(test)]
mod replace_tests {
    use super::*;

    #[test]
    fn a_replaced_file_has_the_new_content_and_no_temporary_file_is_left() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let dir = tmp_dir.path().to_path_buf();
        let path = dir.join("settings.json");
        let tmp = dir.join("settings.json.tmp");
        std::fs::write(&path, "old").unwrap();
        replace_file(&path, &tmp, "new content").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new content");
        assert!(!tmp.exists());
        replace_file(&path, &tmp, b"bytes too").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"bytes too");
    }
}
