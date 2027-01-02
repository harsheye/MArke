// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use arke_core::EntryKind;
use arke_core::archive_path::in_archive;
use arke_core::dirsize::DirSize;
use arke_core::fs::{Fs, WatchEvent};
use arke_core::path::{child_key, key, key_within};
use arke_core::site::off_disk;
use gpui::{App, Context, Global};
use parking_lot::Mutex;

use super::{AppEvent, Explorer, spawn_thread};
use crate::disk_turns::DiskTurns;

const SEED_DEPTH: usize = 2;
const CACHE_MAX: usize = 100_000;

#[derive(Clone, Copy, Debug)]
struct Known {
    size: DirSize,
    modified: Option<SystemTime>,
    until: Option<Instant>,
    outdated: bool,
}

impl Known {
    fn reusable(&self, modified: Option<SystemTime>) -> bool {
        self.modified == modified && self.recent()
    }

    fn reusable_to_the_second(&self, modified: Option<SystemTime>) -> bool {
        let secs = |time: Option<SystemTime>| {
            time.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
        };
        secs(self.modified) == secs(modified) && self.recent()
    }

    fn recent(&self) -> bool {
        !self.outdated && self.until.is_none_or(|until| Instant::now() < until)
    }
}

fn trusted_until(at: Instant, took: Duration) -> Instant {
    // A fast directory often finishes before the next frame. Allow a
    // short navigation window on Macs without recursive change tracking.
    #[cfg(target_os = "macos")]
    let took = took.max(Duration::from_secs(5));
    at + took
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Change {
    At(String),
    Below(String),
}

impl Change {
    fn at(path: &Path) -> Self {
        let mut folder = PathBuf::new();
        for part in path.components() {
            if let Component::Normal(name) = part
                && name.to_string_lossy().contains('~')
            {
                return Self::Below(key(&folder));
            }
            folder.push(part);
        }
        Self::At(key(path))
    }

    fn reaches(&self, folder: &str) -> bool {
        match self {
            Self::At(item) => key_within(item, folder),
            Self::Below(below) => key_within(below, folder) || key_within(folder, below),
        }
    }
}

enum Follow {
    Watched {
        _watch: Box<dyn Send>,
        lost: Arc<AtomicBool>,
    },
    Unwatched,
}

struct WalkLog {
    folder: String,
    levels: usize,
    changes: Mutex<HashSet<Change>>,
}

impl WalkLog {
    fn note(&self, change: &Change) {
        let kept = |deep: &str| -> String {
            let path: PathBuf = Path::new(deep).components().take(self.levels).collect();
            path.to_string_lossy().into_owned()
        };
        let noted = match change {
            Change::At(item) => Change::At(kept(item.as_str())),
            Change::Below(below) if key_within(below, &self.folder) => {
                let at = kept(below.as_str());
                if at == *below {
                    Change::Below(at)
                } else {
                    Change::At(at)
                }
            }
            Change::Below(_) => change.clone(),
        };
        self.changes.lock().insert(noted);
    }
}

struct UnderWay<'a> {
    shared: &'a SharedSizes,
    log: Arc<WalkLog>,
    followed: bool,
    began: Instant,
}

impl UnderWay<'_> {
    fn put(&self, path: &Path, size: DirSize, modified: Option<SystemTime>) {
        let path = key(path);
        let outdated = self.log.changes.lock().iter().any(|c| c.reaches(&path));
        let now = Instant::now();
        let until =
            (!self.followed).then(|| trusted_until(now, now.saturating_duration_since(self.began)));
        self.shared.keep(
            path,
            Known {
                size,
                modified,
                until,
                outdated,
            },
        );
    }

    fn reading(&mut self) {
        self.began = Instant::now();
    }
}

impl Drop for UnderWay<'_> {
    fn drop(&mut self) {
        self.shared
            .under_way
            .lock()
            .retain(|log| !Arc::ptr_eq(log, &self.log));
    }
}

pub(crate) struct SharedSizes {
    known: Mutex<HashMap<String, Known>>,
    outdated_rev: AtomicU64,
    turns: Arc<DiskTurns>,
    followed: Mutex<HashMap<String, Follow>>,
    under_way: Mutex<Vec<Arc<WalkLog>>>,
}

impl SharedSizes {
    fn new(turns: Arc<DiskTurns>) -> Self {
        Self {
            known: Mutex::default(),
            outdated_rev: AtomicU64::new(0),
            turns,
            followed: Mutex::default(),
            under_way: Mutex::default(),
        }
    }

    fn get(&self, path: &Path) -> Option<Known> {
        #[cfg(target_os = "macos")]
        if path.is_absolute() && let Some(local) = path.to_str() {
            return self.get_key(local);
        }
        self.get_key(&key(path))
    }

    fn get_key(&self, key: &str) -> Option<Known> {
        self.known.lock().get(key).copied()
    }

    fn reusable(&self, path: &Path, modified: Option<SystemTime>) -> Option<u64> {
        self.reusable_size(path, modified).map(|size| size.bytes)
    }

    fn reusable_size(&self, path: &Path, modified: Option<SystemTime>) -> Option<DirSize> {
        self.get(path)
            .filter(|k| k.reusable(modified))
            .map(|k| k.size)
    }

    fn keep(&self, path: String, size: Known) {
        let mut known = self.known.lock();
        if known.len() >= CACHE_MAX && !known.contains_key(&path) {
            known.retain(|_, k| k.recent());
            if known.len() >= CACHE_MAX {
                known.clear();
            }
        }
        known.insert(path, size);
    }

