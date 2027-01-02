// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

use super::contents::{ArchiveNode, ArchiveStamp, ArchiveTree, NodeId, numbered};
use super::{
    ArchiveError, Dest, ExtractOptions, ExtractSummary, Mark, Places, Written, cancelled, take_out,
};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub(super) struct Wanted<'a> {
    tree: &'a ArchiveTree,
    entries: Vec<(usize, NodeId, PathBuf)>,
}

impl<'a> Wanted<'a> {
    pub(super) fn new(tree: &'a ArchiveTree, items: &[NodeId]) -> Self {
        let chosen: HashSet<NodeId> = items.iter().copied().collect();
        let mut entries = Vec::new();
        for &item in &chosen {
            let mut above = std::iter::successors(tree.parent(item), |id| tree.parent(*id));
            if above.any(|id| chosen.contains(&id)) {
                continue;
            }
            let mut pending = vec![(item, PathBuf::from(tree.node(item).name))];
            while let Some((id, to)) = pending.pop() {
                for child in tree.children(id) {
                    pending.push((child, to.join(tree.node(child).name)));
                }
                if let Some(entry) = tree.entry(id) {
                    entries.push((entry, id, to));
                }
            }
        }
        entries.sort_unstable_by_key(|(entry, _, _)| *entry);
        Self { tree, entries }
    }

    fn placed(tree: &'a ArchiveTree, items: &[(NodeId, PathBuf)]) -> (Self, Vec<Twin>) {
        let mut first: HashMap<usize, PathBuf> = HashMap::new();
        let mut entries = Vec::new();
        let mut twins = Vec::new();
        for (item, to) in items {
            let mut pending = vec![(*item, to.clone())];
            while let Some((id, to)) = pending.pop() {
                let mut taken = HashSet::new();
                for child in tree.children(id) {
                    let name = own_name(&tree.node(child), &mut taken);
                    pending.push((child, to.join(name)));
                }
                let Some(entry) = tree.entry(id) else {
                    continue;
                };
                if let Some(first) = first.get(&entry) {
                    twins.push(Twin {
                        from: first.clone(),
                        to,
                        folder: tree.node(id).is_dir,
                    });
                } else {
                    first.insert(entry, to.clone());
                    entries.push((entry, id, to));
                }
            }
        }
        entries.sort_unstable_by_key(|(entry, _, _)| *entry);
        (Self { tree, entries }, twins)
    }

    pub(super) fn is_of(&self, stamp: ArchiveStamp) -> bool {
        self.tree.stamp() == stamp
    }

    pub(super) fn place(&self, index: usize) -> Option<&Path> {
        let at = self
            .entries
            .binary_search_by_key(&index, |(entry, _, _)| *entry)
            .ok()?;
        self.entries.get(at).map(|(_, _, to)| to.as_path())
    }

    pub(super) fn entries(&self) -> impl Iterator<Item = usize> + '_ {
        self.entries.iter().map(|(entry, _, _)| *entry)
    }

    pub(super) fn end(&self) -> usize {
        self.entries.last().map_or(0, |(entry, _, _)| entry + 1)
    }

    pub(super) fn count(&self) -> u64 {
        self.entries.len() as u64
    }

    #[cfg(windows)]
    pub(super) fn by_path(&self) -> std::collections::HashMap<PathBuf, &Path> {
        self.entries
            .iter()
            .map(|(_, id, to)| (PathBuf::from(self.tree.path(*id)), to.as_path()))
            .collect()
    }
}

struct Twin {
    from: PathBuf,
    to: PathBuf,
    folder: bool,
}

impl Twin {
    fn make(&self, summary: &mut ExtractSummary) -> Result<(), ArchiveError> {
        let create = |path: &Path| {
            fs::create_dir_all(path).map_err(|source| ArchiveError::Create {
                path: path.to_path_buf(),
                source,
            })
        };
        if self.folder {
            summary.dirs += 1;
            return create(&self.to);
        }
        if let Some(parent) = self.to.parent() {
            create(parent)?;
        }
        if fs::symlink_metadata(&self.to).is_ok() {
            summary.skipped_existing += 1;
            return Ok(());
        }
        fs::copy(&self.from, &self.to).map_err(|source| ArchiveError::Write {
            path: self.to.clone(),
            source,
        })?;
        summary.files += 1;
        Ok(())
    }
}

fn own_name(node: &ArchiveNode<'_>, taken: &mut HashSet<String>) -> String {
    let fold = |name: &str| {
        if cfg!(any(windows, target_os = "macos")) {
            name.to_lowercase()
        } else {
            name.to_owned()
        }
    };
    let mut name = node.name.to_owned();
    let mut n = 1;
    while !taken.insert(fold(&name)) {
        n += 1;
        name = numbered(node.name, node.is_dir, n);
    }
    name
}

#[derive(Clone, Copy)]
pub(super) struct Placing<'a> {
    #[cfg_attr(
        not(windows),
        expect(dead_code, reason = "only tar.exe writes beside them first")
    )]
    pub(super) beside: &'a Path,
    pub(super) placed: &'a (dyn Fn(&Path) + Sync),
    pub(super) mark: &'a Mark,
}

