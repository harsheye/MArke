// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{App, Global};
use parking_lot::{Condvar, Mutex};

type Known = (Option<bool>, Option<Arc<Mutex<()>>>);

pub(crate) struct DiskTurns {
    seeks: fn(&Path) -> Option<bool>,
    state: Mutex<State>,
    walks: Mutex<Walks>,
    walk_done: Condvar,
    side_by_side: usize,
}

#[derive(Default)]
struct State {
    #[cfg(not(windows))]
    points: Vec<PathBuf>,
    volumes: HashMap<PathBuf, Volume>,
}

struct Volume {
    seeks: Option<bool>,
    turn: Option<Arc<Mutex<()>>>,
    current: bool,
}

#[derive(Default)]
struct Walks {
    alone: HashSet<PathBuf>,
    side_by_side: usize,
    waiting: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Lane {
    Alone(PathBuf),
    SideBySide,
}

pub(crate) struct Walk<'a> {
    turns: &'a DiskTurns,
    lane: Lane,
    reads: Option<Arc<Mutex<()>>>,
}

impl Walk<'_> {
    pub(crate) fn reads(&self) -> Option<&Mutex<()>> {
        self.reads.as_deref()
    }
}

impl Drop for Walk<'_> {
    fn drop(&mut self) {
        let mut walks = self.turns.walks.lock();
        match &self.lane {
            Lane::Alone(root) => {
                walks.alone.remove(root);
            }
            Lane::SideBySide => walks.side_by_side -= 1,
        }
        drop(walks);
        self.turns.walk_done.notify_all();
    }
}

impl DiskTurns {
    pub(crate) fn new(seeks: fn(&Path) -> Option<bool>) -> Self {
        Self {
            seeks,
            state: Mutex::new(State::default()),
            walks: Mutex::default(),
            walk_done: Condvar::new(),
            side_by_side: std::thread::available_parallelism().map_or(1, std::num::NonZero::get),
        }
    }

    #[cfg(not(windows))]
    pub(crate) fn set_mount_points(&self, points: Vec<PathBuf>) {
        let mut state = self.state.lock();
        state.points = points;
        for volume in state.volumes.values_mut() {
            volume.current = false;
        }
    }

    #[cfg(any(windows, test))]
    pub(crate) fn drives_changed(&self) {
        for volume in self.state.lock().volumes.values_mut() {
            volume.current = false;
        }
    }

    pub(crate) fn volume_of(&self, path: &Path) -> Option<PathBuf> {
        self.state.lock().root_of(path)
    }

    pub(crate) fn turn(&self, path: &Path) -> Option<Arc<Mutex<()>>> {
        self.known(path)?.1
    }

    #[cfg(test)]
    pub(crate) fn ask(&self, path: &Path) -> Option<Arc<Mutex<()>>> {
        let root = self.state.lock().root_of(path)?;
        self.ask_root(root).1
    }

    fn known(&self, path: &Path) -> Option<Known> {
        let root = {
            let state = self.state.lock();
            let root = state.root_of(path)?;
            match state.volumes.get(&root) {
                Some(volume) if volume.current => {
                    return Some((volume.seeks, volume.turn.clone()));
                }
                _ => root,
            }
        };
        Some(self.ask_root(root))
    }

    fn ask_root(&self, root: PathBuf) -> Known {
        let seeks = (self.seeks)(&root);
        let mut state = self.state.lock();
        let volume = state.volumes.entry(root).or_insert(Volume {
            seeks,
            turn: None,
            current: true,
        });
        volume.seeks = seeks;
        volume.current = true;
        if seeks != Some(true) {
            volume.turn = None;
        } else if volume.turn.is_none() {
            volume.turn = Some(Arc::default());
        }
        let known = (volume.seeks, volume.turn.clone());
        drop(state);
        known
    }

    pub(crate) fn seeks(&self, path: &Path) -> Option<bool> {
        let state = self.state.lock();
        let root = state.root_of(path)?;
        state.volumes.get(&root).map(|volume| volume.turn.is_some())
    }

