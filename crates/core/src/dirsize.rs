// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use std::ops::AddAssign;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use crate::entry::{Entry, EntryKind};
use crate::fs::{Fs, SizeItem};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DirSize {
    pub bytes: u64,
    pub files: u64,
    pub partial: bool,
}

impl AddAssign for DirSize {
    fn add_assign(&mut self, other: Self) {
        self.bytes += other.bytes;
        self.files += other.files;
        self.partial |= other.partial;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubSize {
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
    pub size: DirSize,
}

type SubDir = (PathBuf, Option<SystemTime>);

pub struct SizeWalk<'a> {
    pub cancel: &'a AtomicBool,
    pub turn: Option<&'a parking_lot::Mutex<()>>,
    pub known: &'a dyn Fn(&Path, Option<SystemTime>) -> Option<DirSize>,
}

fn none_known(_: &Path, _: Option<SystemTime>) -> Option<DirSize> {
    None
}

#[expect(
    clippy::significant_drop_tightening,
    reason = "the disk's turn is held for the whole listing, then handed on fairly"
)]
fn scan(
    seen: &mut Option<std::collections::HashSet<u64>>,
    fs: &dyn Fs,
    dir: &Path,
    turn: Option<&parking_lot::Mutex<()>>,
    total: &mut DirSize,
) -> Option<Vec<SubDir>> {
    let mut dirs = Vec::new();
    let held = turn.map(parking_lot::Mutex::lock);
    let mut each = |item: SizeItem| match item {
        SizeItem::File(bytes) => {
            total.bytes += bytes;
            total.files += 1;
        }
        SizeItem::Dir { name, modified } => dirs.push((dir.join(name), modified)),
        SizeItem::Unreadable => total.partial = true,
        SizeItem::Link | SizeItem::Skip => {}
    };
    let listed = match seen {
        Some(ids) => fs.scan_display_sizes(dir, ids, &mut each),
        None => fs.scan_sizes(dir, &mut each),
    };
    if let Some(held) = held {
        parking_lot::MutexGuard::unlock_fair(held);
    }
    listed.ok()?;
    Some(dirs)
}

pub fn dir_size(fs: &dyn Fs, path: &Path, cancel: &AtomicBool) -> Option<DirSize> {
    let walk = SizeWalk {
        cancel,
        turn: None,
        known: &none_known,
    };
    dir_size_with(&mut None, fs, path, &walk, &mut |_| {})
}

fn dir_size_with(
    seen: &mut Option<std::collections::HashSet<u64>>,
    fs: &dyn Fs,
    path: &Path,
    walk: &SizeWalk<'_>,
    progress: &mut dyn FnMut(u64),
) -> Option<DirSize> {
    crate::fs::debug_assert_not_ui_thread("dir_size", path);
    let mut total = DirSize::default();
    let mut stack: Vec<PathBuf> = vec![path.to_path_buf()];
    let mut first = true;
    while let Some(dir) = stack.pop() {
        if walk.cancel.load(Ordering::Relaxed) {
            return None;
        }
        let before = total.bytes;
        match scan(seen, fs, &dir, walk.turn, &mut total) {
            Some(dirs) => {
                for (sub, modified) in dirs {
                    match (walk.known)(&sub, modified) {
                        Some(size) => total += size,
                        None => stack.push(sub),
                    }
                }
            }
            None if first => return None,
            None => total.partial = true,
        }
        progress(total.bytes - before);
        first = false;
    }
    Some(total)
}

pub fn dir_size_tree(
    fs: &dyn Fs,
    path: &Path,
    depth: usize,
    cancel: &AtomicBool,
    found: &mut dyn FnMut(SubSize),
) -> Option<DirSize> {
    let walk = SizeWalk {
        cancel,
        turn: None,
        known: &none_known,
    };
    dir_size_tree_with(fs, path, depth, &walk, found)
}

pub fn display_size_tree(
    fs: &dyn Fs,
    path: &Path,
    depth: usize,
    cancel: &AtomicBool,
    found: &mut dyn FnMut(SubSize),
) -> Option<DirSize> {
    let walk = SizeWalk {
        cancel,
        turn: None,
        known: &none_known,
    };
    display_size_tree_with(fs, path, depth, &walk, found)
}

pub fn dir_size_tree_with(
    fs: &dyn Fs,
    path: &Path,
    depth: usize,
    walk: &SizeWalk<'_>,
    found: &mut dyn FnMut(SubSize),
) -> Option<DirSize> {
    tree(&mut None, fs, path, depth, walk, found, &mut |_| {})
}
pub fn display_size_tree_with(
    fs: &dyn Fs,
    path: &Path,
    depth: usize,
    walk: &SizeWalk<'_>,
    found: &mut dyn FnMut(SubSize),
) -> Option<DirSize> {
    display_size_with_progress(fs, path, depth, walk, found, &mut |_| {})
}

/// Reports increments of allocated bytes, including reused subtrees exactly once.
pub fn display_size_with_progress(
    fs: &dyn Fs,
    path: &Path,
    depth: usize,
    walk: &SizeWalk<'_>,
    found: &mut dyn FnMut(SubSize),
    progress: &mut dyn FnMut(u64),
) -> Option<DirSize> {
    tree(
        &mut cfg!(target_os = "macos").then(std::collections::HashSet::new),
        fs,
        path,
        depth,
        walk,
        found,
        progress,
    )
}
fn tree(
    seen: &mut Option<std::collections::HashSet<u64>>,
    fs: &dyn Fs,
    path: &Path,
    depth: usize,
    walk: &SizeWalk<'_>,
    found: &mut dyn FnMut(SubSize),
    progress: &mut dyn FnMut(u64),
) -> Option<DirSize> {
    crate::fs::debug_assert_not_ui_thread("dir_size_tree", path);
    if depth == 0 {
        return dir_size_with(seen, fs, path, walk, progress);
    }
    if walk.cancel.load(Ordering::Relaxed) {
        return None;
    }
    let mut total = DirSize::default();
    let dirs = scan(seen, fs, path, walk.turn, &mut total)?;
    progress(total.bytes);
    for (dir, modified) in dirs {
        if let Some(size) = (walk.known)(&dir, modified) {
            total += size;
            progress(size.bytes);
            continue;
        }
        match tree(seen, fs, &dir, depth - 1, walk, found, progress) {
            Some(size) => {
                total += size;
                found(SubSize {
                    path: dir,
                    modified,
                    size,
                });
            }
            None if walk.cancel.load(Ordering::Relaxed) => return None,
            None => total.partial = true,
        }
    }
    Some(total)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub bytes: u64,
    pub on_disk: u64,
    pub files: u64,
    pub folders: u64,
    pub partial: bool,
    pub categories: [u64; CATEGORY_COUNT],
}