    fn begin(&self, path: &Path, depth: usize, followed: bool) -> UnderWay<'_> {
        let folder = key(path);
        let log = Arc::new(WalkLog {
            levels: Path::new(&folder).components().count() + depth,
            folder,
            changes: Mutex::default(),
        });
        self.under_way.lock().push(Arc::clone(&log));
        UnderWay {
            shared: self,
            log,
            followed,
            began: Instant::now(),
        }
    }

    fn outdate_with_ancestors(&self, dir: &Path) -> bool {
        self.changed(&Change::At(key(dir)))
    }

    fn changed(&self, change: &Change) -> bool {
        for log in self.under_way.lock().iter() {
            if change.reaches(&log.folder) {
                log.note(change);
            }
        }
        let mut known = self.known.lock();
        let mut flipped = false;
        let mut outdate = |k: &mut Known| {
            flipped |= !k.outdated;
            k.outdated = true;
        };
        let (item, below) = match change {
            Change::At(item) => (item, None),
            Change::Below(folder) => (folder, Some(folder)),
        };
        for above in Path::new(item.as_str()).ancestors() {
            if let Some(k) = above.to_str().and_then(|above| known.get_mut(above)) {
                outdate(k);
            }
        }
        if let Some(folder) = below {
            for (path, k) in known.iter_mut() {
                if key_within(path, folder) {
                    outdate(k);
                }
            }
        }
        drop(known);
        if flipped {
            self.outdated_rev.fetch_add(1, Ordering::Relaxed);
        }
        flipped
    }

    fn follow(self: &Arc<Self>, fs: &dyn Fs, path: &Path) -> bool {
        if !crate::platform::sys::tree_watch_is_free() {
            return false;
        }
        let Some(root) = self.turns.volume_of(path) else {
            return false;
        };
        let volume = key(&root);
        match self.followed.lock().get(&volume) {
            Some(Follow::Watched { lost, .. }) if !lost.load(Ordering::Relaxed) => return true,
            Some(Follow::Unwatched) => return false,
            _ => {}
        }
        let lost = Arc::new(AtomicBool::new(false));
        let on_event = {
            let (shared, volume, lost) = (Arc::downgrade(self), volume.clone(), Arc::clone(&lost));
            move |event: WatchEvent| {
                if let Some(shared) = shared.upgrade() {
                    shared.seen(&volume, &lost, event);
                }
            }
        };
        let follow = match fs.watch_tree(&root, Box::new(on_event)) {
            Ok(watch) => Follow::Watched {
                _watch: watch,
                lost,
            },
            Err(err) => {
                log::info!(
                    "folder sizes: changes on {} not followed: {err}",
                    root.display()
                );
                Follow::Unwatched
            }
        };
        let followed = matches!(follow, Follow::Watched { .. });
        let mut volumes = self.followed.lock();
        if let Some(Follow::Watched { lost, .. }) = volumes.get(&volume)
            && !lost.load(Ordering::Relaxed)
        {
            drop(volumes);
            drop(follow);
            return true;
        }
        let replaced = volumes.insert(volume, follow);
        drop(volumes);
        drop(replaced);
        followed
    }

    fn seen(&self, volume: &str, lost: &AtomicBool, event: WatchEvent) {
        match event.paths() {
            Some(paths) => {
                for path in paths {
                    self.changed(&Change::at(path));
                }
            }
            None => {
                lost.store(true, Ordering::Relaxed);
                self.changed(&Change::Below(volume.to_owned()));
            }
        }
    }

    fn drive_leaving(&self, root: &Path) {
        let volume = key(root);
        let gone = self.followed.lock().remove(&volume);
        drop(gone);
        self.changed(&Change::Below(volume));
    }

    fn drives_changed(&self) {
        let mut followed = self.followed.lock();
        let gone: Vec<Follow> = followed
            .extract_if(|_, follow| match follow {
                Follow::Watched { lost, .. } => lost.load(Ordering::Relaxed),
                Follow::Unwatched => true,
            })
            .map(|(_, follow)| follow)
            .collect();
        drop(followed);
        drop(gone);
    }

    fn walk(
        self: &Arc<Self>,
        fs: &dyn Fs,
        path: &Path,
        modified: Option<SystemTime>,
        reuse: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64),
    ) -> Option<DirSize> {
        let followed = self.follow(fs, path);
        let mut under_way = self.begin(path, SEED_DEPTH, followed);
        let turn = self.turns.walk(path, cancel)?;
        if reuse && let Some(size) = self.reusable_size(path, modified) {
            return Some(size);
        }
        under_way.reading();
        let known = |sub: &Path, modified: Option<SystemTime>| {
            if reuse {
                self.reusable_size(sub, modified)
            } else {
                None
            }
        };
        let walk = arke_core::dirsize::SizeWalk {
            cancel,
            turn: turn.reads(),
            known: &known,
        };
        let size =
            arke_core::dirsize::display_size_with_progress(fs, path, SEED_DEPTH, &walk, &mut |sub| {
                under_way.put(&sub.path, sub.size, sub.modified);
            }, progress);
        drop(turn);
        let size = size?;
        under_way.put(path, size, modified);
        Some(size)
    }

    fn total_of(self: &Arc<Self>, fs: &dyn Fs, path: &Path, cancel: &AtomicBool) -> Option<u64> {
        let modified = fs.stat(path).ok().and_then(|e| e.modified);
        if let Some(bytes) = self.reusable(path, modified) {
            return Some(bytes);
        }
        self.walk(fs, path, modified, true, cancel, &mut |_| {})
            .map(|size| size.bytes)
    }

    fn cached_total(&self, fs: &dyn Fs, path: &Path) -> Option<u64> {
        let modified = fs.stat(path).ok().and_then(|e| e.modified);
        self.reusable(path, modified)
    }
}

struct SizeCache(Arc<SharedSizes>);

impl Global for SizeCache {}

fn shared(cx: &mut App) -> Arc<SharedSizes> {
    if let Some(cache) = cx.try_global::<SizeCache>() {
        return Arc::clone(&cache.0);
    }
    let shared = Arc::new(SharedSizes::new(crate::disk_turns::global(cx)));
    cx.set_global(SizeCache(Arc::clone(&shared)));
    shared
}

pub(crate) fn outdate(folders: impl Iterator<Item = PathBuf>, cx: &mut App) {
    let shared = shared(cx);
    let mut changed = false;
    for folder in folders {
        changed |= shared.outdate_with_ancestors(&folder);
    }
    if changed {
        cx.set_global(SizesOutdated);
    }
}

