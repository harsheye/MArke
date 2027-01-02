// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use std::sync::atomic::Ordering;

use super::*;
use crate::fake::FakeFs;
use crate::fs::Fs;
use crate::index::storage::push_entry;
use crate::journal::{Journal, LISTED_ROOT, Listed};

#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn builds_from_a_listing_with_the_same_rules_and_walks_the_rest() {
    const DIR: u32 = 0x10;
    let listing = vec![
        listed(LISTED_ROOT, "Users", DIR, 0),
        listed(LISTED_ROOT, "$Recycle.Bin", DIR | 0x6, 0),
        listed(LISTED_ROOT, "pagefile.sys", 0x26, 4096),
        listed(0, "me", DIR, 0),
        listed(1, "deleted.txt", 0x20, 1),
        listed(3, "proj", DIR, 0),
        Listed {
            link: true,
            ..listed(3, "link", DIR | 0x400, 0)
        },
        listed(3, "OneDrive-placeholder", DIR | 0x0040_0000, 0),
        listed(5, "src", DIR, 0),
        listed(5, "target", DIR, 0),
        listed(5, "README.md", 0x20, 10),
        listed(5, "Cargo.toml", 0x20, 20),
        listed(6, "inside-link.txt", 0x20, 1),
        listed(7, "cloud.txt", 0x20, 1),
        listed(8, "main.rs", 0x20, 30),
        listed(9, "debug", DIR, 0),
        listed(15, "arke.exe", 0x20, 1),
    ];
    let journal = crate::journal::FakeJournal::new(1);
    journal.set_listing(r"C:\", listing);
    let fs = FakeFs::new();
    fs.insert_dir(r"D:\", vec![file("walked.txt")]);
    let build = |list: Lister| {
        Index::build_listed(
            fs.as_ref(),
            &[PathBuf::from(r"C:\"), PathBuf::from(r"D:\")],
            2,
            &AtomicBool::new(false),
            &BuildProgress::default(),
            &|| {},
            &BuildRules {
                skip_build_dirs: true,
                excluded: vec![PathBuf::from(r"c:\users\me\proj\SRC")],
                ..BuildRules::default()
            },
            list,
        )
    };
    let j = Arc::clone(&journal);
    let index = build(&move |root, sink| j.list(root, sink));
    assert_eq!(
        all_paths(&index),
        [
            r"C:\",
            r"C:\$Recycle.Bin",
            r"C:\Users",
            r"C:\Users\me",
            r"C:\Users\me\OneDrive-placeholder",
            r"C:\Users\me\OneDrive-placeholder\cloud.txt",
            r"C:\Users\me\link",
            r"C:\Users\me\proj",
            r"C:\Users\me\proj\Cargo.toml",
            r"C:\Users\me\proj\README.md",
            r"C:\Users\me\proj\src",
            r"C:\Users\me\proj\target",
            r"C:\pagefile.sys",
            r"D:\",
            r"D:\walked.txt",
        ]
    );
    let hits = find(&index, "README", 1, true);
    assert_eq!((hits[0].size, hits[0].is_dir), (10, false));
    assert!(hits[0].modified.is_some());
    assert!(find(&index, "pagefile", 1, false).is_empty());

    let j = journal;
    let index = build(&move |root, sink| {
        let mut n = 0;
        j.list(root, &mut |batch| {
            n += 1;
            n < 3 && sink(batch)
        })
    });
    assert_eq!(all_paths(&index), [r"C:\", r"D:\", r"D:\walked.txt"]);
    let mut pool = Names::default();
    for name in [r"C:\", r"D:\", "walked.txt"] {
        push_entry(&mut pool, name);
    }
    assert_eq!(&*index.names, &*pool);
}

#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn skips_nas_snapshots_recycle_bins_and_thumbnails() {
    let fs = FakeFs::new();
    fs.insert_dir(
        r"\\nas\share",
        vec![
            dir("docs"),
            dir("#snapshot"),
            dir("#recycle"),
            dir("@eaDir"),
        ],
    );
    fs.insert_dir(r"\\nas\share\docs", vec![file("plan.xlsx")]);
    fs.insert_dir(r"\\nas\share\#snapshot", vec![dir("GMT+08-2026.11.16")]);
    fs.insert_dir(
        r"\\nas\share\#snapshot\GMT+08-2026.11.16",
        vec![file("plan.xlsx")],
    );
    fs.insert_dir(r"\\nas\share\#recycle", vec![file("old-plan.xlsx")]);
    fs.insert_dir(r"\\nas\share\@eaDir", vec![file("plan.xlsx@SynoEAStream")]);
    let index = Index::build(
        fs.as_ref(),
        &[PathBuf::from(r"\\nas\share")],
        1,
        &AtomicBool::new(false),
        &BuildProgress::default(),
        &|| {},
        false,
    );
    assert_eq!(
        all_paths(&index),
        [
            r"\\nas\share",
            r"\\nas\share\#recycle",
            r"\\nas\share\#snapshot",
            r"\\nas\share\@eaDir",
            r"\\nas\share\docs",
            r"\\nas\share\docs\plan.xlsx",
        ]
    );
}

struct Listings {
    fs: Arc<FakeFs>,
    listed: parking_lot::Mutex<Vec<String>>,
    failing: Vec<String>,
    broken: Vec<String>,
}

impl Listings {
    fn new(fs: Arc<FakeFs>) -> Self {
        Self {
            fs,
            listed: parking_lot::Mutex::new(Vec::new()),
            failing: Vec::new(),
            broken: Vec::new(),
        }
    }
}

impl Fs for Listings {
    fn read_dir(&self, path: &Path) -> io::Result<crate::fs::DirIter> {
        let shown = path.display().to_string();
        self.listed.lock().push(shown.clone());
        if self.failing.contains(&shown) {
            return Err(io::ErrorKind::NotConnected.into());
        }
        let iter = self.fs.read_dir(path)?;
        if self.broken.contains(&shown) {
            let cut = std::iter::once(Err(io::Error::from(io::ErrorKind::ConnectionReset)));
            return Ok(Box::new(iter.chain(cut)));
        }
        Ok(iter)
    }
    fn stat(&self, path: &Path) -> io::Result<Entry> {
        self.fs.stat(path)
    }
    fn watch(&self, path: &Path, on_event: crate::fs::WatchCallback) -> io::Result<Box<dyn Send>> {
        self.fs.watch(path, on_event)
    }
    fn read(&self, path: &Path, max_len: u64) -> io::Result<Vec<u8>> {
        self.fs.read(path, max_len)
    }
    fn read_head(&self, path: &Path, len: u64) -> io::Result<Vec<u8>> {
        self.fs.read_head(path, len)
    }
}

fn dir_at(name: &str, secs: u64) -> Entry {
    Entry::new(
        name,
        EntryKind::Dir,
        0,
        Some(UNIX_EPOCH + Duration::from_secs(secs)),
        0,
    )
}

fn refresh_share(later: bool) -> Arc<FakeFs> {
    let share = REFRESH_SHARE;
    let fs = FakeFs::new();
    let moved = if later { 2_000 } else { 1_000 };
    fs.insert_dir(
        share,
        vec![
            dir_at("same", 1_000),
            dir_at("changed", moved),
            dir_at("parent", 1_000),
            dir_at("empty", 1_000),
        ],
    );
    fs.insert_dir(format!(r"{share}\parent"), vec![dir_at("deep", moved)]);
    let mut a = file("a.txt");
    a.size = if later { 99 } else { 1 };
    fs.insert_dir(format!(r"{share}\same"), vec![a]);
    let added = |name: &str| later.then(|| file(name));
    fs.insert_dir(
        format!(r"{share}\changed"),
        [Some(file("b.txt")), added("b2.txt")]
            .into_iter()
            .flatten()
            .collect(),
    );
    fs.insert_dir(
        format!(r"{share}\parent\deep"),
        [Some(file("d.txt")), added("d2.txt")]
            .into_iter()
            .flatten()
            .collect(),
    );
    fs.insert_dir(format!(r"{share}\empty"), vec![]);
    fs
}

const REFRESH_SHARE: &str = r"\\nas\s";

fn walk_recorded(
    fs: &Listings,
    old: Option<(&Index, &[PathBuf])>,
) -> (Index, Vec<String>, BuildProgress) {
    let progress = BuildProgress::default();
    let cancel = AtomicBool::new(false);
    let rules = BuildRules::default();
    let index = match old {
        Some((old, relist)) => {
            Index::refresh(fs, old, relist, 2, &cancel, &progress, &|| {}, &rules)
        }
        None => Index::build(
            fs,
            &[PathBuf::from(REFRESH_SHARE)],
            2,
            &cancel,
            &progress,
            &|| {},
            false,
        ),
    };
    let mut listed = std::mem::take(&mut *fs.listed.lock());
    listed.sort();
    (index, listed, progress)
}

fn at(rel: &str) -> String {
    format!(r"{REFRESH_SHARE}{rel}")
}

#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn refresh_lists_only_folders_that_may_have_changed() {
    let (old, listed, _) = walk_recorded(&Listings::new(refresh_share(false)), None);
    assert_eq!(listed.len(), 6);
    let (new, listed, progress) =
        walk_recorded(&Listings::new(refresh_share(true)), Some((&old, &[])));
    assert_eq!(
        listed,
        [
            at(""),
            at(r"\changed"),
            at(r"\empty"),
            at(r"\parent"),
            at(r"\parent\deep"),
        ]
    );
    assert_eq!(progress.reused.load(Ordering::Relaxed), 1);
    let (fresh, _, _) = walk_recorded(&Listings::new(refresh_share(true)), None);
    assert_eq!(all_paths(&new), all_paths(&fresh));
    let size_of =
        |index: &Index, name: &str| find(index, name, 1, true).first().map(|hit| hit.size);
    assert_eq!(size_of(&new, "a.txt"), Some(1), "taken over as it was");
    assert_eq!(size_of(&fresh, "a.txt"), Some(99));
}

#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn refresh_lists_again_what_it_cannot_trust() {
    let mut first = Listings::new(refresh_share(false));
    first.broken = vec![at(r"\same")];
    let (old, _, _) = walk_recorded(&first, None);
    let (_, listed, _) = walk_recorded(&Listings::new(refresh_share(false)), Some((&old, &[])));
    assert!(
        listed.contains(&at(r"\same")),
        "listing broke off last time"
    );

    let (old, _, _) = walk_recorded(&Listings::new(refresh_share(false)), None);
    let touched = [PathBuf::from(at(r"\same"))];
    let (_, listed, _) =
        walk_recorded(&Listings::new(refresh_share(false)), Some((&old, &touched)));
    assert!(listed.contains(&at(r"\same")), "changes were seen there");

    let one_folder = |attributes: u32| {
        let fs = FakeFs::new();
        let same = Entry {
            attributes,
            ..dir_at("same", 1_000)
        };
        fs.insert_dir(REFRESH_SHARE, vec![same]);
        fs.insert_dir(at(r"\same"), vec![file("a.txt")]);
        fs
    };
    let (old, _, _) = walk_recorded(&Listings::new(one_folder(0)), None);
    let (_, listed, _) = walk_recorded(&Listings::new(one_folder(0)), Some((&old, &[])));
    assert!(
        !listed.contains(&at(r"\same")),
        "a plain folder is taken over"
    );
    let (_, listed, _) = walk_recorded(&Listings::new(one_folder(0x400)), Some((&old, &[])));
    assert!(listed.contains(&at(r"\same")), "a reparse point");

    let recent = UNIX_EPOCH.elapsed().unwrap().as_secs() - 60;
    let near = FakeFs::new();
    near.insert_dir(REFRESH_SHARE, vec![dir_at("same", recent)]);
    near.insert_dir(at(r"\same"), vec![file("a.txt")]);
    let (old, _, _) = walk_recorded(&Listings::new(Arc::clone(&near)), None);
    let (_, listed, _) = walk_recorded(&Listings::new(near), Some((&old, &[])));
    assert!(
        listed.contains(&at(r"\same")),
        "changed just before the walk"
    );
}

#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn refresh_keeps_what_it_cannot_list() {
    let (old, _, _) = walk_recorded(&Listings::new(refresh_share(false)), None);
    let mut offline = Listings::new(refresh_share(true));
    offline.failing = vec![at(r"\parent")];
    let (new, _, progress) = walk_recorded(&offline, Some((&old, &[])));
    assert!(!Index::roots_failed(&progress));
    assert!(all_paths(&new).contains(&at(r"\parent\deep\d.txt")));

    let mut down = Listings::new(refresh_share(true));
    down.failing = vec![at("")];
    let (_, _, progress) = walk_recorded(&down, Some((&old, &[])));
    assert!(Index::roots_failed(&progress));
}

#[test]
fn partial_copies_wait_for_the_walk_to_grow() {
    let progress = BuildProgress::default();
    progress.want_partial.store(true, Ordering::Relaxed);
    let mut index = Index::default();
    let root = index.push(NO_PARENT, r"C:\", FLAG_DIR, 0, 0).unwrap();
    for i in 0..100 {
        index.push(root, &format!("f{i}"), 0, 1, 0);
    }
    let mut last = None;
    index.publish_partial(&progress, &mut last);
    assert_eq!(progress.partial.lock().as_ref().map(|p| p.len()), Some(101));
    for i in 0..10 {
        index.push(root, &format!("g{i}"), 0, 1, 0);
    }
    std::thread::sleep(Duration::from_millis(30));
    index.publish_partial(&progress, &mut last);
    assert_eq!(progress.partial.lock().as_ref().map(|p| p.len()), Some(101));
    for i in 0..20 {
        index.push(root, &format!("h{i}"), 0, 1, 0);
    }
    std::thread::sleep(Duration::from_millis(30));
    index.publish_partial(&progress, &mut last);
    assert_eq!(progress.partial.lock().as_ref().map(|p| p.len()), Some(131));
}

#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn cloud_placeholders_survive_save_refresh_and_merge() {
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    let fs = FakeFs::new();
    let then = Some(UNIX_EPOCH + Duration::from_secs(1_000));
    let cloud = |name: &str| Entry {
        attributes: RECALL_ON_DATA_ACCESS,
        ..file(name)
    };
    fs.insert_dir(
        r"C:\",
        vec![
            Entry {
                modified: then,
                ..dir("kept")
            },
            dir("listed"),
            file("plain.txt"),
        ],
    );
    fs.insert_dir(r"C:\kept", vec![cloud("a.txt"), file("b.txt")]);
    fs.insert_dir(r"C:\listed", vec![cloud("c.txt")]);
    let index = Index::build(
        fs.as_ref(),
        &[PathBuf::from(r"C:\")],
        2,
        &AtomicBool::new(false),
        &BuildProgress::default(),
        &|| {},
        false,
    );
    let cancel = AtomicBool::new(false);
    let clouds = |index: &Index, delta: Option<&Delta>| -> Vec<String> {
        let (items, unindexed) =
            collect_under(index, Path::new(r"C:\"), delta, false, &cancel).unwrap();
        assert!(unindexed.is_empty(), "a placeholder isn't a pruned folder");
        let mut out: Vec<String> = items
            .into_iter()
            .filter(|(_, entry)| entry.is_cloud_placeholder())
            .map(|(rel, _)| rel)
            .collect();
        out.sort();
        out
    };
    let none = None;
    let before = [r"kept\a.txt", r"listed\c.txt"];
    assert_eq!(clouds(&index, none), before);

    let mut bytes = Vec::new();
    index.write_to(&mut bytes).unwrap();
    let loaded = Index::read_from(&mut bytes.as_slice()).unwrap();
    assert_eq!(clouds(&loaded, none), before, "saved and loaded");

    let progress = BuildProgress::default();
    let refreshed = Index::refresh(
        fs.as_ref(),
        &loaded,
        &[],
        2,
        &cancel,
        &progress,
        &|| {},
        &BuildRules::default(),
    );
    assert_eq!(
        progress.reused.load(Ordering::Relaxed),
        1,
        "kept was taken over"
    );
    assert_eq!(clouds(&refreshed, none), before, "refreshed");

    let changes: Changes = vec![
        (
            PathBuf::from(r"C:\kept\a.txt"),
            Some(Seen::of(&file("a.txt"))),
        ),
        (
            PathBuf::from(r"C:\kept\b.txt"),
            Some(Seen::of(&cloud("b.txt"))),
        ),
    ];
    let (refreshed, delta) = with_changes(refreshed, &changes);
    let after = [r"kept\b.txt", r"listed\c.txt"];
    assert_eq!(clouds(&refreshed, Some(&delta)), after, "with the changes");
    let merged = refreshed
        .merged(Some(&delta), None, &BuildRules::default(), &cancel)
        .unwrap()
        .index;
    assert_eq!(clouds(&merged, none), after, "changes merged");
}

#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn listing_goes_into_cloud_placeholder_folders() {
    const DIR: u32 = 0x10;
    const REPARSE: u32 = 0x400;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    let cloud_dir = DIR | REPARSE | RECALL_ON_DATA_ACCESS;
    let online_only = 0x20 | REPARSE | RECALL_ON_DATA_ACCESS;
    let listing = vec![
        listed(LISTED_ROOT, "OneDrive", cloud_dir, 0),
        listed(LISTED_ROOT, "Unfilled", DIR | REPARSE | RECALL_ON_OPEN, 0),
        listed(0, "Reports", cloud_dir, 0),
        listed(0, "budget.xlsx", online_only, 4096),
        listed(2, "q3-summary.docx", online_only, 2048),
    ];
    let journal = crate::journal::FakeJournal::new(1);
    journal.set_listing(r"C:\", listing);
    let fs = FakeFs::new();
    let cloud = |name: &str, kind, attributes| Entry::new(name, kind, 0, None, attributes);
    fs.insert_dir(
        r"C:\",
        vec![
            cloud("OneDrive", EntryKind::Dir, cloud_dir),
            cloud("Unfilled", EntryKind::Dir, DIR | REPARSE | RECALL_ON_OPEN),
        ],
    );
    fs.insert_dir(
        r"C:\OneDrive",
        vec![
            cloud("Reports", EntryKind::Dir, cloud_dir),
            cloud("budget.xlsx", EntryKind::File, online_only),
        ],
    );
    fs.insert_dir(
        r"C:\OneDrive\Reports",
        vec![cloud("q3-summary.docx", EntryKind::File, online_only)],
    );
    let roots = [PathBuf::from(r"C:\")];
    let cancel = AtomicBool::new(false);
    let j = Arc::clone(&journal);
    let index = Index::build_listed(
        fs.as_ref(),
        &roots,
        2,
        &cancel,
        &BuildProgress::default(),
        &|| {},
        &BuildRules::default(),
        &move |root, sink| j.list(root, sink),
    );
    assert_eq!(
        paths(&find(&index, "q3-summary", 5, false)),
        [r"C:\OneDrive\Reports\q3-summary.docx"]
    );
    assert_eq!(
        paths(&find(&index, "budget", 5, false)),
        [r"C:\OneDrive\budget.xlsx"]
    );
    let (items, unindexed) =
        collect_under(&index, Path::new(r"C:\"), None, false, &cancel).unwrap();
    assert_eq!(unindexed, ["Unfilled"]);
    let mut clouds: Vec<String> = items
        .into_iter()
        .filter(|(_, entry)| entry.kind == EntryKind::File && entry.is_cloud_placeholder())
        .map(|(rel, _)| rel)
        .collect();
    clouds.sort();
    assert_eq!(
        clouds,
        [r"OneDrive\Reports\q3-summary.docx", r"OneDrive\budget.xlsx"]
    );

    let walked = Index::build(
        fs.as_ref(),
        &roots,
        2,
        &cancel,
        &BuildProgress::default(),
        &|| {},
        false,
    );
    assert!(find(&walked, "q3-summary", 5, false).is_empty());
    assert_eq!(
        paths(&find(&walked, "OneDrive", 5, false)),
        [r"C:\OneDrive"]
    );
}

#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn snapshots_are_skipped_wherever_they_appear() {
    let fs = FakeFs::new();
    let snapshots = [
        "GMT+08-2026.10.13-08.00.02",
        "@GMT-2026.10.13-00.00.00",
        "gmt+05:30-2026.10.13-08.00.02",
        ".zfs",
        ".snapshots",
        "#Snapshot",
    ];
    let lookalikes = ["GMT+0", "GMT-2026", "gmt+08-2026.10.13", "snapshot"];
    fs.insert_dir(
        r"\\nas\share",
        snapshots
            .iter()
            .chain(&lookalikes)
            .map(|name| dir(name))
            .collect(),
    );
    for name in snapshots.iter().chain(&lookalikes) {
        fs.insert_dir(format!(r"\\nas\share\{name}"), vec![file("plan.xlsx")]);
    }
    let index = Index::build(
        fs.as_ref(),
        &[PathBuf::from(r"\\nas\share")],
        4,
        &AtomicBool::new(false),
        &BuildProgress::default(),
        &|| {},
        false,
    );
    let walked: Vec<String> = all_paths(&index)
        .into_iter()
        .filter_map(|p| p.strip_suffix(r"\plan.xlsx").map(str::to_owned))
        .collect();
    let mut expected: Vec<String> = lookalikes
        .iter()
        .map(|name| format!(r"\\nas\share\{name}"))
        .collect();
    expected.sort();
    assert_eq!(walked, expected);
    for name in snapshots {
        assert!(is_skipped_dir(&name.to_lowercase()), "{name}");
    }
}

#[test]
#[cfg_attr(not(windows), ignore = "UNC paths")]
fn previous_versions_are_told_by_their_gmt_folder() {
    use crate::index::in_previous_version;
    use std::path::Path;
    assert!(in_previous_version(Path::new(
        r"\\nas\share\@GMT-2026.12.01-10.00.00\docs\plan.pdf"
    )));
    assert!(in_previous_version(Path::new(
        r"\\nas\share\docs\@gmt-2026.12.01-10.00.00\plan.pdf"
    )));
    for not in [
        r"\\nas\share\docs\plan.pdf",
        r"\\nas\share\GMT+08-2026.10.13-08.00.02\plan.pdf",
        r"\\nas\share\@GMT-2026\plan.pdf",
        r"C:\notes\@GMT-plan.pdf",
    ] {
        assert!(!in_previous_version(Path::new(not)), "{not}");
    }
}

#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn stops_walking_at_the_item_limit() {
    let fs = FakeFs::new();
    let folders: Vec<Entry> = (0..20).map(|i| dir(&format!("d{i:02}"))).collect();
    fs.insert_dir(r"\\nas\big", folders);
    for i in 0..20 {
        fs.insert_dir(
            format!(r"\\nas\big\d{i:02}"),
            (0..10).map(|j| file(&format!("f{j}.txt"))).collect(),
        );
    }
    let build = |max_items| {
        Index::build_listed(
            fs.as_ref(),
            &[PathBuf::from(r"\\nas\big")],
            1,
            &AtomicBool::new(false),
            &BuildProgress::default(),
            &|| {},
            &BuildRules {
                max_items,
                ..BuildRules::default()
            },
            &|_, _| Err(io::ErrorKind::Unsupported.into()),
        )
    };
    assert_eq!(build(None).len(), 1 + 20 + 200);
    let capped = build(Some(50)).len();
    assert!((50..=50 + 10).contains(&capped), "{capped} items");
}

#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn builds_without_entering_links_or_recycle_bin() {
    let index = sample();
    let all = find(&index, "report", 50, true);
    let found = paths(&all);
    assert!(
        found.contains(&r"C:\Users\me\Documents\report.docx".to_string()),
        "{found:?}"
    );
    assert!(found.contains(&r"C:\Users\me\Pictures\report-cover.png".to_string()));
    assert!(!found.iter().any(|p| p.contains("deleted-report")));
    assert!(find(&index, "inside-link", 10, true).is_empty());
    assert_eq!(
        paths(&find(&index, "link", 10, true)),
        [r"C:\Users\me\link"]
    );
}

#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn builds_set_aside_little_more_than_they_use() {
    let fs = FakeFs::new();
    let folders: Vec<_> = (0..40).map(|i| dir(&format!("folder {i}"))).collect();
    fs.insert_dir(r"C:\", folders);
    for i in 0..40 {
        let files: Vec<_> = (0..500).map(|j| file(&format!("f{i}-{j}.txt"))).collect();
        fs.insert_dir(format!(r"C:\folder {i}"), files);
    }
    let build = |progress: &BuildProgress| {
        Index::build(
            fs.as_ref(),
            &[PathBuf::from(r"C:\")],
            2,
            &AtomicBool::new(false),
            progress,
            &|| {},
            false,
        )
    };
    let first = build(&BuildProgress::default());
    let items = first.len();
    assert_eq!(items, 1 + 40 + 40 * 500);
    let capacity = first.nodes.heap_capacity();
    assert!(
        capacity >= items && capacity <= items + items / 2 + 4096,
        "{capacity} for {items}"
    );

    let progress = BuildProgress::default();
    progress.expected.0.store(items, Ordering::Relaxed);
    progress
        .expected
        .1
        .store(first.name_bytes(), Ordering::Relaxed);
    let mut again = build(&progress);
    assert_eq!(again.len(), items);
    assert_eq!(again.nodes.heap_capacity(), items + items / 16);
    let names = first.name_bytes();
    assert_eq!(again.names.heap_capacity(), names + names / 16);

    again.shrink_to_fit();
    assert_eq!(again.nodes.heap_capacity(), items);
    assert_eq!(again.names.heap_capacity(), names);
    assert_eq!(
        paths(&find(&again, "f39-499", 10, false)),
        [r"C:\folder 39\f39-499.txt"]
    );
}

#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn skips_watch_events_outside_or_in_system_folders() {
    let roots = [PathBuf::from(r"C:\")];
    assert!(is_indexable(&roots, Path::new(r"C:\Users\me\a.txt")));
    assert!(!is_indexable(
        &roots,
        Path::new(r"C:\$Recycle.Bin\S-1\$R1.txt")
    ));
    assert!(!is_indexable(&roots, Path::new(r"D:\a.txt")));
}

#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_walk_stops_at_its_memory_budget() {
    let fs = FakeFs::new();
    let folders: Vec<_> = (0..200).map(|i| dir(&format!("folder {i}"))).collect();
    fs.insert_dir(r"C:\", folders);
    for i in 0..200 {
        let files: Vec<_> = (0..200).map(|j| file(&format!("f{i}-{j}.txt"))).collect();
        fs.insert_dir(format!(r"C:\folder {i}"), files);
    }
    let build = |budget: usize| {
        let progress = BuildProgress::default();
        progress.memory_budget.store(budget, Ordering::Relaxed);
        let index = Index::build(
            fs.as_ref(),
            &[PathBuf::from(r"C:\")],
            2,
            &AtomicBool::new(false),
            &progress,
            &|| {},
            false,
        );
        (index.len(), progress.over_budget.load(Ordering::Relaxed))
    };
    let whole = 1 + 200 + 200 * 200;
    assert_eq!(build(0), (whole, false), "no budget");
    assert_eq!(build(1 << 30), (whole, false), "within it");
    let (items, over) = build(64 * 1024);
    assert!(over, "past it");
    assert!(items < whole / 4, "stopped early: {items}");
}

#[test]
fn a_listing_stops_at_its_memory_budget_and_isnt_walked_instead() {
    const DIR: u32 = 0x10;
    let mut listing = Vec::new();
    for i in 0..200u32 {
        listing.push(listed(LISTED_ROOT, &format!("folder {i}"), DIR, 0));
    }
    for i in 0..200u32 {
        for j in 0..200 {
            listing.push(listed(i, &format!("f{i}-{j}.txt"), 0x20, 1));
        }
    }
    let journal = crate::journal::FakeJournal::new(1);
    journal.set_listing(r"C:\", listing);
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\", vec![file("walked.txt")]);
    let progress = BuildProgress::default();
    progress.memory_budget.store(64 * 1024, Ordering::Relaxed);
    let j = Arc::clone(&journal);
    let index = Index::build_listed(
        fs.as_ref(),
        &[PathBuf::from(r"C:\")],
        2,
        &AtomicBool::new(false),
        &progress,
        &|| {},
        &BuildRules::default(),
        &move |root, sink| j.list(root, sink),
    );
    assert!(progress.over_budget.load(Ordering::Relaxed));
    assert_eq!(fs.read_dir_calls(), 0, "not walked instead");
    assert!(index.len() < 1 + 200 * 201, "{}", index.len());
}

#[test]
fn a_rebuild_budget_follows_free_memory_and_the_index_it_replaces() {
    const GB: usize = 1 << 30;
    let budget = super::super::budget_from;
    assert_eq!(budget(20 * GB, 0), 10 * GB);
    assert_eq!(budget(20 * GB, 400 << 20), 3200 << 20);
    assert_eq!(budget(20 * GB, 1 << 20), 2 * GB);
    assert_eq!(budget(2 * GB, 400 << 20), GB);
    assert_eq!(budget(0, 400 << 20), 0);
}

#[test]
fn hard_disks_get_one_lane_and_one_thread_each() {
    use super::super::build::{SHARED_LANE, lane_threads, plan_lanes};
    let seeking = |disk: &str| RootDrive::Seeking(disk.into());
    let drives = [
        seeking("disk1"),
        RootDrive::Parallel,
        seeking("disk2"),
        seeking("disk1"),
    ];
    let (lanes, disks) = plan_lanes(&drives, 5);
    assert_eq!(lanes, [1, SHARED_LANE, 2, 1, SHARED_LANE]);
    assert_eq!(disks, ["disk1", "disk2"]);
    assert_eq!(plan_lanes(&[], 3), (vec![SHARED_LANE; 3], Vec::new()));
    assert_eq!(lane_threads(SHARED_LANE, 8), 8);
    assert_eq!(lane_threads(SHARED_LANE, 0), 1);
    assert_eq!(lane_threads(1, 8), 1);
    assert_eq!(lane_threads(2, 1), 1);
}

struct OneDisk {
    fs: Arc<FakeFs>,
    roots: Vec<&'static str>,
    listed: parking_lot::Mutex<Vec<String>>,
    now: std::sync::atomic::AtomicUsize,
    most: std::sync::atomic::AtomicUsize,
}

impl Fs for OneDisk {
    fn read_dir(&self, path: &Path) -> io::Result<crate::fs::DirIter> {
        let shown = path.display().to_string();
        if !self.roots.iter().any(|root| shown.starts_with(root)) {
            return self.fs.read_dir(path);
        }
        let now = self.now.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(now, Ordering::SeqCst);
        self.listed.lock().push(shown);
        std::thread::sleep(Duration::from_millis(3));
        let listed = self.fs.read_dir(path);
        self.now.fetch_sub(1, Ordering::SeqCst);
        listed
    }
    fn stat(&self, path: &Path) -> io::Result<Entry> {
        self.fs.stat(path)
    }
    fn watch(&self, path: &Path, on_event: crate::fs::WatchCallback) -> io::Result<Box<dyn Send>> {
        self.fs.watch(path, on_event)
    }
    fn read(&self, path: &Path, max_len: u64) -> io::Result<Vec<u8>> {
        self.fs.read(path, max_len)
    }
    fn read_head(&self, path: &Path, len: u64) -> io::Result<Vec<u8>> {
        self.fs.read_head(path, len)
    }
}

#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_hard_disk_is_walked_one_folder_at_a_time_depth_first() {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\", vec![dir("ssd"), file("c.txt")]);
    fs.insert_dir(r"C:\ssd", vec![file("s.txt")]);
    fs.insert_dir(r"D:\", vec![dir("x"), dir("y"), file("d.txt")]);
    fs.insert_dir(r"D:\x", vec![dir("x1"), dir("x2")]);
    fs.insert_dir(r"D:\x\x1", vec![file("x1.txt")]);
    fs.insert_dir(r"D:\x\x2", vec![file("x2.txt")]);
    fs.insert_dir(r"D:\y", vec![file("y.txt")]);
    fs.insert_dir(r"E:\", vec![dir("z")]);
    fs.insert_dir(r"E:\z", vec![file("z.txt")]);
    fs.insert_dir(r"F:\", vec![dir("w")]);
    fs.insert_dir(r"F:\w", vec![file("w.txt")]);
    let roots: Vec<PathBuf> = [r"C:\", r"D:\", r"E:\", r"F:\"]
        .into_iter()
        .map(PathBuf::from)
        .collect();
    let disk = OneDisk {
        fs: Arc::clone(&fs),
        roots: vec![r"D:\", r"E:\"],
        listed: parking_lot::Mutex::new(Vec::new()),
        now: std::sync::atomic::AtomicUsize::new(0),
        most: std::sync::atomic::AtomicUsize::new(0),
    };
    let drives = [
        RootDrive::Parallel,
        RootDrive::Seeking("disk1".into()),
        RootDrive::Seeking("disk1".into()),
        RootDrive::Seeking("disk2".into()),
    ];
    let build = |drives: &[RootDrive]| {
        Index::build_on_drives(
            &disk,
            &roots,
            drives,
            4,
            &AtomicBool::new(false),
            &BuildProgress::default(),
            &|| {},
            &BuildRules::default(),
            &|_, _| Err(io::ErrorKind::Unsupported.into()),
            None,
        )
    };
    let on_drives = build(&drives);
    assert_eq!(
        *disk.listed.lock(),
        [
            r"D:\", r"D:\x", r"D:\x\x1", r"D:\x\x2", r"D:\y", r"E:\", r"E:\z",
        ]
    );
    assert_eq!(
        disk.most.load(Ordering::SeqCst),
        1,
        "one folder of the disk at a time"
    );
    let shared = build(&[]);
    assert_eq!(all_paths(&on_drives), all_paths(&shared));
    assert_eq!(all_paths(&on_drives).len(), 19);
}