impl AddAssign for Usage {
    fn add_assign(&mut self, other: Self) {
        self.bytes += other.bytes;
        self.on_disk += other.on_disk;
        self.files += other.files;
        self.folders += other.folders;
        self.partial |= other.partial;
        for (mine, theirs) in self.categories.iter_mut().zip(other.categories) {
            *mine += theirs;
        }
    }
}

pub const fn round_to_clusters(size: u64, cluster: u64) -> u64 {
    if cluster == 0 {
        size
    } else {
        size.div_ceil(cluster).saturating_mul(cluster)
    }
}

pub const fn file_on_disk(entry: &Entry, cluster: u64) -> u64 {
    if entry.is_cloud_placeholder() {
        0
    } else {
        round_to_clusters(entry.size, cluster)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Code,
    Video,
    Images,
    Documents,
    Audio,
    Archives,
    Other,
}

pub const CATEGORY_COUNT: usize = 7;

impl Category {
    pub const ALL: [Self; CATEGORY_COUNT] = [
        Self::Code,
        Self::Video,
        Self::Images,
        Self::Documents,
        Self::Audio,
        Self::Archives,
        Self::Other,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub fn of_extension(ext: &str) -> Self {
        use crate::filetype::{FileKind, kind_for_extension};
        if matches!(
            ext,
            "obj"
                | "o"
                | "pdb"
                | "class"
                | "jar"
                | "rlib"
                | "rmeta"
                | "lib"
                | "a"
                | "pyc"
                | "map"
                | "lock"
                | "ilk"
                | "exp"
                | "idb"
                | "d"
                | "gcno"
                | "gcda"
                | "wasm"
        ) {
            return Self::Code;
        }
        match kind_for_extension(ext) {
            FileKind::Code | FileKind::Executable => Self::Code,
            FileKind::Video => Self::Video,
            FileKind::Image => Self::Images,
            FileKind::Document
            | FileKind::Pdf
            | FileKind::Spreadsheet
            | FileKind::Presentation
            | FileKind::Text => Self::Documents,
            FileKind::Audio => Self::Audio,
            FileKind::Archive | FileKind::DiskImage => Self::Archives,
            _ => Self::Other,
        }
    }

    pub fn of(entry: &Entry) -> Self {
        Self::of_extension(entry.extension())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Space {
    pub usage: Usage,
    pub children: Vec<(PathBuf, u64)>,
}

impl Space {
    pub fn largest(&self, n: usize) -> Vec<(PathBuf, u64)> {
        let mut all: Vec<&(PathBuf, u64)> = self
            .children
            .iter()
            .filter(|(_, bytes)| *bytes > 0)
            .collect();
        all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        all.truncate(n);
        all.into_iter().cloned().collect()
    }
}

const ATTR_SPARSE_OR_COMPRESSED: u32 = 0x200 | 0x800;
const ATTR_REPARSE_POINT: u32 = 0x400;
const ATTR_CLOUD_PIN: u32 = 0x8_0000 | 0x10_0000;

fn takes_less_than_its_size(entry: &Entry) -> bool {
    !entry.is_cloud_placeholder()
        && (entry.packed
            || entry.attributes & ATTR_SPARSE_OR_COMPRESSED != 0
            || entry.attributes & (ATTR_REPARSE_POINT | ATTR_CLOUD_PIN) == ATTR_REPARSE_POINT)
}

fn stored_on_disk(path: &Path, cluster: u64) -> Option<u64> {
    real_on_disk(path).map(|stored| round_to_clusters(stored, cluster))
}

pub fn count_file(total: &mut Usage, entry: &Entry, cluster: u64) {
    count_with(total, entry, file_on_disk(entry, cluster));
}

pub fn count_file_in(total: &mut Usage, entry: &Entry, dir: &Path, cluster: u64) {
    let mut on_disk = file_on_disk(entry, cluster);
    if takes_less_than_its_size(entry) {
        on_disk = stored_on_disk(&dir.join(&*entry.name), cluster).unwrap_or(on_disk);
    }
    count_with(total, entry, on_disk);
}

#[cfg(windows)]
fn real_on_disk(path: &Path) -> Option<u64> {
    crate::winfs::allocated_size(path)
}

#[cfg(not(windows))]
fn real_on_disk(_path: &Path) -> Option<u64> {
    None
}

fn count_with(total: &mut Usage, entry: &Entry, on_disk: u64) {
    total.bytes += entry.size;
    total.on_disk += on_disk;
    total.files += 1;
    total.categories[Category::of(entry).index()] += entry.size;
}

const WALKERS: usize = 4;

const PROGRESS_TICK: std::time::Duration = std::time::Duration::from_millis(100);

pub fn usage(
    fs: &dyn Fs,
    root: &Path,
    cluster: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&Space),
) -> Option<Space> {
    crate::fs::debug_assert_not_ui_thread("usage", root);
    let mut space = Space::default();
    let mut todo: Vec<(PathBuf, usize)> = Vec::new();
    match fs.read_dir(root) {
        Ok(entries) => {
            for entry in entries {
                match entry {
                    Ok(e) => match e.kind {
                        EntryKind::File => count_file_in(&mut space.usage, &e, root, cluster),
                        EntryKind::Dir => {
                            space.usage.folders += 1;
                            let path = root.join(&*e.name);
                            space.children.push((path.clone(), 0));
                            todo.push((path, space.children.len() - 1));
                        }
                        EntryKind::Link { .. } => {}
                    },
                    Err(_) => space.usage.partial = true,
                }
            }
        }
        Err(_) => space.usage.partial = true,
    }
    progress(&space);
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    if todo.is_empty() {
        return Some(space);
    }
    let walk = Walk {
        state: parking_lot::Mutex::new(WalkState {
            space,
            todo,
            groups: Vec::new(),
            busy: 0,
            walkers: WALKERS,
        }),
        work: parking_lot::Condvar::new(),
        finished: parking_lot::Condvar::new(),
    };
    run_walkers(fs, cluster, cancel, &walk, |s| s.space.clone(), progress);
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    Some(walk.state.into_inner().space)
}

pub fn usage_of_many(
    fs: &dyn Fs,
    roots: Vec<(PathBuf, usize)>,
    groups: usize,
    cluster: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&[Usage]),
) -> Option<Vec<Usage>> {
    if roots.is_empty() {
        return if cancel.load(Ordering::Relaxed) {
            None
        } else {
            Some(vec![Usage::default(); groups])
        };
    }
    crate::fs::debug_assert_not_ui_thread("usage_of_many", &roots[0].0);
    let walk = Walk {
        state: parking_lot::Mutex::new(WalkState {
            space: Space {
                usage: Usage::default(),
                children: vec![(PathBuf::new(), 0); groups],
            },
            todo: roots,
            groups: vec![Usage::default(); groups],
            busy: 0,
            walkers: WALKERS,
        }),
        work: parking_lot::Condvar::new(),
        finished: parking_lot::Condvar::new(),
    };
    run_walkers(
        fs,
        cluster,
        cancel,
        &walk,
        |s| s.groups.clone(),
        &mut |groups: &Vec<Usage>| progress(groups),
    );
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    Some(walk.state.into_inner().groups)
}

fn run_walkers<T>(
    fs: &dyn Fs,
    cluster: u64,
    cancel: &AtomicBool,
    walk: &Walk,
    snapshot: impl Fn(&WalkState) -> T,
    report: &mut dyn FnMut(&T),
) {
    std::thread::scope(|scope| {
        let mut walkers = Vec::with_capacity(WALKERS);
        for _ in 0..WALKERS {
            walkers.push(scope.spawn(|| walker(fs, cluster, cancel, walk)));
        }
        let mut state = walk.state.lock();
        while !(cancel.load(Ordering::Relaxed)
            || (state.todo.is_empty() && state.busy == 0)
            || state.walkers == 0)
        {
            walk.finished.wait_for(&mut state, PROGRESS_TICK);
            let shot = snapshot(&state);
            drop(state);
            report(&shot);
            state = walk.state.lock();
        }
        if !state.todo.is_empty() {
            state.space.usage.partial = true;
            let st = &mut *state;
            for (_, group) in &st.todo {
                if let Some(g) = st.groups.get_mut(*group) {
                    g.partial = true;
                }
            }
        }
        drop(state);
        walk.work.notify_all();
        for walker in walkers {
            if walker.join().is_err() {
                log::warn!("a folder size walker panicked");
            }
        }
    });
}

struct Walk {
    state: parking_lot::Mutex<WalkState>,
    work: parking_lot::Condvar,
    finished: parking_lot::Condvar,
}

struct WalkState {
    space: Space,
    todo: Vec<(PathBuf, usize)>,
    groups: Vec<Usage>,
    busy: usize,
    walkers: usize,
}

struct Leaving<'a> {
    walk: &'a Walk,
    listing: bool,
    child: usize,
}

impl Drop for Leaving<'_> {
    fn drop(&mut self) {
        let mut state = self.walk.state.lock();
        if self.listing {
            state.busy -= 1;
            state.space.usage.partial = true;
            let child = self.child;
            if let Some(g) = state.groups.get_mut(child) {
                g.partial = true;
            }
        }
        state.walkers -= 1;
        drop(state);
        self.walk.work.notify_all();
        self.walk.finished.notify_all();
    }
}