pub(crate) fn drive_leaving(root: &Path, cx: &mut App) {
    let Some(shared) = cx
        .try_global::<SizeCache>()
        .map(|cache| Arc::clone(&cache.0))
    else {
        return;
    };
    shared.drive_leaving(root);
    cx.set_global(SizesOutdated);
}

pub(crate) fn drives_changed(cx: &App) {
    if let Some(cache) = cx.try_global::<SizeCache>() {
        cache.0.drives_changed();
    }
}

pub(crate) struct SizesOutdated;

impl Global for SizesOutdated {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Total {
    Calculating,
    Known(u64),
    Unknown,
    Ask,
}

impl Total {
    pub(crate) const fn found(bytes: Option<u64>) -> Self {
        match bytes {
            Some(bytes) => Self::Known(bytes),
            None => Self::Unknown,
        }
    }
}

fn archived_total(fs: &dyn Fs, path: &Path) -> Option<u64> {
    fs.archive_facts(path).ok().map(|facts| facts.folder.size)
}

pub(super) struct TotalWalk {
    cancel: Arc<AtomicBool>,
    turns: Option<Arc<DiskTurns>>,
}

impl TotalWalk {
    pub(super) fn start(
        path: PathBuf,
        fs: Arc<dyn Fs>,
        cx: &mut App,
        done: impl FnOnce(Option<u64>) + Send + 'static,
    ) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut walk = Self {
            cancel: Arc::clone(&cancel),
            turns: None,
        };
        if in_archive(&path) {
            spawn_thread("folder-total", move || done(archived_total(&*fs, &path)));
            return walk;
        }
        if off_disk(&path) {
            done(None);
            return walk;
        }
        let shared = shared(cx);
        walk.turns = Some(Arc::clone(&shared.turns));
        spawn_thread("folder-total", move || {
            #[cfg(not(test))]
            crate::platform::sys::lower_io_priority();
            let bytes = shared.total_of(&*fs, &path, &cancel);
            done(bytes);
        });
        walk
    }

    pub(super) fn cached(
        path: PathBuf,
        fs: Arc<dyn Fs>,
        cx: &mut App,
        done: impl FnOnce(Total) + Send + 'static,
    ) -> Self {
        let walk = Self {
            cancel: Arc::new(AtomicBool::new(false)),
            turns: None,
        };
        if in_archive(&path) {
            spawn_thread("folder-total", move || {
                done(archived_total(&*fs, &path).map_or(Total::Unknown, Total::Known));
            });
            return walk;
        }
        if off_disk(&path) {
            done(Total::Unknown);
            return walk;
        }
        let shared = shared(cx);
        spawn_thread("folder-total", move || {
            done(
                shared
                    .cached_total(&*fs, &path)
                    .map_or(Total::Ask, Total::Known),
            );
        });
        walk
    }

    pub(super) fn start_each(
        paths: Vec<PathBuf>,
        fs: Arc<dyn Fs>,
        cx: &mut App,
        each: impl Fn(PathBuf, Option<u64>) + Send + 'static,
    ) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let shared = shared(cx);
        let walk = Self {
            cancel: Arc::clone(&cancel),
            turns: Some(Arc::clone(&shared.turns)),
        };
        spawn_thread("folder-totals", move || {
            #[cfg(not(test))]
            crate::platform::sys::lower_io_priority();
            for path in paths {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let bytes = if in_archive(&path) {
                    archived_total(&*fs, &path)
                } else if off_disk(&path) {
                    None
                } else {
                    shared.total_of(&*fs, &path, &cancel)
                };
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                each(path, bytes);
            }
        });
        walk
    }

    pub(super) fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(turns) = &self.turns {
            turns.wake_walks();
        }
    }
}

impl Drop for TotalWalk {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Default)]
pub(crate) struct FolderSizes {
    dir: Option<PathBuf>,
    sizes: Arc<HashMap<Arc<str>, u64>>,
    pending: HashSet<Arc<str>>,
    partial: HashSet<Arc<str>>,
    waiting: HashMap<Arc<str>, Option<SystemTime>>,
    queue: Option<Arc<SizeQueue>>,
    rev: u64,
    stale: bool,
    seen: HashMap<Arc<str>, Option<SystemTime>>,
    checked_version: u64,
    outdated_seen: u64,
    tree_checked: Option<(u64, u64)>,
    shared: Option<Arc<SharedSizes>>,
}

struct SizeQueue {
    dir: PathBuf,
    reuse: bool,
    cancel: Arc<AtomicBool>,
    turns: Arc<DiskTurns>,
    todo: Mutex<(Todo, usize)>,
}

type Todo = VecDeque<(Arc<str>, Option<SystemTime>)>;

struct SizeWorker {
    queue: Arc<SizeQueue>,
    tx: flume::Sender<AppEvent>,
    started: bool,
    current: Option<Arc<str>>,
    finished: bool,
}

impl SizeWorker {
    fn send(&self, name: Arc<str>, bytes: Option<u64>) {
        self.report(name, bytes, false);
    }

    fn report(&self, name: Arc<str>, bytes: Option<u64>, progress: bool) {
        let _ = self.tx.send(AppEvent::FolderSize {
            progress,
            scan: Arc::clone(&self.queue.cancel),
            dir: self.queue.dir.clone(),
            name,
            bytes,
        });
    }

    const fn finish(&mut self) {
        self.finished = true;
    }
}

impl Drop for SizeWorker {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let lost: Vec<Arc<str>> = {
            let mut todo = self.queue.todo.lock();
            todo.1 -= 1;
            match self.current.take() {
                Some(name) if self.started => vec![name],
                current => current
                    .into_iter()
                    .chain(todo.0.drain(..).map(|(name, _)| name))
                    .collect(),
            }
        };
        log::warn!(
            "folder sizes stopped in {}: {} left unknown",
            self.queue.dir.display(),
            lost.len()
        );
        for name in lost {
            self.send(name, None);
        }
    }
}