    pub(crate) fn walk(&self, path: &Path, cancel: &AtomicBool) -> Option<Walk<'_>> {
        let (seeks, reads) = self.known(path).unwrap_or((Some(false), None));
        let lane = match (seeks, self.volume_of(path)) {
            // macOS currently returns unknown even for the startup disk.
            // Keep removable and network volumes on the serial path.
            #[cfg(target_os = "macos")]
            (None, Some(root)) if root == Path::new("/") => Lane::SideBySide,
            (Some(false), _) | (_, None) => Lane::SideBySide,
            (_, Some(root)) => Lane::Alone(root),
        };
        let mut walks = self.walks.lock();
        loop {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let free = match &lane {
                Lane::Alone(root) => walks.alone.insert(root.clone()),
                Lane::SideBySide if walks.side_by_side < self.side_by_side => {
                    walks.side_by_side += 1;
                    true
                }
                Lane::SideBySide => false,
            };
            if free {
                break;
            }
            walks.waiting += 1;
            self.walk_done.wait(&mut walks);
            walks.waiting -= 1;
        }
        drop(walks);
        Some(Walk {
            turns: self,
            lane,
            reads,
        })
    }

    pub(crate) fn wake_walks(&self) {
        drop(self.walks.lock());
        self.walk_done.notify_all();
    }

    #[cfg(test)]
    fn waiting(&self) -> usize {
        self.walks.lock().waiting
    }
}

impl State {
    #[cfg_attr(
        windows,
        expect(clippy::unused_self, reason = "the mount points are kept on unix only")
    )]
    fn root_of(&self, path: &Path) -> Option<PathBuf> {
        #[cfg(windows)]
        {
            crate::media::drive_root(path)
        }
        #[cfg(not(windows))]
        {
            crate::media::mount_root(&self.points, path)
        }
    }
}

fn system_seeks(root: &Path) -> Option<bool> {
    if cfg!(test) {
        Some(false)
    } else {
        crate::platform::sys::drive_seek_penalty(root)
    }
}

struct GlobalTurns(Arc<DiskTurns>);

impl Global for GlobalTurns {}