#[expect(
    clippy::significant_drop_tightening,
    reason = "the lock is taken back after each folder; waiting releases it"
)]
fn walker(fs: &dyn Fs, cluster: u64, cancel: &AtomicBool, walk: &Walk) {
    let mut leaving = Leaving {
        walk,
        listing: false,
        child: 0,
    };
    let mut state = walk.state.lock();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let Some((dir, child)) = state.todo.pop() else {
            if state.busy == 0 {
                return;
            }
            walk.work.wait(&mut state);
            continue;
        };
        state.busy += 1;
        leaving.listing = true;
        leaving.child = child;
        drop(state);
        let mut usage = Usage::default();
        let mut bytes = 0;
        let mut found: Vec<(PathBuf, usize)> = Vec::new();
        match fs.read_dir(&dir) {
            Ok(entries) => {
                for entry in entries {
                    match entry {
                        Ok(e) => match e.kind {
                            EntryKind::File => {
                                count_file_in(&mut usage, &e, &dir, cluster);
                                bytes += e.size;
                            }
                            EntryKind::Dir => {
                                usage.folders += 1;
                                found.push((dir.join(&*e.name), child));
                            }
                            EntryKind::Link { .. } => {}
                        },
                        Err(_) => usage.partial = true,
                    }
                }
            }
            Err(_) => usage.partial = true,
        }
        state = walk.state.lock();
        state.space.usage += usage;
        state.space.children[child].1 += bytes;
        if let Some(g) = state.groups.get_mut(child) {
            *g += usage;
        }
        let more = !found.is_empty();
        state.todo.extend(found);
        state.busy -= 1;
        leaving.listing = false;
        if more {
            walk.work.notify_all();
        } else if state.todo.is_empty() && state.busy == 0 {
            walk.work.notify_all();
            walk.finished.notify_all();
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profiles {
    pub dir: PathBuf,
    pub mine: Option<PathBuf>,
}

impl Profiles {
    pub fn hides(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        name != "public"
            && !self.mine.as_deref().is_some_and(|mine| {
                mine.file_name()
                    .is_some_and(|m| m.to_string_lossy().to_lowercase() == name)
                    && mine
                        .parent()
                        .and_then(|p| below(p, &self.dir))
                        .is_some_and(|rest| rest.is_empty())
            })
    }

    pub fn hidden(&self, path: &Path) -> bool {
        below(path, &self.dir)
            .and_then(|rest| rest.first().map(|owner| self.hides(owner)))
            .unwrap_or(false)
    }

    pub fn way_down(&self, path: &Path) -> Option<Vec<String>> {
        below(&self.dir, path)
    }
}

fn below(path: &Path, base: &Path) -> Option<Vec<String>> {
    let mut parts = path.components();
    for want in base.components() {
        let got = parts.next()?;
        let (got, want) = (got.as_os_str(), want.as_os_str());
        if !got.eq_ignore_ascii_case(want)
            && got.to_string_lossy().to_lowercase() != want.to_string_lossy().to_lowercase()
        {
            return None;
        }
    }
    Some(
        parts
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect(),
    )
}

#[derive(Debug)]
struct ReadToEnd(&'static str);

impl std::fmt::Display for ReadToEnd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for ReadToEnd {}

pub fn listed_to_end(err: &std::io::Error) -> bool {
    matches!(err.get_ref(), Some(e) if e.is::<ReadToEnd>())
}

#[expect(
    clippy::too_many_lines,
    reason = "one pass over the streamed listing, its state shared by the steps"
)]
pub fn usage_from_listing(
    journal: &dyn crate::journal::Journal,
    fs: &dyn Fs,
    dir: &Path,
    cluster: u64,
    profiles: Option<&Profiles>,
    cancel: &AtomicBool,
) -> std::io::Result<Space> {
    use crate::journal::LISTED_ROOT;
    const OUT: u32 = u32::MAX;
    const TARGET: u32 = u32::MAX - 1;
    const OFF: u16 = u16::MAX;
    if profiles.is_some_and(|p| p.hidden(dir)) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the file table is listed without what is in other people's profiles",
        ));
    }
    let way_down = profiles.and_then(|p| p.way_down(dir).map(|way| (p, way)));
    let volume: PathBuf = dir.components().take(2).collect();
    let wanted: Vec<String> = dir
        .components()
        .skip(2)
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect();
    let mut level: Vec<u16> = Vec::new();
    let mut slot: Vec<u32> = Vec::new();
    let mut space = Space::default();
    let mut found = wanted.is_empty();
    let mut target_unlisted = false;
    let mut dirs: std::collections::HashMap<u32, (u32, String)> = std::collections::HashMap::new();
    let mut target_ix = LISTED_ROOT;
    let mut unlisted: Vec<(u32, u32)> = Vec::new();
    let mut stored: Vec<(u32, String, u64)> = Vec::new();
    let mut sink = |batch: Vec<crate::journal::Listed>| -> bool {
        for item in batch {
            let ix = u32::try_from(level.len()).unwrap_or(OUT);
            let (parent_level, parent_slot) = if item.parent == LISTED_ROOT {
                (0, if wanted.is_empty() { TARGET } else { OUT })
            } else {
                let p = item.parent as usize;
                (
                    level.get(p).copied().unwrap_or(OFF),
                    slot.get(p).copied().unwrap_or(OUT),
                )
            };
            let is_dir = item.attributes & 0x10 != 0 && !item.link;
            let mut here_level = OFF;
            let mut here_slot = OUT;
            if parent_slot == OUT {
                if parent_level != OFF
                    && let Some(name) = wanted.get(usize::from(parent_level))
                    && is_dir
                    && item.name.to_lowercase() == *name
                {
                    here_level = parent_level + 1;
                    if !crate::index::descends_into(&item.to_entry()) {
                        target_unlisted = true;
                    }
                    if usize::from(here_level) == wanted.len() {
                        here_slot = TARGET;
                        target_ix = ix;
                        found = true;
                        here_level = 0;
                    }
                }
            } else if !item.link {
                if is_dir {
                    space.usage.folders += 1;
                    here_slot = if parent_slot == TARGET {
                        space.children.push((dir.join(&item.name), 0));
                        u32::try_from(space.children.len() - 1).unwrap_or(OUT)
                    } else {
                        parent_slot
                    };
                    let descends = crate::index::descends_into(&item.to_entry());
                    if !descends {
                        unlisted.push((ix, here_slot));
                    }
                    if let Some((profiles, way)) = &way_down
                        && parent_level != OFF
                    {
                        if let Some(next) = way.get(usize::from(parent_level)) {
                            if item.name.to_lowercase() == *next {
                                here_level = parent_level + 1;
                            }
                        } else if descends && profiles.hides(&item.name) {
                            unlisted.push((ix, here_slot));
                        }
                    }
                    if !descends {
                        here_slot = OUT;
                        here_level = OFF;
                    }
                    dirs.insert(ix, (item.parent, item.name));
                } else {
                    let entry = item.to_entry();
                    count_file(&mut space.usage, &entry, cluster);
                    if takes_less_than_its_size(&entry) {
                        stored.push((
                            item.parent,
                            item.name.clone(),
                            file_on_disk(&entry, cluster),
                        ));
                    }
                    if parent_slot != TARGET
                        && let Some(child) = space.children.get_mut(parent_slot as usize)
                    {
                        child.1 += item.size;
                    }
                }
            }
            level.push(here_level);
            slot.push(here_slot);
        }
        !cancel.load(Ordering::Relaxed)
    };
    journal.list(&volume_root(&volume), &mut sink)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(std::io::ErrorKind::Interrupted.into());
    }
    if !found {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            ReadToEnd("not in the file table listing"),
        ));
    }
    if target_unlisted {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            ReadToEnd("the file table listing doesn't go into it"),
        ));
    }
    for (parent, name, estimate) in stored {
        if cancel.load(Ordering::Relaxed) {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let path = listed_path(dir, target_ix, &dirs, parent).join(name);
        if let Some(real) = stored_on_disk(&path, cluster) {
            space.usage.on_disk = space.usage.on_disk.saturating_sub(estimate) + real;
        }
    }
    let paths = unlisted
        .into_iter()
        .map(|(ix, slot)| (listed_path(dir, target_ix, &dirs, ix), slot));
    add_walks(fs, paths, cluster, cancel, &mut space)?;
    Ok(space)
}