impl FolderSizes {
    pub(super) fn search_bytes(&self, root: &Path, hit: &arke_core::SearchHit) -> Option<u64> {
        if hit.entry.is_dir_like() {
            return self
                .shared
                .as_ref()?
                .get(&root.join(&*hit.rel))
                .map(|size| size.size.bytes);
        }
        Some(hit.entry.size)
    }

    fn stop(&mut self) {
        if let Some(queue) = self.queue.take() {
            queue.cancel.store(true, Ordering::Relaxed);
            queue.turns.wake_walks();
        }
    }

    pub(crate) fn invalidate(&mut self) {
        self.stop();
        self.stale = true;
    }

    fn clear(&mut self) {
        self.stop();
        self.dir = None;
        self.stale = false;
        self.pending.clear();
        self.partial.clear();
        self.waiting.clear();
        self.seen.clear();
        self.tree_checked = None;
        if !self.sizes.is_empty() {
            self.sizes = Arc::default();
            self.rev += 1;
        }
    }

    pub(super) const fn is_on(&self) -> bool {
        self.shared.is_some()
    }

    pub(super) fn is_from(&self, dir: &Path, revision: u64) -> bool {
        self.of(dir) && self.checked_version == revision
    }

    pub(super) fn set_known(&mut self, dir: PathBuf, sizes: HashMap<Arc<str>, u64>, revision: u64) {
        self.clear();
        self.dir = Some(dir);
        self.sizes = Arc::new(sizes);
        self.rev += 1;
        self.checked_version = revision;
    }

    pub(crate) fn of(&self, dir: &Path) -> bool {
        self.dir.as_deref() == Some(dir)
    }

    pub(crate) fn computing(&self) -> bool {
        !self.pending.is_empty()
    }

    pub(crate) fn revision(&self) -> Option<u64> {
        (!self.sizes.is_empty()).then_some(self.rev)
    }

    pub(crate) fn snapshot(&self) -> Arc<HashMap<Arc<str>, u64>> {
        Arc::clone(&self.sizes)
    }
}

impl Drop for FolderSizes {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FolderSize {
    Unknown,
    Known { bytes: u64, fresh: bool },
    Computing,
}

pub(super) fn enabled(cx: &App) -> bool {
    cx.try_global::<crate::settings::GlobalSettings>()
        .is_some_and(|g| g.0.read(cx).settings.folder_sizes)
}

type Subfolders = Vec<(Arc<str>, Option<SystemTime>)>;

impl Explorer {
    pub(super) fn sync_folder_sizes(&mut self, cx: &mut Context<Self>) {
        let calculate = enabled(cx);
        if calculate != self.folder_sizes.shared.is_some() {
            self.folder_sizes.shared = calculate.then(|| shared(cx));
        }
        let on = calculate && !self.search.mode;
        let shown = self.model.as_ref().map(|m| m.path.as_path());
        let archived = shown.is_some_and(in_archive);
        if self.folder_sizes.dir.is_some() && (!on || self.folder_sizes.dir.as_deref() != shown) {
            self.folder_sizes.clear();
            self.ensure_sorted(cx);
        }
        if !on {
            return;
        }
        if archived {
            self.sync_archived_sizes(cx);
            return;
        }
        let Some(model) = self.model.as_ref().filter(|m| m.complete) else {
            return;
        };
        if self.folder_sizes.dir.as_deref() == Some(model.path.as_path())
            && !self.folder_sizes.stale
        {
            self.refresh_changed_sizes();
            self.refresh_outdated_sizes(cx);
            self.track_expanded_folders(cx);
            self.request_needed_sizes(cx);
            return;
        }
        let path = model.path.clone();
        if !self.media.update(cx, |m, _| m.media_allowed(&path)) {
            return;
        }
        let dirs: Subfolders = model
            .entries
            .iter()
            .filter(|e| e.kind == EntryKind::Dir && !e.denied)
            .map(|e| (Arc::clone(&e.name), e.modified))
            .collect();
        self.folder_sizes.checked_version = model.version;
        self.folder_sizes.stop();
        let reuse = !std::mem::take(&mut self.folder_sizes.stale);
        let shared = shared(cx);
        self.folder_sizes.outdated_seen = shared.outdated_rev.load(Ordering::Relaxed);
        let mut sizes = HashMap::new();
        let mut waiting = HashMap::new();
        self.folder_sizes.partial.clear();
        let folder = key(&path);
        for (name, modified) in &dirs {
            let known = shared.get_key(&child_key(&folder, name));
            if let Some(known) = known {
                if known.size.partial {
                    self.folder_sizes.partial.insert(Arc::clone(name));
                }
                sizes.insert(Arc::clone(name), known.size.bytes);
            }
            if !(reuse && known.is_some_and(|k| k.reusable(*modified))) {
                waiting.insert(Arc::clone(name), *modified);
            }
        }
        self.folder_sizes.sizes = Arc::new(sizes);
        self.folder_sizes.rev += 1;
        self.folder_sizes.pending.clear();
        self.folder_sizes.waiting = waiting;
        self.folder_sizes.seen = dirs.into_iter().collect();
        self.folder_sizes.tree_checked = None;
        self.folder_sizes.dir = Some(path.clone());
        self.folder_sizes.queue = Some(Arc::new(SizeQueue {
            dir: path,
            reuse,
            cancel: Arc::new(AtomicBool::new(false)),
            turns: Arc::clone(&shared.turns),
            todo: Mutex::default(),
        }));
        self.track_expanded_folders(cx);
        self.ensure_sorted(cx);
        self.request_needed_sizes(cx);
    }