pub(crate) fn global(cx: &mut App) -> Arc<DiskTurns> {
    if let Some(turns) = cx.try_global::<GlobalTurns>() {
        return Arc::clone(&turns.0);
    }
    let turns = Arc::new(DiskTurns::new(system_seeks));
    cx.set_global(GlobalTurns(Arc::clone(&turns)));
    turns
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    static ASKED: AtomicUsize = AtomicUsize::new(0);

    #[expect(
        clippy::unnecessary_wraps,
        reason = "stands in for the system's answer, which may be unknown"
    )]
    fn hdd_only(root: &Path) -> Option<bool> {
        ASKED.fetch_add(1, Ordering::SeqCst);
        Some(root == Path::new(if cfg!(windows) { r"D:\" } else { "/mnt/hdd" }))
    }

    #[test]
    fn files_of_a_spinning_disk_share_one_turn() {
        let turns = DiskTurns::new(hdd_only);
        #[cfg(not(windows))]
        turns.set_mount_points(vec![PathBuf::from("/"), PathBuf::from("/mnt/hdd")]);
        let (a, b, ssd) = if cfg!(windows) {
            (r"D:\photos\a.jpg", r"D:\other\b.jpg", r"C:\photos\c.jpg")
        } else {
            (
                "/mnt/hdd/photos/a.jpg",
                "/mnt/hdd/other/b.jpg",
                "/home/me/c.jpg",
            )
        };
        let first = turns
            .turn(Path::new(a))
            .expect("a turn on the spinning disk");
        let second = turns.turn(Path::new(b)).expect("the same disk's");
        assert!(Arc::ptr_eq(&first, &second));
        assert!(turns.turn(Path::new(ssd)).is_none());
        assert!(turns.turn(Path::new(ssd)).is_none());
        assert_eq!(
            ASKED.load(Ordering::SeqCst),
            2,
            "each volume asked about once"
        );
        assert!(turns.turn(Path::new("relative.jpg")).is_none());
        assert_eq!(ASKED.load(Ordering::SeqCst), 2);

        turns.drives_changed();
        let again = turns.turn(Path::new(a)).expect("still a spinning disk");
        assert!(Arc::ptr_eq(&first, &again));
        assert_eq!(ASKED.load(Ordering::SeqCst), 3, "asked again once");
        assert!(turns.turn(Path::new(b)).is_some());
        assert_eq!(ASKED.load(Ordering::SeqCst), 3);
    }

    fn disks(root: &Path) -> Option<bool> {
        let (hdd, ssd) = if cfg!(windows) {
            (r"D:\", r"C:\")
        } else {
            ("/mnt/hdd", "/")
        };
        if root == Path::new(hdd) {
            Some(true)
        } else if root == Path::new(ssd) {
            Some(false)
        } else {
            None
        }
    }

    fn test_turns() -> Arc<DiskTurns> {
        let turns = DiskTurns::new(disks);
        #[cfg(not(windows))]
        turns.set_mount_points(vec![
            PathBuf::from("/"),
            PathBuf::from("/mnt/hdd"),
            PathBuf::from("/mnt/usb"),
        ]);
        Arc::new(turns)
    }

    fn places() -> [[&'static Path; 2]; 3] {
        if cfg!(windows) {
            [
                [Path::new(r"D:\a"), Path::new(r"D:\b")],
                [Path::new(r"C:\a"), Path::new(r"C:\b")],
                [Path::new(r"E:\a"), Path::new(r"E:\b")],
            ]
        } else {
            [
                [Path::new("/mnt/hdd/a"), Path::new("/mnt/hdd/b")],
                [Path::new("/home/a"), Path::new("/home/b")],
                [Path::new("/mnt/usb/a"), Path::new("/mnt/usb/b")],
            ]
        }
    }

    fn until_waiting(turns: &DiskTurns, walks: usize) {
        while turns.waiting() < walks {
            std::thread::yield_now();
        }
    }

    #[test]
    fn walks_of_one_spinning_disk_take_turns_and_other_disks_dont_wait() {
        let turns = test_turns();
        let never = AtomicBool::new(false);
        let [hdd, ssd, usb] = places();
        let first = turns.walk(hdd[0], &never).expect("the disk is free");
        assert!(
            first.reads().is_some(),
            "folders are listed in the disk's turn"
        );
        let beside = turns.walk(ssd[0], &never).expect("another disk");
        assert!(beside.reads().is_none());
        let unknown = turns.walk(usb[0], &never).expect("another disk");
        assert!(
            unknown.reads().is_none(),
            "thumbnails there don't take turns"
        );

        let second_done = Arc::new(AtomicBool::new(false));
        let second = {
            let (turns, done) = (Arc::clone(&turns), Arc::clone(&second_done));
            std::thread::spawn(move || {
                let walk = turns.walk(hdd[1], &AtomicBool::new(false));
                done.store(true, Ordering::SeqCst);
                walk.is_some()
            })
        };
        until_waiting(&turns, 1);
        assert!(!second_done.load(Ordering::SeqCst), "waits for the first");
        drop(beside);
        assert!(!second_done.load(Ordering::SeqCst));
        drop(first);
        assert!(second.join().unwrap(), "goes once the first is done");

        let held = Arc::clone(&turns);
        let other =
            std::thread::spawn(move || held.walk(usb[1], &AtomicBool::new(false)).is_some());
        until_waiting(&turns, 1);
        drop(unknown);
        assert!(other.join().unwrap());
    }

    #[test]
    fn walks_of_a_solid_state_disk_run_side_by_side() {
        let turns = test_turns();
        let never = AtomicBool::new(false);
        let [_, ssd, _] = places();
        let held: Vec<Walk<'_>> = (0..turns.side_by_side)
            .map(|_| turns.walk(ssd[0], &never).expect("side by side"))
            .collect();
        assert_eq!(held.len(), turns.side_by_side);
        let more = {
            let turns = Arc::clone(&turns);
            std::thread::spawn(move || turns.walk(ssd[1], &AtomicBool::new(false)).is_some())
        };
        until_waiting(&turns, 1);
        drop(held);
        assert!(more.join().unwrap());
    }

    #[test]
    fn a_waiting_walk_gives_up_once_stopped() {
        let turns = test_turns();
        let [hdd, _, _] = places();
        let first = turns.walk(hdd[0], &AtomicBool::new(false)).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let waiting = {
            let (turns, cancel) = (Arc::clone(&turns), Arc::clone(&cancel));
            std::thread::spawn(move || turns.walk(hdd[1], &cancel).is_some())
        };
        until_waiting(&turns, 1);
        cancel.store(true, Ordering::Relaxed);
        turns.wake_walks();
        assert!(!waiting.join().unwrap(), "gave up");
        assert!(turns.walk(hdd[1], &AtomicBool::new(true)).is_none());
        drop(first);
    }

    #[test]
    fn whether_a_disk_seeks_is_known_once_a_turn_asked() {
        let turns = test_turns();
        let (hdd, ssd, hdd_root, ssd_root) = if cfg!(windows) {
            (r"D:\photos\a.jpg", r"C:\photos\c.jpg", r"D:\", r"C:\")
        } else {
            ("/mnt/hdd/photos/a.jpg", "/home/me/c.jpg", "/mnt/hdd", "/")
        };
        assert_eq!(turns.seeks(Path::new(hdd)), None, "not asked yet");
        assert_eq!(turns.seeks(Path::new(ssd)), None);
        assert!(turns.ask(Path::new(hdd_root)).is_some());
        assert!(turns.ask(Path::new(ssd_root)).is_none());
        assert_eq!(turns.seeks(Path::new(hdd)), Some(true));
        assert_eq!(turns.seeks(Path::new(ssd)), Some(false));
        assert_eq!(turns.seeks(Path::new("relative.jpg")), None);
    }
}