fn listed_path(
    dir: &Path,
    dir_ix: u32,
    dirs: &std::collections::HashMap<u32, (u32, String)>,
    ix: u32,
) -> PathBuf {
    let mut names = Vec::new();
    let mut at = ix;
    while at != dir_ix
        && let Some((parent, name)) = dirs.get(&at)
    {
        names.push(name.as_str());
        at = *parent;
    }
    names.iter().rev().fold(dir.to_path_buf(), |p, n| p.join(n))
}

fn add_walks(
    fs: &dyn Fs,
    folders: impl Iterator<Item = (PathBuf, u32)>,
    cluster: u64,
    cancel: &AtomicBool,
    space: &mut Space,
) -> std::io::Result<()> {
    for (path, slot) in folders {
        let Some(walked) = usage(fs, &path, cluster, cancel, &mut |_| {}) else {
            return Err(std::io::ErrorKind::Interrupted.into());
        };
        if let Some(child) = space.children.get_mut(slot as usize) {
            child.1 += walked.usage.bytes;
        }
        space.usage += walked.usage;
    }
    Ok(())
}

fn volume_root(volume: &Path) -> PathBuf {
    let mut root = volume.to_path_buf();
    if root.components().count() == 1 {
        root.push(std::path::MAIN_SEPARATOR_STR);
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::{Entry, EntryKind};
    use crate::fake::FakeFs;

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn usage_from_the_file_table_matches_a_walk() {
        use crate::journal::{FakeJournal, LISTED_ROOT, Listed};
        let item = |parent: u32, name: &str, dir: bool, size: u64| Listed {
            parent,
            name: name.into(),
            attributes: if dir { 0x10 } else { 0x20 },
            size,
            mtime: 0,
            link: false,
        };
        let mut junction = item(0, "jl", true, 0);
        junction.link = true;
        let mut hidden_system = item(4, "cache", true, 0);
        hidden_system.attributes |= 0x2 | 0x4;
        let listing = vec![
            item(LISTED_ROOT, "w", true, 0),
            item(LISTED_ROOT, "other", true, 0),
            item(0, "a.mp4", false, 5000),
            item(0, "docs", true, 0),
            item(0, "src", true, 0),
            junction,
            item(1, "z.bin", false, 77),
            item(3, "x.pdf", false, 300),
            item(3, "old", true, 0),
            item(4, "main.rs", false, 40),
            item(8, "y.txt", false, 9000),
            hidden_system,
        ];
        let journal = FakeJournal::new(1);
        journal.set_listing(r"C:\", listing);
        let fs = FakeFs::new();
        fs.insert_dir(r"C:\", vec![dir("w"), dir("other")]);
        fs.insert_dir(
            r"C:\w",
            vec![
                file("a.mp4", 5000),
                dir("docs"),
                dir("src"),
                Entry::new("jl", EntryKind::Link { is_dir: true }, 0, None, 0),
            ],
        );
        fs.insert_dir(r"C:\w\docs", vec![file("x.pdf", 300), dir("old")]);
        fs.insert_dir(r"C:\w\docs\old", vec![file("y.txt", 9000)]);
        fs.insert_dir(
            r"C:\w\src",
            vec![
                file("main.rs", 40),
                Entry::new("cache", EntryKind::Dir, 0, None, 0x2 | 0x4),
            ],
        );
        fs.insert_dir(r"C:\w\src\cache", vec![file("big.msi", 6000), dir("in")]);
        fs.insert_dir(r"C:\w\src\cache\in", vec![file("p.msp", 700)]);
        fs.insert_dir(r"C:\other", vec![file("z.bin", 77)]);
        let cancel = AtomicBool::new(false);
        for dir in [r"C:\w", r"C:\"] {
            let walked = usage(&*fs, Path::new(dir), 4096, &cancel, &mut |_| {}).unwrap();
            let listed =
                usage_from_listing(&*journal, &*fs, Path::new(dir), 4096, None, &cancel).unwrap();
            assert_eq!(listed, walked, "{dir}");
        }
        let upper = usage_from_listing(
            &*journal,
            &*fs,
            Path::new(r"C:\W\DOCS"),
            4096,
            None,
            &cancel,
        )
        .unwrap();
        assert_eq!(upper.usage.bytes, 9300);
        assert_eq!(
            upper.children,
            vec![(PathBuf::from(r"C:\W\DOCS\old"), 9000)]
        );
        let inside = usage_from_listing(
            &*journal,
            &*fs,
            Path::new(r"C:\w\src\cache"),
            4096,
            None,
            &cancel,
        )
        .unwrap_err();
        assert_eq!(inside.kind(), std::io::ErrorKind::Unsupported);
        assert!(listed_to_end(&inside));
        let missing =
            usage_from_listing(&*journal, &*fs, Path::new(r"C:\nope"), 4096, None, &cancel)
                .unwrap_err();
        assert_eq!(missing.kind(), std::io::ErrorKind::NotFound);
        assert!(listed_to_end(&missing));
        cancel.store(true, Ordering::Relaxed);
        let stopped = usage_from_listing(&*journal, &*fs, Path::new(r"C:\w"), 4096, None, &cancel)
            .unwrap_err();
        assert_eq!(stopped.kind(), std::io::ErrorKind::Interrupted);
        assert!(!listed_to_end(&stopped));
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn cloud_folders_in_the_file_table_count_once() {
        use crate::journal::FakeJournal;
        const CLOUD_DIR: u32 = 0x10 | 0x400 | 0x40_0000;
        let online_only =
            |name: &str, size| Entry::new(name, EntryKind::File, size, None, 0x400 | 0x40_0000);
        let cloud_dir = |name: &str| Entry::new(name, EntryKind::Dir, 0, None, CLOUD_DIR);
        let fs = FakeFs::new();
        fs.insert_dir(r"C:\", vec![dir("w")]);
        fs.insert_dir(r"C:\w", vec![file("a.txt", 10), cloud_dir("OneDrive")]);
        fs.insert_dir(
            r"C:\w\OneDrive",
            vec![online_only("doc.docx", 5000), cloud_dir("sub")],
        );
        fs.insert_dir(r"C:\w\OneDrive\sub", vec![file("deep.txt", 7)]);
        let journal = FakeJournal::new(1);
        journal.set_listing_from(&*fs, r"C:\");
        let cancel = AtomicBool::new(false);
        let walked = usage(&*fs, Path::new(r"C:\w"), 4096, &cancel, &mut |_| {}).unwrap();
        let listed =
            usage_from_listing(&*journal, &*fs, Path::new(r"C:\w"), 4096, None, &cancel).unwrap();
        assert_eq!(listed, walked);
        assert_eq!(
            (listed.usage.bytes, listed.usage.folders),
            (10 + 5000 + 7, 2)
        );
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn hidden_profiles_are_walked_from_the_file_table() {
        use crate::journal::{FakeJournal, LISTED_ROOT, Listed};
        let item = |parent: u32, name: &str, dir: bool, size: u64| Listed {
            parent,
            name: name.into(),
            attributes: if dir { 0x10 } else { 0x20 },
            size,
            mtime: 0,
            link: false,
        };
        let journal = FakeJournal::new(1);
        journal.set_listing(
            r"C:\",
            vec![
                item(LISTED_ROOT, "Users", true, 0),
                item(0, "me", true, 0),
                item(0, "Public", true, 0),
                item(0, "Default", true, 0),
                item(0, "Bob", true, 0),
                item(1, "mine.txt", false, 10),
                item(2, "shared.txt", false, 20),
            ],
        );
        let fs = FakeFs::new();
        fs.insert_dir(
            r"C:\Users\Default",
            vec![dir("AppData"), file("NTUSER.DAT", 300)],
        );
        fs.insert_dir(r"C:\Users\Default\AppData", vec![file("x", 4000)]);
        fs.insert_dir(
            r"c:\users\Default",
            vec![dir("AppData"), file("NTUSER.DAT", 300)],
        );
        fs.insert_dir(r"c:\users\Default\AppData", vec![file("x", 4000)]);
        let profiles = Profiles {
            dir: PathBuf::from(r"C:\Users"),
            mine: Some(PathBuf::from(r"C:\Users\me")),
        };
        let cancel = AtomicBool::new(false);
        let count = |dir: &str| {
            usage_from_listing(&*journal, &*fs, Path::new(dir), 0, Some(&profiles), &cancel)
        };
        for dir in [r"C:\", r"C:\Users", r"c:\users"] {
            let space = count(dir).unwrap();
            assert_eq!(space.usage.bytes, 10 + 20 + 300 + 4000, "{dir}");
            assert!(space.usage.partial, "{dir}: Bob's can't be read");
        }
        let users = count(r"C:\Users").unwrap();
        assert!(
            users
                .children
                .contains(&(PathBuf::from(r"C:\Users\Default"), 4300)),
            "{:?}",
            users.children
        );
        let mine = count(r"C:\Users\me").unwrap();
        assert_eq!((mine.usage.bytes, mine.usage.partial), (10, false));
        let lists = journal.list_calls();
        for dir in [r"C:\Users\Default", r"C:\users\bob\x"] {
            let err = count(dir).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied, "{dir}");
            assert!(!listed_to_end(&err));
        }
        assert_eq!(journal.list_calls(), lists, "not read for those");
        assert!(!profiles.hides("PUBLIC") && !profiles.hides("Me") && profiles.hides("default"));
        assert!(!profiles.hidden(Path::new(r"C:\Users")));
        assert!(profiles.hidden(Path::new(r"C:\USERS\Bob")));
        assert_eq!(
            profiles.way_down(Path::new(r"c:\")),
            Some(vec!["users".to_owned()])
        );
        assert_eq!(profiles.way_down(Path::new(r"C:\Users\me")), None);
        assert_eq!(profiles.way_down(Path::new(r"D:\")), None);
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn usage_of_many_matches_walking_each_root() {
        let fs = FakeFs::new();
        fs.insert_dir(r"C:\a", vec![file("a.mp4", 5000), dir("x")]);
        fs.insert_dir(r"C:\a\x", vec![file("y.txt", 7), dir("z")]);
        fs.insert_dir(r"C:\a\x\z", vec![file("deep.rs", 11)]);
        fs.insert_dir(r"C:\b", vec![file("b.pdf", 300)]);
        let cancel = AtomicBool::new(false);
        let cluster = 4096;
        let roots = vec![
            (PathBuf::from(r"C:\a"), 0),
            (PathBuf::from(r"C:\b"), 1),
            (PathBuf::from(r"C:\gone"), 2),
            (PathBuf::from(r"C:\a\x"), 0),
        ];
        let many = usage_of_many(&*fs, roots, 3, cluster, &cancel, &mut |_| {}).unwrap();
        let alone = |path: &str| {
            usage(&*fs, Path::new(path), cluster, &cancel, &mut |_| {})
                .unwrap()
                .usage
        };
        let mut first = alone(r"C:\a");
        first += alone(r"C:\a\x");
        assert_eq!(many[0], first);
        assert_eq!(many[1], alone(r"C:\b"));
        assert_eq!(many[2], alone(r"C:\gone"));
        assert!(many[2].partial && !many[0].partial && !many[1].partial);
        let none = usage_of_many(&*fs, Vec::new(), 2, 0, &cancel, &mut |_| {
            panic!("no report")
        });
        assert_eq!(none, Some(vec![Usage::default(); 2]));
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn usage_of_many_reports_progress() {
        let fs = FakeFs::new();
        fs.insert_dir(r"C:\a", vec![file("f", 10), dir("slow")]);
        fs.insert_dir(r"C:\a\slow", vec![file("g", 5)]);
        fs.set_delay(r"C:\a\slow", std::time::Duration::from_millis(350));
        let cancel = AtomicBool::new(false);
        let mut seen: Vec<u64> = Vec::new();
        let done = usage_of_many(
            &*fs,
            vec![(PathBuf::from(r"C:\a"), 0)],
            1,
            0,
            &cancel,
            &mut |groups| seen.push(groups[0].bytes),
        )
        .unwrap();
        assert_eq!(done[0].bytes, 15);
        assert!(seen.len() >= 2, "reported while walking: {seen:?}");
        assert!(seen.iter().all(|b| *b <= 15));
    }

    #[test]
    fn usage_of_many_stops_when_cancelled() {
        let fs = FakeFs::new();
        let names: Vec<String> = (0..40).map(|i| format!("d{i}")).collect();
        fs.insert_dir(r"C:\a", names.iter().map(|n| dir(n.as_str())).collect());
        for name in &names {
            let path = Path::new(r"C:\a").join(name);
            fs.set_delay(path.clone(), std::time::Duration::from_millis(100));
            fs.insert_dir(path, vec![file("f", 1)]);
        }
        let cancel = AtomicBool::new(false);
        let started = std::time::Instant::now();
        let result = usage_of_many(
            &*fs,
            vec![(PathBuf::from(r"C:\a"), 0)],
            1,
            0,
            &cancel,
            &mut |_| cancel.store(true, Ordering::Relaxed),
        );
        assert_eq!(result, None);
        assert!(started.elapsed() < std::time::Duration::from_millis(800));
        assert!(fs.read_dir_calls() < 41);
        let before = fs.read_dir_calls();
        let again = usage_of_many(
            &*fs,
            vec![(PathBuf::from(r"C:\a"), 0)],
            1,
            0,
            &cancel,
            &mut |_| {},
        );
        assert_eq!(again, None, "already cancelled");
        assert!(fs.read_dir_calls() <= before + WALKERS);
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn a_panicking_walker_leaves_a_partial_count() {
        let fs = FakeFs::new();
        fs.insert_dir(r"C:\q", vec![dir("bad"), dir("good")]);
        fs.insert_dir(r"C:\q\good", vec![file("g", 5)]);
        fs.crash(r"C:\q\bad");
        let cancel = AtomicBool::new(false);
        let space = usage(&*fs, Path::new(r"C:\q"), 0, &cancel, &mut |_| {}).unwrap();
        assert_eq!((space.usage.bytes, space.usage.partial), (5, true));

        let names: Vec<String> = (0..WALKERS + 2).map(|i| format!("d{i}")).collect();
        fs.insert_dir(r"C:\all", names.iter().map(|n| dir(n.as_str())).collect());
        for name in &names {
            fs.crash(Path::new(r"C:\all").join(name));
        }
        let space = usage(&*fs, Path::new(r"C:\all"), 0, &cancel, &mut |_| {}).unwrap();
        assert!(space.usage.partial);
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn usage_counts_files_folders_and_space_on_disk() {
        let fs = FakeFs::new();
        let placeholder = 0x40_0000;
        fs.insert_dir(
            r"C:\u",
            vec![
                dir("a"),
                file("small", 1),
                Entry::new("cloud", EntryKind::File, 9000, None, placeholder),
            ],
        );
        fs.insert_dir(
            r"C:\u\a",
            vec![file("x", 4096), file("y", 4097), dir("gone")],
        );
        let cancel = AtomicBool::new(false);
        let mut steps = 0;
        let got = usage(&*fs, Path::new(r"C:\u"), 4096, &cancel, &mut |_| steps += 1)
            .unwrap()
            .usage;
        assert_eq!(got.bytes, 1 + 9000 + 4096 + 4097);
        assert_eq!(got.on_disk, 4096 + 4096 + 8192);
        assert_eq!((got.files, got.folders), (4, 2));
        assert!(got.partial, "the unreadable folder makes it an undercount");
        assert!(steps >= 1, "progress as it goes");
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            usage(&*fs, Path::new(r"C:\u"), 4096, &cancel, &mut |_| {}),
            None
        );
    }

    #[test]
    fn files_are_sorted_into_categories_by_extension() {
        let of = Category::of_extension;
        assert_eq!(of("rs"), Category::Code);
        assert_eq!(of("exe"), Category::Code);
        assert_eq!(of("pdb"), Category::Code, "build output counts as code");
        assert_eq!(of("mp4"), Category::Video);
        assert_eq!(of("jpg"), Category::Images);
        assert_eq!(of("docx"), Category::Documents);
        assert_eq!(of("pdf"), Category::Documents);
        assert_eq!(of("txt"), Category::Documents);
        assert_eq!(of("flac"), Category::Audio);
        assert_eq!(of("zip"), Category::Archives);
        assert_eq!(of("iso"), Category::Archives);
        assert_eq!(of("xyz"), Category::Other);
        assert_eq!(of(""), Category::Other);
        for (ix, category) in Category::ALL.into_iter().enumerate() {
            assert_eq!(category.index(), ix);
        }
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn space_splits_by_category_and_by_folder() {
        let fs = FakeFs::new();
        fs.insert_dir(
            r"C:\s",
            vec![dir("big"), dir("small"), dir("empty"), file("loose.txt", 7)],
        );
        fs.insert_dir(r"C:\s\big", vec![dir("deep"), file("a.mp4", 1000)]);
        fs.insert_dir(r"C:\s\big\deep", vec![file("b.jpg", 500), file("c.rs", 20)]);
        fs.insert_dir(r"C:\s\small", vec![file("d.zip", 30)]);
        fs.insert_dir(r"C:\s\empty", vec![]);
        let cancel = AtomicBool::new(false);
        let mut seen = Vec::new();
        let space = usage(&*fs, Path::new(r"C:\s"), 0, &cancel, &mut |s| {
            seen.push(s.usage.bytes);
        })
        .unwrap();
        let cat = |c: Category| space.usage.categories[c.index()];
        assert_eq!(cat(Category::Video), 1000);
        assert_eq!(cat(Category::Images), 500);
        assert_eq!(cat(Category::Code), 20);
        assert_eq!(cat(Category::Archives), 30);
        assert_eq!(cat(Category::Documents), 7);
        assert_eq!(
            space.usage.categories.iter().sum::<u64>(),
            space.usage.bytes
        );
        assert_eq!(
            space.largest(3),
            vec![
                (PathBuf::from(r"C:\s\big"), 1520),
                (PathBuf::from(r"C:\s\small"), 30),
            ],
            "folders with nothing in them are left out"
        );
        assert_eq!(space.largest(1).len(), 1);
        assert!(seen.windows(2).all(|w| w[0] <= w[1]) && !seen.is_empty());
    }

    #[test]
    fn clusters_round_up() {
        assert_eq!(round_to_clusters(0, 4096), 0);
        assert_eq!(round_to_clusters(1, 4096), 4096);
        assert_eq!(round_to_clusters(8192, 4096), 8192);
        assert_eq!(round_to_clusters(5, 0), 5);
    }

    #[test]
    fn sparse_and_compressed_files_fall_back_to_the_estimate() {
        let missing = Path::new(r"Z:\arke-no-such-folder");
        let mut usage = Usage::default();
        let sparse = Entry::new("a", EntryKind::File, 5000, None, 0x200);
        count_file_in(&mut usage, &sparse, missing, 4096);
        assert_eq!(usage.on_disk, 8192);
        count_file_in(&mut usage, &file("b", 10), missing, 4096);
        assert_eq!(usage.on_disk, 8192 + 4096);
        assert_eq!(usage.bytes, 5010);
    }

    #[test]
    fn only_files_that_may_take_less_than_their_size_are_asked() {
        let with = |attributes| {
            takes_less_than_its_size(&Entry::new("f", EntryKind::File, 10, None, attributes))
        };
        assert!(!with(0));
        assert!(with(0x800), "NTFS compressed");
        assert!(with(0x200), "sparse");
        assert!(with(0x400), "compressed by Windows");
        assert!(!with(0x400 | 0x40_0000), "cloud placeholder");
        assert!(!with(0x400 | 0x8_0000), "pinned file of a sync folder");
        assert!(!with(0x400 | 0x10_0000), "unpinned file of a sync folder");
    }

    fn file(name: &str, size: u64) -> Entry {
        Entry::new(name, EntryKind::File, size, None, 0)
    }

    fn dir(name: &str) -> Entry {
        Entry::new(name, EntryKind::Dir, 0, None, 0)
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn sums_nested_files_and_skips_links() {
        let fs = FakeFs::new();
        fs.insert_dir(r"C:\s", vec![dir("a"), file("top.txt", 10)]);
        fs.insert_dir(r"C:\s\a", vec![dir("b"), file("x", 100)]);
        fs.insert_dir(r"C:\s\a\b", vec![file("y", 1000), file("z", 1)]);
        let cancel = AtomicBool::new(false);
        let size = dir_size(&*fs, Path::new(r"C:\s"), &cancel).unwrap();
        assert_eq!((size.bytes, size.files, size.partial), (1111, 4, false));

        fs.insert_dir(r"C:\t", vec![dir("gone"), file("k", 5)]);
        let size = dir_size(&*fs, Path::new(r"C:\t"), &cancel).unwrap();
        assert_eq!((size.bytes, size.partial), (5, true));

        assert_eq!(dir_size(&*fs, Path::new(r"C:\nope"), &cancel), None);
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(dir_size(&*fs, Path::new(r"C:\s"), &cancel), None, "cancel");
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn tree_walk_reports_subfolders_on_the_way() {
        let fs = FakeFs::new();
        let at = |s| Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(s));
        fs.insert_dir(
            r"C:\s",
            vec![Entry::new("a", EntryKind::Dir, 0, at(1), 0), file("top", 1)],
        );
        fs.insert_dir(
            r"C:\s\a",
            vec![
                Entry::new("b", EntryKind::Dir, 0, at(2), 0),
                dir("gone"),
                file("x", 10),
            ],
        );
        fs.insert_dir(r"C:\s\a\b", vec![dir("c"), file("y", 100)]);
        fs.insert_dir(r"C:\s\a\b\c", vec![file("z", 1000)]);
        let cancel = AtomicBool::new(false);
        let mut found = Vec::new();
        let total =
            dir_size_tree(&*fs, Path::new(r"C:\s"), 2, &cancel, &mut |s| found.push(s)).unwrap();
        assert_eq!(total, dir_size(&*fs, Path::new(r"C:\s"), &cancel).unwrap());
        assert_eq!((total.bytes, total.partial), (1111, true));
        let sizes: Vec<(&Path, Option<SystemTime>, u64)> = found
            .iter()
            .map(|s| (s.path.as_path(), s.modified, s.size.bytes))
            .collect();
        assert_eq!(
            sizes,
            [
                (Path::new(r"C:\s\a\b"), at(2), 1100),
                (Path::new(r"C:\s\a"), at(1), 1110),
            ]
        );
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            dir_size_tree(&*fs, Path::new(r"C:\s"), 2, &cancel, &mut |_| {}),
            None
        );
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn known_subfolders_are_not_walked_again() {
        let fs = FakeFs::new();
        fs.insert_dir(r"C:\s", vec![dir("a"), dir("same"), file("top", 1)]);
        fs.insert_dir(r"C:\s\a", vec![dir("b"), dir("deep"), file("x", 10)]);
        fs.insert_dir(r"C:\s\a\b", vec![file("y", 100)]);
        fs.insert_dir(r"C:\s\a\deep", vec![dir("kept")]);
        fs.insert_dir(r"C:\s\a\deep\kept", vec![file("k", 7)]);
        fs.insert_dir(r"C:\s\same", vec![file("z", 1000)]);
        let cancel = AtomicBool::new(false);
        let kept = DirSize {
            bytes: 5000,
            files: 3,
            partial: false,
        };
        let known = |path: &Path, _: Option<SystemTime>| match path.to_str() {
            Some(r"C:\s\same" | r"C:\s\a\deep\kept") => Some(kept),
            _ => None,
        };
        let walk = SizeWalk {
            cancel: &cancel,
            turn: None,
            known: &known,
        };
        let reads = fs.read_dir_calls();
        let mut found = Vec::new();
        let total = dir_size_tree_with(&*fs, Path::new(r"C:\s"), 1, &walk, &mut |s| {
            found.push(s.path);
        })
        .unwrap();
        assert_eq!(total.bytes, 1 + 10 + 100 + 5000 + 5000);
        assert_eq!(total.files, 1 + 1 + 1 + 3 + 3);
        assert_eq!(found, [PathBuf::from(r"C:\s\a")], "only what was walked");
        assert_eq!(fs.read_dir_calls() - reads, 4);
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn a_walk_takes_the_disks_turn_one_folder_at_a_time() {
        let fs = FakeFs::new();
        fs.insert_dir(r"C:\s", vec![dir("a"), dir("b")]);
        fs.insert_dir(r"C:\s\a", vec![dir("c"), file("x", 1)]);
        fs.insert_dir(r"C:\s\a\c", vec![file("y", 1)]);
        fs.insert_dir(r"C:\s\b", vec![file("z", 1)]);
        let turn = parking_lot::Mutex::new(());
        let cancel = AtomicBool::new(false);
        let between = std::cell::Cell::new(0);
        let known = |_: &Path, _: Option<SystemTime>| {
            assert!(!turn.is_locked(), "held between folders");
            between.set(between.get() + 1);
            None
        };
        let walk = SizeWalk {
            cancel: &cancel,
            turn: Some(&turn),
            known: &known,
        };
        let total = dir_size_tree_with(&*fs, Path::new(r"C:\s"), 1, &walk, &mut |_| {}).unwrap();
        assert_eq!(total.bytes, 3);
        assert_eq!(between.get(), 3, "a, b and c");
        assert!(!turn.is_locked());
        let held = turn.lock();
        let reads = fs.read_dir_calls();
        let walked = std::thread::scope(|scope| {
            let walker = scope.spawn(|| {
                let walk = SizeWalk {
                    cancel: &cancel,
                    turn: Some(&turn),
                    known: &none_known,
                };
                dir_size_with(&mut None, &*fs, Path::new(r"C:\s\b"), &walk, &mut |_| {})
            });
            assert_eq!(fs.read_dir_calls(), reads, "nothing read in another's turn");
            drop(held);
            walker.join().unwrap()
        });
        assert_eq!(walked.map(|s| s.bytes), Some(1));
        assert_eq!(fs.read_dir_calls(), reads + 1);
    }

    #[test]
    #[cfg(windows)]
    fn files_windows_compressed_itself_count_as_what_they_take() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let root = tmp_dir.path();
        let text = b"the same line again and again ".repeat(20_000);
        for name in ["plain.bin", "packed.bin"] {
            std::fs::write(root.join(name), &text).unwrap();
        }
        std::fs::write(root.join("tiny.bin"), b"a few bytes").unwrap();
        let compact = std::process::Command::new("compact.exe")
            .args(["/c", "/exe:xpress4k"])
            .arg(root.join("packed.bin"))
            .output()
            .unwrap();
        assert!(compact.status.success(), "{compact:?}");
        let listed: Vec<Entry> = crate::fs::RealFs
            .read_dir(root)
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let packed: Vec<&str> = listed
            .iter()
            .filter(|e| e.packed)
            .map(|e| &*e.name)
            .collect();
        assert_eq!(packed, ["packed.bin"]);
        let cluster = 4096;
        let stored = stored_on_disk(&root.join("packed.bin"), cluster).unwrap();
        let whole = round_to_clusters(text.len() as u64, cluster);
        assert!(stored < whole / 2, "{stored} of {whole}");
        let mut total = Usage::default();
        for entry in &listed {
            count_file_in(&mut total, entry, root, cluster);
        }
        assert_eq!(total.on_disk, whole + stored + cluster);
    }

    #[test]
    fn real_fs_walk_matches_listing() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let root = tmp_dir.path().to_path_buf();
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("one"), [0u8; 10]).unwrap();
        std::fs::write(root.join("a/two"), [0u8; 200]).unwrap();
        std::fs::write(root.join("a/b/three"), [0u8; 3000]).unwrap();
        let cancel = AtomicBool::new(false);
        let real = crate::fs::RealFs;
        let size = dir_size(&real, &root, &cancel).unwrap();
        assert_eq!((size.bytes, size.files, size.partial), (3210, 3, false));
        let mut found = Vec::new();
        dir_size_tree(&real, &root, 1, &cancel, &mut |s| found.push(s)).unwrap();
        let listed = real.stat(&root.join("a")).unwrap().modified;
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].size.bytes, found[0].modified), (3200, listed));
    }
}