    fn request_needed_sizes(&mut self, cx: &mut App) {
        if self.folder_sizes.waiting.is_empty() {
            return;
        }
        // Search scope must not limit disk usage or size ordering.
        let home = cfg!(target_os = "macos")
            && self.folder_sizes.dir.as_deref() == Some(crate::paths::home().as_path());
        let names: Vec<Arc<str>> = if home || self.sort.uses(arke_core::SortColumn::Size) {
            let in_list: Vec<Arc<str>> = self.model.as_ref().map_or_default(|m| {
                m.entries
                    .iter()
                    .filter(|e| self.folder_sizes.waiting.contains_key(&e.name))
                    .map(|e| Arc::clone(&e.name))
                    .collect()
            });
            let listed: std::collections::HashSet<&Arc<str>> = in_list.iter().collect();
            let rest: Vec<Arc<str>> = self
                .folder_sizes
                .waiting
                .keys()
                .filter(|n| !listed.contains(n) && arke_core::tree::parent(n).is_none())
                .cloned()
                .collect();
            drop(listed);
            let mut names = in_list;
            names.extend(rest);
            names
        } else {
            let waiting = self.folder_sizes.waiting.keys();
            waiting
                .filter(|n| self.selection.contains(n))
                .cloned()
                .collect()
        };
        self.request_sizes(names, cx);
    }