pub fn extract_to(
    archive: &Path,
    tree: &ArchiveTree,
    items: &[(NodeId, PathBuf)],
    placed: &(dyn Fn(&Path) + Sync),
    opts: &ExtractOptions<'_>,
) -> Result<ExtractSummary, ArchiveError> {
    crate::fs::debug_assert_not_ui_thread("extract_to", archive);
    let Some(beside) = items.first().and_then(|(_, to)| to.parent()) else {
        return Ok(ExtractSummary::default());
    };
    let (wanted, twins) = Wanted::placed(tree, items);
    let mark = Mark::of(archive);
    let dest = Dest::Placed(Placing {
        beside,
        placed,
        mark: &mark,
    });
    let into = Places::new(dest, Some(&wanted));
    let mut summary = take_out(archive, tree.kind(), &into, opts)?;
    for twin in &twins {
        if summary.cancelled || cancelled(opts) {
            summary.cancelled = true;
            break;
        }
        let files = summary.files;
        twin.make(&mut summary)?;
        if summary.files > files {
            placed(&twin.to);
        }
    }
    Ok(summary)
}

pub fn copy_item(
    archive: &Path,
    tree: &ArchiveTree,
    item: NodeId,
    out: &mut (dyn Write + Send),
    opts: &ExtractOptions<'_>,
) -> Result<bool, ArchiveError> {
    crate::fs::debug_assert_not_ui_thread("copy_item", archive);
    let not_there = || ArchiveError::NotThere {
        name: tree.path(item),
    };
    if tree.node(item).is_dir {
        return Err(not_there());
    }
    let out = Mutex::new(out);
    let pour = |bytes: &[u8]| out.lock().write_all(bytes);
    let wanted = Wanted::new(tree, &[item]);
    let places = Places::new(Dest::Stream(&pour), Some(&wanted));
    let summary = take_out(archive, tree.kind(), &places, opts)?;
    if summary.files == 1 {
        Ok(true)
    } else if summary.cancelled {
        Ok(false)
    } else {
        Err(not_there())
    }
}

pub(super) fn pour_all(
    rel: &Path,
    mut reader: impl Read,
    expected: Option<u64>,
    pour: &dyn Fn(&[u8]) -> io::Result<()>,
    on_bytes: &mut dyn FnMut(u64),
    opts: &ExtractOptions<'_>,
) -> Result<Written, ArchiveError> {
    let failed = |source| ArchiveError::Read {
        path: rel.to_path_buf(),
        source,
    };
    let mut buf = vec![0u8; 64 * 1024];
    let mut poured = 0u64;
    loop {
        if cancelled(opts) {
            return Ok(Written::Cancelled);
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) if cancelled(opts) => return Ok(Written::Cancelled),
            Err(source) => return Err(failed(source)),
        };
        pour(&buf[..n]).map_err(|source| ArchiveError::Write {
            path: rel.to_path_buf(),
            source,
        })?;
        poured += n as u64;
        on_bytes(n as u64);
    }
    if expected.is_some_and(|size| poured < size) {
        return Err(failed(io::ErrorKind::UnexpectedEof.into()));
    }
    Ok(Written::Done)
}

pub fn extract_items(
    archive: &Path,
    tree: &ArchiveTree,
    items: &[NodeId],
    dest: &Path,
    opts: &ExtractOptions<'_>,
) -> Result<ExtractSummary, ArchiveError> {
    crate::fs::debug_assert_not_ui_thread("extract_items", archive);
    fs::create_dir_all(dest).map_err(|source| ArchiveError::Create {
        path: dest.to_path_buf(),
        source,
    })?;
    let wanted = Wanted::new(tree, items);
    let mark = Mark::of(archive);
    let places = Places::new(Dest::Folder(dest, &mark), Some(&wanted));
    take_out(archive, tree.kind(), &places, opts)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemStart {
    pub bytes: Vec<u8>,
    pub whole: bool,
}

pub fn read_item(
    archive: &Path,
    tree: &ArchiveTree,
    item: NodeId,
    limit: usize,
    opts: &ExtractOptions<'_>,
) -> Result<Option<ItemStart>, ArchiveError> {
    crate::fs::debug_assert_not_ui_thread("read_item", archive);
    let not_there = || ArchiveError::NotThere {
        name: tree.path(item),
    };
    if tree.node(item).is_dir {
        return Err(not_there());
    }
    let head = Head {
        limit,
        start: Mutex::new(None),
    };
    let wanted = Wanted::new(tree, &[item]);
    let summary = {
        let places = Places::new(Dest::Memory(&head), Some(&wanted));
        take_out(archive, tree.kind(), &places, opts)?
    };
    let start = head.start.into_inner();
    if summary.cancelled && start.is_none() {
        return Ok(None);
    }
    start.map(Some).ok_or_else(not_there)
}

pub(super) struct Head {
    limit: usize,
    start: Mutex<Option<ItemStart>>,
}

impl Head {
    pub(super) fn fill(
        &self,
        rel: &Path,
        mut reader: impl Read,
        expected: Option<u64>,
        on_bytes: &mut dyn FnMut(u64),
        opts: &ExtractOptions<'_>,
    ) -> Result<Written, ArchiveError> {
        let failed = |source| ArchiveError::Read {
            path: rel.to_path_buf(),
            source,
        };
        let mut start = ItemStart::default();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            if cancelled(opts) {
                return Ok(Written::Cancelled);
            }
            let room = self.limit - start.bytes.len();
            let most = buf.len().min(room.saturating_add(1));
            let n = match reader.read(&mut buf[..most]) {
                Ok(n) => n,
                Err(_) if cancelled(opts) => return Ok(Written::Cancelled),
                Err(source) => return Err(failed(source)),
            };
            if n == 0 {
                start.whole = true;
                break;
            }
            start.bytes.extend_from_slice(&buf[..n.min(room)]);
            on_bytes(n as u64);
            if n > room {
                break;
            }
        }
        if start.whole && expected.is_some_and(|size| (start.bytes.len() as u64) < size) {
            return Err(failed(io::ErrorKind::UnexpectedEof.into()));
        }
        *self.start.lock() = Some(start);
        Ok(Written::Done)
    }
}