    pub(super) fn folder_sizes_shown(
        &mut self,
        entries: &[arke_core::Entry],
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.folder_sizes.waiting.is_empty() {
            return;
        }
        let end = range.end.min(entries.len());
        let shown: Vec<Arc<str>> = entries
            .get(range.start.min(end)..end)
            .unwrap_or_default()
            .iter()
            .filter(|e| self.folder_sizes.waiting.contains_key(&e.name))
            .map(|e| Arc::clone(&e.name))
            .collect();
        if shown.is_empty() {
            return;
        }
        let this = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = this.update(cx, |this, cx| this.request_sizes(shown, cx));
        });
    }

    fn request_sizes(&mut self, names: Vec<Arc<str>>, cx: &mut App) {
        let mut todo: Subfolders = Vec::new();
        let dir = self.folder_sizes.dir.clone();
        for name in names {
            if dir
                .as_ref()
                .is_some_and(|d| arke_core::watches::held(&d.join(&*name)))
            {
                continue;
            }
            if let Some(modified) = self.folder_sizes.waiting.remove(&name) {
                self.folder_sizes.pending.insert(Arc::clone(&name));
                todo.push((name, modified));
            }
        }
        if todo.is_empty() {
            return;
        }
        self.enqueue_sizes(todo, cx);
    }

    fn enqueue_sizes(&mut self, todo: Subfolders, cx: &mut App) {
        let Some(queue) = self.folder_sizes.queue.clone() else {
            return;
        };
        let start = {
            let mut guard = queue.todo.lock();
            guard.0.extend(todo);
            #[cfg(target_os = "macos")]
            if queue.dir == Path::new("/") {
                guard
                    .0
                    .make_contiguous()
                    .sort_by_key(|(name, _)| !matches!(name.as_ref(), "System" | "Users"));
            }
            let limit = if cfg!(target_os = "macos") { 4usize } else { 1 };
            let start = guard.0.len().min(limit.saturating_sub(guard.1));
            guard.1 += start;
            start
        };
        for _ in 0..start {
            self.start_size_worker(queue.clone(), cx);
        }
    }

    fn refresh_changed_sizes(&mut self) {
        let Some(model) = self.model.as_ref() else {
            return;
        };
        if model.version == self.folder_sizes.checked_version || self.folder_sizes.computing() {
            return;
        }
        self.folder_sizes.checked_version = model.version;
        let changed: Subfolders = model
            .entries
            .iter()
            .filter(|e| e.kind == EntryKind::Dir && !e.denied)
            .filter(|e| self.folder_sizes.seen.get(&e.name) != Some(&e.modified))
            .map(|e| (Arc::clone(&e.name), e.modified))
            .collect();
        if changed.is_empty() {
            return;
        }
        self.folder_sizes.seen.extend(changed.iter().cloned());
        self.folder_sizes.waiting.extend(changed);
    }

    fn refresh_outdated_sizes(&mut self, cx: &mut App) {
        let Some(dir) = self.folder_sizes.dir.clone() else {
            return;
        };
        let shared = shared(cx);
        let rev = shared.outdated_rev.load(Ordering::Relaxed);
        if rev == self.folder_sizes.outdated_seen {
            return;
        }
        self.folder_sizes.outdated_seen = rev;
        let mut stale = Vec::new();
        {
            let folder = key(&dir);
            let known = shared.known.lock();
            for (name, modified) in &self.folder_sizes.seen {
                if self.folder_sizes.pending.contains(name)
                    || self.folder_sizes.waiting.contains_key(name)
                {
                    continue;
                }
                if known
                    .get(&child_key(&folder, name))
                    .is_some_and(|k| k.outdated)
                {
                    stale.push((Arc::clone(name), *modified));
                }
            }
        }
        self.folder_sizes.waiting.extend(stale);
    }

    fn track_expanded_folders(&mut self, cx: &mut App) {
        let Some(version) = self.model.as_ref().map(|m| m.version) else {
            return;
        };
        let mark = (self.tree_revision(), version);
        if self.folder_sizes.tree_checked == Some(mark) {
            return;
        }
        self.folder_sizes.tree_checked = Some(mark);
        let (Some(dir), Some(queue)) = (
            self.folder_sizes.dir.clone(),
            self.folder_sizes.queue.clone(),
        ) else {
            return;
        };
        let Some(entries) = self.tree_view() else {
            return;
        };
        let shared = shared(cx);
        let folder = key(&dir);
        let mut changed = false;
        for entry in entries
            .iter()
            .filter(|e| e.kind == EntryKind::Dir && arke_core::tree::parent(&e.name).is_some())
        {
            if self.folder_sizes.seen.get(&entry.name) == Some(&entry.modified) {
                continue;
            }
            let name = Arc::clone(&entry.name);
            self.folder_sizes
                .seen
                .insert(Arc::clone(&name), entry.modified);
            let known = shared.get_key(&child_key(&folder, &name));
            if let Some(known) = known {
                Arc::make_mut(&mut self.folder_sizes.sizes)
                    .insert(Arc::clone(&name), known.size.bytes);
                changed = true;
            }
            if !(queue.reuse && known.is_some_and(|k| k.reusable(entry.modified))) {
                self.folder_sizes.waiting.insert(name, entry.modified);
            }
        }
        if changed {
            self.folder_sizes.rev += 1;
        }
    }

    fn start_size_worker(&self, queue: Arc<SizeQueue>, cx: &mut App) {
        let fs = Arc::clone(&self.services.fs);
        let index = if cfg!(target_os = "macos") {
            None
        } else {
            crate::global_search::GlobalSearch::local_service(cx)
        };
        let shared = shared(cx);
        let mut worker = SizeWorker {
            queue,
            tx: self.events_tx.clone(),
            started: false,
            current: None,
            finished: false,
        };
        spawn_thread("folder-sizes", move || {
            worker.started = true;
            #[cfg(not(test))]
            crate::platform::sys::lower_io_priority();
            let queue = Arc::clone(&worker.queue);
            let path = &queue.dir;
            let cancel = &queue.cancel;
            let followed = shared.follow(&*fs, path);
            let mut asking = shared.begin(path, 1, followed);
            let indexed: HashMap<String, DirSize> = index
                .and_then(|svc| svc.child_dir_sizes(path, cancel))
                .map_or_default(|sizes| {
                    sizes
                        .into_iter()
                        .map(|(name, size)| (name.to_lowercase(), size))
                        .collect()
                });
            loop {
                let next = {
                    let mut guard = queue.todo.lock();
                    let next = guard.0.pop_front();
                    if next.is_none() {
                        guard.1 -= 1;
                    }
                    next
                };
                let Some((name, modified)) = next else {
                    worker.finish();
                    return;
                };
                if cancel.load(Ordering::Relaxed) {
                    worker.finish();
                    return;
                }
                worker.current = Some(Arc::clone(&name));
                let full = path.join(&*name);
                if let Some(&size) = indexed.get(&name.to_lowercase()) {
                    asking.reading();
                    asking.put(&full, size, modified);
                    worker.current = None;
                    worker.send(name, Some(size.bytes));
                    continue;
                }
                let mut last = Instant::now();
                let mut bytes = 0;
                let mut reported = 0;
                let mut progress = |delta| {
                    if cfg!(target_os = "macos") {
                        bytes += delta;
                        if bytes != reported && last.elapsed() >= Duration::from_millis(200) {
                            worker.report(Arc::clone(&name), Some(bytes), true);
                            reported = bytes;
                            last = Instant::now();
                        }
                    }
                };
                let size = shared.walk(&*fs, &full, modified, queue.reuse, cancel, &mut progress);
                if cancel.load(Ordering::Relaxed) {
                    worker.finish();
                    return;
                }
                worker.current = None;
                worker.send(name, size.map(|s| s.bytes));
            }
        });
    }

    pub(super) fn handle_folder_size(
        &mut self,
        dir: &Path,
        name: Arc<str>,
        bytes: Option<u64>,
        progress: bool,
        cx: &mut Context<Self>,
    ) {
        if self.folder_sizes.dir.as_deref() != Some(dir) {
            return;
        }
        if progress {
            if self.folder_sizes.pending.contains(&name) && let Some(bytes) = bytes {
                let sizes = Arc::make_mut(&mut self.folder_sizes.sizes);
                if sizes.get(&name).is_none_or(|old| *old < bytes) {
                    sizes.insert(name, bytes);
                    self.folder_sizes.rev += 1;
                    self.ensure_sorted(cx);
                    cx.notify();
                }
            }
            return;
        }
        self.folder_sizes.pending.remove(&name);
        if cfg!(target_os = "macos") {
            if bytes.is_none()
                || shared(cx)
                    .get(&dir.join(&*name))
                    .is_some_and(|k| k.size.partial)
            {
                self.folder_sizes.partial.insert(Arc::clone(&name));
            } else {
                self.folder_sizes.partial.remove(&name);
            }
        }
        let before = self.folder_sizes.sizes.get(&name).copied();
        if before != bytes {
            let sizes = Arc::make_mut(&mut self.folder_sizes.sizes);
            match bytes {
                Some(bytes) => sizes.insert(Arc::clone(&name), bytes),
                None => sizes.remove(&name),
            };
            self.folder_sizes.rev += 1;
        }
        if let Some(queue) = self.folder_sizes.queue.clone() {
            let restart = {
                let mut todo = queue.todo.lock();
                let idle = !todo.0.is_empty() && todo.1 == 0;
                todo.1 += usize::from(idle);
                idle
            };
            if restart {
                self.start_size_worker(queue, cx);
            }
        }
        self.ensure_sorted(cx);
        cx.notify();
    }

    pub(super) fn folder_contents_changed(&self, cx: &mut App) {
        if let Some(path) = self.model.as_ref().map(|m| m.path.as_path())
            && shared(cx).outdate_with_ancestors(path)
        {
            cx.set_global(SizesOutdated);
        }
    }

    #[cfg(test)]
    pub(crate) fn folder_sizes_computing(&self) -> bool {
        self.folder_sizes.computing()
    }

    #[cfg(test)]
    pub(crate) fn folder_sizes_pending(&self) -> usize {
        self.folder_sizes.pending.len()
    }

    #[cfg(test)]
    pub(crate) fn folder_sizes_state(&self) -> String {
        let f = &self.folder_sizes;
        let queue = f.queue.as_ref().map(|q| {
            let (todo, running) = {
                let t = q.todo.lock();
                (
                    t.0.iter().map(|x| Arc::clone(&x.0)).collect::<Vec<_>>(),
                    t.1,
                )
            };
            let cancel = q.cancel.load(Ordering::Relaxed);
            format!("todo={todo:?} running={running} cancel={cancel}")
        });
        format!(
            "dir={:?} sizes={:?} pending={:?} waiting={:?} stale={} queue={queue:?} rev={}",
            f.dir,
            f.sizes,
            f.pending,
            f.waiting.keys().collect::<Vec<_>>(),
            f.stale,
            f.rev
        )
    }

    pub(crate) fn folder_size(&self, name: &str) -> FolderSize {
        if self.folder_sizes.is_on()
            && let Some(bytes) = self.archived_size(name)
        {
            return FolderSize::Known { bytes, fresh: true };
        }
        if self.folder_sizes.dir.is_none() {
            return self.asked_size(name);
        }
        let pending = self.folder_sizes.pending.contains(name)
            || self.folder_sizes.waiting.contains_key(name);
        match self.folder_sizes.sizes.get(name) {
            Some(&bytes) => FolderSize::Known {
                bytes,
                fresh: !pending,
            },
            None if pending => FolderSize::Computing,
            None => FolderSize::Unknown,
        }
    }

    pub(super) fn hit_size(&self, hit: &arke_core::SearchHit) -> FolderSize {
        let Some(shared) = &self.folder_sizes.shared else {
            return FolderSize::Unknown;
        };
        let is_folder = hit.entry.kind == EntryKind::Dir;
        let Some(results) = self.search.results.as_ref().filter(|_| is_folder) else {
            return FolderSize::Unknown;
        };
        let known = shared.get(&results.root.join(&*hit.rel));
        known.map_or(FolderSize::Unknown, |known| FolderSize::Known {
            bytes: known.size.bytes,
            fresh: known.reusable_to_the_second(hit.entry.modified),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arke_core::Entry;
    use arke_core::fake::FakeFs;

    fn test_shared() -> Arc<SharedSizes> {
        Arc::new(SharedSizes::new(Arc::new(DiskTurns::new(|_| Some(false)))))
    }

    fn size(bytes: u64) -> DirSize {
        DirSize {
            bytes,
            files: 1,
            partial: false,
        }
    }

    fn file(name: &str, size: u64) -> Entry {
        Entry::new(name, EntryKind::File, size, None, 0)
    }

    fn dir(name: &str) -> Entry {
        Entry::new(name, EntryKind::Dir, 0, None, 0)
    }

    #[test]
    fn changes_outdate_the_folder_and_its_ancestors() {
        let shared = test_shared();
        let u = Path::new("u");
        let (a, c) = (u.join("a"), u.join("c"));
        let b = a.join("b");
        let all = [u.to_path_buf(), a.clone(), b.clone(), c.clone()];
        {
            let walk = shared.begin(u, SEED_DEPTH, true);
            for p in &all {
                walk.put(p, size(1), None);
            }
        }
        shared.outdate_with_ancestors(&b);
        assert_eq!(shared.get(&a).map(|k| k.size.bytes), Some(1));
        let left: Vec<bool> = all
            .iter()
            .map(|p| shared.reusable(p, None).is_some())
            .collect();
        assert_eq!(left, [false, false, false, true]);
        let at = Some(SystemTime::now());
        assert_eq!(shared.reusable(&c, at), None);
    }

    #[test]
    fn a_size_respects_the_platform_reuse_window_and_invalidation() {
        let now = Instant::now();
        let known = |until| Known {
            size: size(1),
            modified: None,
            until,
            outdated: false,
        };
        assert!(known(None).recent(), "followed: until a change");
        let fast = trusted_until(now, Duration::ZERO);
        assert_eq!(fast - now, Duration::from_secs(if cfg!(target_os = "macos") { 5 } else { 0 }));
        let cached = known(Some(fast));
        assert!(!cached.reusable(Some(SystemTime::UNIX_EPOCH)));
        assert_eq!(cached.reusable(None), cfg!(target_os = "macos"));
        let hour = Duration::from_secs(3600);
        assert!(known(Some(trusted_until(now, hour))).recent());
        assert!(
            !Known {
                outdated: true,
                ..known(None)
            }
            .recent()
        );
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn a_size_is_walked_again_only_after_a_change_inside() {
        let fs = FakeFs::new();
        fs.insert_dir(r"C:\v", vec![dir("big")]);
        fs.insert_dir(
            r"C:\v\big",
            vec![dir("deep"), dir("other"), file("a", 1000)],
        );
        fs.insert_dir(r"C:\v\big\deep", vec![file("b", 20)]);
        fs.insert_dir(r"C:\v\big\other", vec![dir("sub")]);
        fs.insert_dir(r"C:\v\big\other\sub", vec![file("c", 3)]);
        let shared = test_shared();
        let never = AtomicBool::new(false);
        let big = Path::new(r"C:\v\big");
        let total = || shared.total_of(&*fs, big, &never);

        let reads = fs.read_dir_calls();
        assert_eq!(total(), Some(1023));
        assert_eq!(fs.read_dir_calls() - reads, 4, "big, deep, other, sub");
        assert_eq!(
            fs.watcher_count(Path::new(r"C:\")),
            1,
            "the volume's changes are followed"
        );

        let reads = fs.read_dir_calls();
        assert_eq!(total(), Some(1023));
        assert_eq!(fs.read_dir_calls(), reads, "not walked again");

        fs.add_file(Path::new(r"C:\v\big\deep"), "more", 5000);
        fs.emit(
            Path::new(r"C:\"),
            &WatchEvent::Changed(vec![PathBuf::from(r"C:\v\big\deep\more")]),
        );
        assert_eq!(shared.reusable(big, None), None);
        let reads = fs.read_dir_calls();
        assert_eq!(total(), Some(6023));
        assert_eq!(
            fs.read_dir_calls() - reads,
            2,
            "big and deep: other's size is still known"
        );
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn a_change_during_a_walk_leaves_its_size_out_of_date() {
        let fs = FakeFs::new();
        fs.insert_dir(r"C:\v", vec![dir("big")]);
        fs.insert_dir(r"C:\v\big", vec![dir("deep"), file("a", 1)]);
        fs.insert_dir(r"C:\v\big\deep", vec![file("b", 1)]);
        fs.hang(r"C:\v\big\deep");
        let shared = test_shared();
        let big = Path::new(r"C:\v\big");
        let reads = fs.read_dir_calls();
        let walk = {
            let (shared, fs) = (Arc::clone(&shared), Arc::clone(&fs));
            std::thread::spawn(move || {
                shared.total_of(&*fs, Path::new(r"C:\v\big"), &AtomicBool::new(false))
            })
        };
        while fs.read_dir_calls() < reads + 2 {
            std::thread::yield_now();
        }
        fs.emit(
            Path::new(r"C:\"),
            &WatchEvent::Changed(vec![PathBuf::from(r"C:\v\big\deep\b")]),
        );
        fs.release(Path::new(r"C:\v\big\deep"));
        assert_eq!(walk.join().unwrap(), Some(2));
        assert_eq!(shared.reusable(big, None), None, "walked again next time");
        assert_eq!(
            shared.get(big).map(|k| k.size.bytes),
            Some(2),
            "shown meanwhile"
        );
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn where_changes_cant_be_followed_a_size_lasts_as_long_as_its_walk() {
        let fs = FakeFs::new();
        fs.insert_dir(r"C:\v", vec![dir("big")]);
        fs.insert_dir(r"C:\v\big", vec![file("a", 1)]);
        fs.fail(r"C:\", std::io::ErrorKind::Unsupported);
        let shared = test_shared();
        let big = Path::new(r"C:\v\big");
        assert_eq!(shared.total_of(&*fs, big, &AtomicBool::new(false)), Some(1));
        assert_eq!(fs.watcher_count(Path::new(r"C:\")), 0);
        assert!(
            shared.get(big).is_some_and(|k| k.until.is_some()),
            "good for the walk's time only"
        );
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn a_short_name_in_a_change_outdates_everything_below_the_folder_holding_it() {
        assert_eq!(
            Change::at(Path::new(r"C:\Data\PROJEC~1\a.txt")),
            Change::Below(key(Path::new(r"C:\Data")))
        );
        assert_eq!(
            Change::at(Path::new(r"C:\Data\Projects\a.txt")),
            Change::At(key(Path::new(r"c:\data\projects\A.TXT")))
        );
        let shared = test_shared();
        {
            let walk = shared.begin(Path::new(r"C:\"), SEED_DEPTH, true);
            for path in [
                r"C:\Data",
                r"C:\Data\Projects",
                r"C:\Data\Projects\x",
                r"C:\Other",
            ] {
                walk.put(Path::new(path), size(1), None);
            }
        }
        shared.changed(&Change::at(Path::new(r"C:\Data\PROJEC~1\a.txt")));
        let good = |path: &str| shared.reusable(Path::new(path), None).is_some();
        assert!(!good(r"C:\Data\Projects\x"), "below it");
        assert!(!good(r"C:\Data"));
        assert!(good(r"C:\Other"));
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn a_walk_notes_changes_as_deep_as_the_sizes_it_keeps() {
        let shared = test_shared();
        let walk = shared.begin(Path::new(r"C:\v"), 1, true);
        for i in 0..3 {
            shared.changed(&Change::at(Path::new(&format!(r"C:\v\a\deep\f{i}"))));
        }
        shared.changed(&Change::at(Path::new(r"C:\elsewhere\f")));
        assert_eq!(
            *walk.log.changes.lock(),
            HashSet::from([Change::At(key(Path::new(r"C:\v\a")))])
        );
        walk.put(Path::new(r"C:\v\a"), size(1), None);
        walk.put(Path::new(r"C:\v\b"), size(1), None);
        assert_eq!(shared.reusable(Path::new(r"C:\v\a"), None), None);
        assert_eq!(shared.reusable(Path::new(r"C:\v\b"), None), Some(1));
    }
}

fn personal_item(name: &str) -> bool {
    !name.starts_with('.')
        && !name.eq_ignore_ascii_case("Applications")
        && !name.eq_ignore_ascii_case("Library")
        && arke_core::tree::parent(name).is_none()
}

#[cfg(target_os = "macos")]
impl Explorer {
    pub(super) fn storage_labels(&self) -> Vec<String> {
        use arke_core::format::format_size;
        let mut labels = Vec::new();
        if crate::platform::macos::access::root() {
            labels.push("ROOT · Administrator session".to_owned());
        }
        let Some(model) = self.model.as_ref().filter(|_| !self.search.mode) else {
            return labels;
        };
        if model.path == crate::paths::home() && self.folder_sizes.is_on() {
            let mut personal = 0u64;
            let mut other = 0u64;
            let mut pending = !model.complete;
            let mut partial = false;
            for e in model.entries.iter().filter(|e| arke_core::tree::parent(&e.name).is_none()) {
                let bytes = match e.kind {
                    EntryKind::File => e.size,
                    EntryKind::Dir => {
                        partial |= self.folder_sizes.partial.contains(&e.name);
                        match self.folder_size(&e.name) {
                            FolderSize::Known { bytes, fresh } => {
                                pending |= !fresh;
                                bytes
                            }
                            FolderSize::Computing => {
                                pending = true;
                                continue;
                            }
                            FolderSize::Unknown => {
                                partial = true;
                                continue;
                            }
                        }
                    }
                    _ => continue,
                };
                if personal_item(&e.name) {
                    personal = personal.saturating_add(bytes);
                } else {
                    other = other.saturating_add(bytes);
                }
            }
            let state = if pending { "…" } else if partial { " (partial)" } else { "" };
            labels.push(format!(
                "Home {}{} · My files {} · Library, apps & hidden {}",
                format_size(personal.saturating_add(other)), state,
                format_size(personal), format_size(other),
            ));
        }
        if self.folder_sizes.dir.as_ref() == Some(&model.path)
            && !self.folder_sizes.partial.is_empty()
        {
            labels.push(format!(
                "{} incomplete folder sizes · some items unreadable",
                self.folder_sizes.partial.len()
            ));
        }
        if let Some((free, capacity)) =
            crate::platform::macos::volumes::volume(&model.path).and_then(|v| v.space)
        {
            labels.push(format!(
                "Disk {} used of {} · {} free",
                format_size(capacity.saturating_sub(free)),
                format_size(capacity),
                format_size(free)
            ));
        }
        labels
    }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn mac_live_personal_items() {
    for name in ["Library", "Applications", ".config", "Documents/child"] {
        assert!(!personal_item(name), "{name}");
    }
    assert!(personal_item("Documents"));
    assert!(personal_item("My Photos"));
}
