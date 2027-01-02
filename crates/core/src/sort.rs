// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::entry::{Entry, EntryKind};
use crate::search::SearchHit;
use crate::time::civil_from_days;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortColumn {
    #[default]
    Name,
    Modified,
    Type,
    Size,
    Created,
    Extension,
    Attributes,
    Dimensions,
    Length,
    Bitrate,
}

impl SortColumn {
    #[must_use]
    pub const fn starts_ascending(self) -> bool {
        matches!(
            self,
            Self::Name | Self::Type | Self::Extension | Self::Attributes
        )
    }

    #[must_use]
    pub const fn groups_folders(self) -> bool {
        matches!(self, Self::Name | Self::Modified | Self::Created)
    }

    #[must_use]
    pub const fn is_read(self) -> bool {
        matches!(self, Self::Dimensions | Self::Length | Self::Bitrate)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SortKey {
    pub column: SortColumn,
    pub ascending: bool,
}

pub const MAX_SORT_KEYS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SortSpec {
    pub column: SortColumn,
    pub ascending: bool,
    pub mixed: bool,
    pub always_first: bool,
    pub then: [Option<SortKey>; MAX_SORT_KEYS - 1],
    pub sections: Option<DayBuckets>,
    pub group: Option<GroupKey>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GroupKey {
    pub column: SortColumn,
    pub ascending: bool,
    pub folders_own: bool,
    pub days: DayBuckets,
}

impl GroupKey {
    #[must_use]
    pub const fn folders_join(&self) -> bool {
        !self.folders_own && self.column.groups_folders()
    }

    fn rank(&self, e: &Entry) -> GroupRank {
        match self.column {
            SortColumn::Name => GroupRank::Small(name_bucket(&e.name)),
            SortColumn::Size => GroupRank::Small(size_bucket(e.size)),
            SortColumn::Modified => GroupRank::Date(self.days.section(e.modified)),
            SortColumn::Created => GroupRank::Date(self.days.section(e.created)),
            _ => GroupRank::Small(0),
        }
    }

    fn order(
        &self,
        a: &Entry,
        b: &Entry,
        ranks: (GroupRank, GroupRank),
        types: &TypeKeys,
    ) -> Ordering {
        let ord = match self.column {
            SortColumn::Extension => a.extension().cmp(b.extension()),
            SortColumn::Attributes => a.attribute_letters().cmp(b.attribute_letters()),
            SortColumn::Name | SortColumn::Size | SortColumn::Modified | SortColumn::Created => {
                ranks.0.cmp(&ranks.1)
            }
            _ => type_cmp(a, b, types),
        };
        if self.ascending { ord } else { ord.reverse() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum GroupRank {
    Small(u8),
    Date(DateSection),
}

#[must_use]
pub fn name_bucket(name: &str) -> u8 {
    const OTHER: u8 = 27;
    let Some(first) = name.chars().next() else {
        return OTHER;
    };
    let c = match u32::from(first) {
        cp @ (0xFF10..=0xFF19 | 0xFF21..=0xFF3A | 0xFF41..=0xFF5A) => {
            char::from_u32(cp - 0xFEE0).unwrap_or(first)
        }
        _ => first,
    };
    let letter = if c.is_ascii() {
        c
    } else {
        match crate::pinyin::initial(c) {
            Some(initial) => initial,
            None => return OTHER,
        }
    };
    if letter.is_ascii_digit() {
        0
    } else if letter.is_ascii_alphabetic() {
        u8::try_from(letter.to_ascii_uppercase()).map_or(OTHER, |b| b - b'A' + 1)
    } else {
        OTHER
    }
}

#[must_use]
pub const fn size_bucket(size: u64) -> u8 {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;
    match size {
        0 => 0,
        s if s < 16 * KB => 1,
        s if s < MB => 2,
        s if s < 128 * MB => 3,
        s if s < GB => 4,
        s if s < 4 * GB => 5,
        _ => 6,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DayBuckets {
    pub day: i64,
    pub offset: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DateSection {
    Unknown,
    Year(i64),
    ThisYear,
    LastMonth,
    ThisMonth,
    LastWeek,
    ThisWeek,
    Yesterday,
    Today,
    Future,
}

impl DayBuckets {
    #[must_use]
    pub fn section(self, t: Option<std::time::SystemTime>) -> DateSection {
        let Some(t) = t else {
            return DateSection::Unknown;
        };
        let day = (unix_secs(t) + self.offset).div_euclid(86_400);
        let now = self.day;
        let week_start = now - (now + 3).rem_euclid(7);
        let (y, m, _) = civil_from_days(day);
        let (ny, nm, _) = civil_from_days(now);
        if day > now {
            DateSection::Future
        } else if day == now {
            DateSection::Today
        } else if day == now - 1 {
            DateSection::Yesterday
        } else if day >= week_start {
            DateSection::ThisWeek
        } else if day >= week_start - 7 {
            DateSection::LastWeek
        } else if (y, m) == (ny, nm) {
            DateSection::ThisMonth
        } else if y * 12 + m == ny * 12 + nm - 1 {
            DateSection::LastMonth
        } else if y == ny {
            DateSection::ThisYear
        } else {
            DateSection::Year(y)
        }
    }
}

fn unix_secs(t: std::time::SystemTime) -> i64 {
    match t.duration_since(std::time::SystemTime::UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_secs()).unwrap_or(i64::MAX),
    }
}

impl Default for SortSpec {
    fn default() -> Self {
        Self::by(SortColumn::Name, true, false)
    }
}

impl SortSpec {
    #[must_use]
    pub const fn by(column: SortColumn, ascending: bool, mixed: bool) -> Self {
        Self {
            column,
            ascending,
            mixed,
            always_first: false,
            then: [None; MAX_SORT_KEYS - 1],
            sections: None,
            group: None,
        }
    }

    #[must_use]
    pub const fn with_always_first(mut self, always_first: bool) -> Self {
        self.always_first = always_first;
        self
    }

    #[must_use]
    pub fn date_sections(&self) -> Option<DayBuckets> {
        self.sections.filter(|_| {
            self.folders_apart()
                && matches!(self.column, SortColumn::Modified | SortColumn::Created)
        })
    }

    pub fn keys(&self) -> impl Iterator<Item = SortKey> + '_ {
        std::iter::once(SortKey {
            column: self.column,
            ascending: self.ascending,
        })
        .chain(self.then.iter().flatten().copied())
    }

    #[must_use]
    pub fn key_count(&self) -> usize {
        1 + self.then.iter().flatten().count()
    }

    #[must_use]
    pub fn key_of(&self, column: SortColumn) -> Option<(usize, bool)> {
        self.keys()
            .enumerate()
            .find(|(_, k)| k.column == column)
            .map(|(ix, k)| (ix, k.ascending))
    }

    #[must_use]
    pub fn uses(&self, column: SortColumn) -> bool {
        self.keys().any(|k| k.column == column)
    }

    #[must_use]
    pub fn same_order(&self, other: &Self) -> bool {
        self.keys().eq(other.keys())
    }

    #[must_use]
    pub const fn toggled(self, column: SortColumn) -> Self {
        let ascending = if matches_column(self.column, column) {
            !self.ascending
        } else {
            column.starts_ascending()
        };
        Self::by(column, ascending, self.mixed).with_always_first(self.always_first)
    }

    #[must_use]
    pub fn shift_toggled(self, column: SortColumn) -> Self {
        let mut next = self;
        if self.column == column {
            next.ascending = !next.ascending;
            return next;
        }
        if let Some(key) = next.then.iter_mut().flatten().find(|k| k.column == column) {
            key.ascending = !key.ascending;
            return next;
        }
        let slot = next
            .then
            .iter()
            .position(Option::is_none)
            .unwrap_or(MAX_SORT_KEYS - 2);
        next.then[slot] = Some(SortKey {
            column,
            ascending: column.starts_ascending(),
        });
        next
    }

    #[must_use]
    pub const fn folders_apart(&self) -> bool {
        !self.mixed
    }

    #[must_use]
    pub const fn folders_lead(&self) -> bool {
        self.always_first || self.ascending || matches!(self.column, SortColumn::Type)
    }

    pub fn compare(&self, a: &Entry, b: &Entry) -> Ordering {
        self.compare_with(a, b, &TypeKeys::default())
    }

    pub fn compare_with(&self, a: &Entry, b: &Entry, types: &TypeKeys) -> Ordering {
        self.compare_sized(
            a,
            b,
            (a.size, b.size),
            (FromFile::default(), FromFile::default()),
            types,
        )
    }

    fn compare_sized(
        &self,
        a: &Entry,
        b: &Entry,
        sizes: (u64, u64),
        pixels: (FromFile, FromFile),
        types: &TypeKeys,
    ) -> Ordering {
        if let Some(group) = self.group {
            let ranks = (group.rank(a), group.rank(b));
            return self.compare_grouped(a, b, (sizes, pixels), ranks, types);
        }
        if let Some(days) = self.date_sections() {
            let ord = days
                .section(self.date_of(a))
                .cmp(&days.section(self.date_of(b)));
            if ord != Ordering::Equal {
                return if self.ascending { ord } else { ord.reverse() };
            }
        }
        self.compare_keys(a, b, sizes, pixels, types)
    }

    fn compare_grouped(
        &self,
        a: &Entry,
        b: &Entry,
        (sizes, pixels): ((u64, u64), (FromFile, FromFile)),
        ranks: (GroupRank, GroupRank),
        types: &TypeKeys,
    ) -> Ordering {
        let Some(group) = self.group else {
            return self.compare_keys(a, b, sizes, pixels, types);
        };
        if !group.folders_join() {
            let first = self.mixed || self.folders_lead();
            match (a.is_dir_like(), b.is_dir_like()) {
                (true, false) => {
                    return if first {
                        Ordering::Less
                    } else {
                        Ordering::Greater
                    };
                }
                (false, true) => {
                    return if first {
                        Ordering::Greater
                    } else {
                        Ordering::Less
                    };
                }
                (true, true) => return self.compare_keys(a, b, sizes, pixels, types),
                (false, false) => {}
            }
        }
        let ord = group.order(a, b, ranks, types);
        if ord != Ordering::Equal {
            return ord;
        }
        self.compare_keys(a, b, sizes, pixels, types)
    }

    fn compare_keys(
        &self,
        a: &Entry,
        b: &Entry,
        sizes: (u64, u64),
        pixels: (FromFile, FromFile),
        types: &TypeKeys,
    ) -> Ordering {
        if self.folders_apart() {
            let lead = self.folders_lead();
            match (a.is_dir_like(), b.is_dir_like()) {
                (true, false) => {
                    return if lead {
                        Ordering::Less
                    } else {
                        Ordering::Greater
                    };
                }
                (false, true) => {
                    return if lead {
                        Ordering::Greater
                    } else {
                        Ordering::Less
                    };
                }
                _ => {}
            }
        }
        let ord = directed_cmp(self.column, self.ascending, a, b, (sizes, pixels), types);
        if ord != Ordering::Equal {
            return ord;
        }
        for key in self.then.iter().flatten() {
            let ord = directed_cmp(key.column, key.ascending, a, b, (sizes, pixels), types);
            if ord != Ordering::Equal {
                return ord;
            }
        }
        let ord = name_cmp(a, b);
        if self.ascending { ord } else { ord.reverse() }
    }

    const fn date_of(&self, e: &Entry) -> Option<std::time::SystemTime> {
        if matches!(self.column, SortColumn::Created) {
            e.created
        } else {
            e.modified
        }
    }

    pub fn sort(&self, entries: &mut [Entry]) {
        let types = TypeKeys::for_entries(self, &*entries);
        if matches_column(self.column, SortColumn::Name) {
            crate::collate::prepare(entries);
        }
        if let Some(group) = self.group {
            let ranks: Vec<GroupRank> = entries.iter().map(|e| group.rank(e)).collect();
            let mut from: Vec<usize> = (0..entries.len()).collect();
            from.sort_unstable_by(|&i, &j| {
                let (a, b) = (&entries[i], &entries[j]);
                self.compare_grouped(
                    a,
                    b,
                    ((a.size, b.size), (FromFile::default(), FromFile::default())),
                    (ranks[i], ranks[j]),
                    &types,
                )
            });
            permute(entries, from);
            return;
        }
        if let Some(days) = self.date_sections() {
            let rest = Self {
                sections: None,
                ..*self
            };
            entries.sort_unstable_by(|a, b| rest.compare_with(a, b, &types));
            let split = entries
                .iter()
                .position(|e| e.is_dir_like() != entries[0].is_dir_like())
                .unwrap_or(entries.len());
            let sections: Vec<DateSection> = entries
                .iter()
                .map(|e| days.section(self.date_of(e)))
                .collect();
            let first = |a: DateSection, b: DateSection| {
                if self.ascending { a <= b } else { a >= b }
            };
            let (mut i, mut j) = (0, split);
            let mut from = Vec::with_capacity(entries.len());
            while i < split || j < entries.len() {
                if j == entries.len() || (i < split && first(sections[i], sections[j])) {
                    from.push(i);
                    i += 1;
                } else {
                    from.push(j);
                    j += 1;
                }
            }
            permute(entries, from);
            return;
        }
        entries.sort_unstable_by(|a, b| self.compare_with(a, b, &types));
    }

    #[must_use]
    pub fn merged(
        &self,
        sorted: Arc<Vec<Entry>>,
        mut fresh: Vec<Entry>,
        room: usize,
    ) -> Vec<Entry> {
        self.sort(&mut fresh);
        if sorted.is_empty() {
            fresh.reserve(room);
            return fresh;
        }
        let types = TypeKeys::for_entries(self, sorted.iter().chain(&fresh));
        let mut out = Vec::with_capacity(sorted.len() + fresh.len() + room);
        let before = |a: &Entry, b: &Entry| self.compare_with(a, b, &types) == Ordering::Less;
        match Arc::try_unwrap(sorted) {
            Ok(old) => merge_into(&mut out, old.into_iter(), fresh, before),
            Err(shared) => merge_into(&mut out, shared.iter().cloned(), fresh, before),
        }
        out
    }

    #[must_use]
    pub fn sorted_with_dir_sizes(
        &self,
        entries: &[Entry],
        dir_sizes: &HashMap<Arc<str>, u64>,
    ) -> Vec<Entry> {
        self.sorted_with_extras(entries, Some(dir_sizes), None, None, None)
    }

    #[must_use]
    pub fn sorted_with_extras(
        &self,
        entries: &[Entry],
        dir_sizes: Option<&HashMap<Arc<str>, u64>>,
        pixels: Option<&HashMap<Arc<str>, u64>>,
        lengths: Option<&HashMap<Arc<str>, u64>>,
        bitrates: Option<&HashMap<Arc<str>, u64>>,
    ) -> Vec<Entry> {
        let by_size = dir_sizes.filter(|_| self.uses(SortColumn::Size));
        let by_pixels = pixels.filter(|_| self.uses(SortColumn::Dimensions));
        let by_length = lengths.filter(|_| self.uses(SortColumn::Length));
        let by_bitrate = bitrates.filter(|_| self.uses(SortColumn::Bitrate));
        if by_size.is_none() && by_pixels.is_none() && by_length.is_none() && by_bitrate.is_none() {
            let mut v = entries.to_vec();
            self.sort(&mut v);
            return v;
        }
        let mut keyed: Vec<((u64, FromFile), &Entry)> = entries
            .iter()
            .map(|e| {
                let size = match by_size {
                    Some(sizes) if e.is_dir_like() => sizes.get(&e.name).copied().unwrap_or(0),
                    _ => e.size,
                };
                let read = FromFile {
                    pixels: by_pixels.map_or(0, |p| p.get(&e.name).copied().unwrap_or(0)),
                    millis: by_length.map_or(0, |l| l.get(&e.name).copied().unwrap_or(0)),
                    bits: by_bitrate.map_or(0, |b| b.get(&e.name).copied().unwrap_or(0)),
                };
                ((size, read), e)
            })
            .collect();
        let types = TypeKeys::for_entries(self, entries);
        if let Some(group) = self.group {
            let mut ranked: Vec<(GroupRank, (u64, FromFile), &Entry)> = keyed
                .into_iter()
                .map(|(values, e)| (group.rank(e), values, e))
                .collect();
            ranked.sort_unstable_by(|a, b| {
                self.compare_grouped(
                    a.2,
                    b.2,
                    ((a.1.0, b.1.0), (a.1.1, b.1.1)),
                    (a.0, b.0),
                    &types,
                )
            });
            return ranked.into_iter().map(|(_, _, e)| e.clone()).collect();
        }
        keyed.sort_unstable_by(|a, b| {
            if cfg!(target_os = "macos") && self.column == SortColumn::Size && self.mixed {
                let missing =
                    |e: &Entry| e.is_dir_like() && by_size.is_none_or(|m| !m.contains_key(&e.name));
                let order = missing(a.1).cmp(&missing(b.1));
                if order != Ordering::Equal {
                    return order;
                }
            }
            self.compare_sized(a.1, b.1, (a.0.0, b.0.0), (a.0.1, b.0.1), &types)
        });
        keyed.into_iter().map(|(_, e)| e.clone()).collect()
    }
}

fn merge_into(
    out: &mut Vec<Entry>,
    old: impl Iterator<Item = Entry>,
    fresh: Vec<Entry>,
    before: impl Fn(&Entry, &Entry) -> bool,
) {
    let mut old = old.peekable();
    let mut fresh = fresh.into_iter().peekable();
    while let (Some(a), Some(b)) = (old.peek(), fresh.peek()) {
        let fresh_first = before(b, a);
        out.extend(if fresh_first {
            fresh.next()
        } else {
            old.next()
        });
    }
    out.extend(old);
    out.extend(fresh);
}

fn permute(entries: &mut [Entry], mut from: Vec<usize>) {
    for start in 0..from.len() {
        let mut at = start;
        while from[at] != start {
            let next = from[at];
            entries.swap(at, next);
            from[at] = at;
            at = next;
        }
        from[at] = at;
    }
}

const fn matches_column(a: SortColumn, b: SortColumn) -> bool {
    a as u8 == b as u8
}

#[derive(Clone, Copy, Debug, Default)]
struct FromFile {
    pixels: u64,
    millis: u64,
    bits: u64,
}

fn directed_cmp(
    column: SortColumn,
    ascending: bool,
    a: &Entry,
    b: &Entry,
    values: ((u64, u64), (FromFile, FromFile)),
    types: &TypeKeys,
) -> Ordering {
    let (read_a, read_b) = values.1;
    let blanks = match column {
        SortColumn::Length => Some((read_a.millis == 0, read_b.millis == 0)),
        SortColumn::Bitrate => Some((read_a.bits == 0, read_b.bits == 0)),
        _ => None,
    };
    if let Some((blank_a, blank_b)) = blanks
        && blank_a != blank_b
    {
        return if blank_a {
            Ordering::Greater
        } else {
            Ordering::Less
        };
    }
    let ord = column_cmp(column, a, b, values, types);
    if ascending { ord } else { ord.reverse() }
}

fn column_cmp(
    column: SortColumn,
    a: &Entry,
    b: &Entry,
    ((size_a, size_b), (read_a, read_b)): ((u64, u64), (FromFile, FromFile)),
    types: &TypeKeys,
) -> Ordering {
    match column {
        SortColumn::Name => name_cmp(a, b),
        SortColumn::Modified => a.modified.cmp(&b.modified),
        SortColumn::Type => type_cmp(a, b, types),
        SortColumn::Extension => a.extension().cmp(b.extension()),
        SortColumn::Size => size_a.cmp(&size_b),
        SortColumn::Created => a.created.cmp(&b.created),
        SortColumn::Attributes => (a.mode & 0o7777)
            .cmp(&(b.mode & 0o7777))
            .then_with(|| a.attributes_shown().cmp(b.attributes_shown())),
        SortColumn::Dimensions => read_a.pixels.cmp(&read_b.pixels),
        SortColumn::Length => read_a.millis.cmp(&read_b.millis),
        SortColumn::Bitrate => read_a.bits.cmp(&read_b.bits),
    }
}

#[derive(Default)]
pub struct TypeKeys {
    keys: HashMap<String, TypeKey>,
}

struct TypeKey {
    text: Arc<str>,
    collation: Option<Arc<[u8]>>,
}

impl TypeKey {
    fn of(e: &Entry) -> Self {
        let text = type_text(e);
        let collation = crate::collate::available().then(|| crate::collate::key(&text));
        Self { text, collation }
    }
}

fn type_id(e: &Entry) -> &str {
    match e.kind {
        EntryKind::Dir => "<dir>",
        EntryKind::Link { is_dir: true } => "<link>",
        _ if crate::filetype::is_go_module_file(&e.name) => e.name.as_ref(),
        _ => e.extension(),
    }
}

fn type_text(e: &Entry) -> Arc<str> {
    crate::format::type_label(e).to_lowercase().into()
}

impl TypeKeys {
    pub fn for_entries<'a>(spec: &SortSpec, entries: impl IntoIterator<Item = &'a Entry>) -> Self {
        let mut keys = HashMap::new();
        let grouped_by_type = spec
            .group
            .is_some_and(|g| g.column == SortColumn::Type || g.column.is_read());
        if spec.uses(SortColumn::Type) || grouped_by_type {
            for e in entries {
                let id = type_id(e);
                if !keys.contains_key(id) {
                    keys.insert(id.to_owned(), TypeKey::of(e));
                }
            }
        }
        Self { keys }
    }

    fn key<'a>(&'a self, e: &Entry, own: &'a mut Option<TypeKey>) -> &'a TypeKey {
        if let Some(known) = self.keys.get(type_id(e)) {
            known
        } else {
            own.insert(TypeKey::of(e))
        }
    }

    fn cmp(&self, a: &Entry, b: &Entry) -> Ordering {
        let (mut own_a, mut own_b) = (None, None);
        let a = self.key(a, &mut own_a);
        let b = self.key(b, &mut own_b);
        match (&a.collation, &b.collation) {
            (Some(x), Some(y)) => x.cmp(y).then_with(|| natural_cmp(&a.text, &b.text)),
            _ => natural_cmp(&a.text, &b.text),
        }
    }
}

fn type_cmp(a: &Entry, b: &Entry, types: &TypeKeys) -> Ordering {
    if type_id(a) == type_id(b) {
        return Ordering::Equal;
    }
    types.cmp(a, b)
}

pub fn name_cmp(a: &Entry, b: &Entry) -> Ordering {
    let ord = if crate::collate::available() {
        a.collation().cmp(b.collation())
    } else {
        natural_cmp(&a.shown_key(), &b.shown_key())
    };
    ord.then_with(|| a.name.cmp(&b.name))
}

pub fn text_cmp(a: &str, b: &str) -> Ordering {
    let ord = if crate::collate::available() {
        crate::collate::key(a).cmp(&crate::collate::key(b))
    } else {
        natural_cmp(&a.to_lowercase(), &b.to_lowercase())
    };
    ord.then_with(|| a.cmp(b))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameKey(KeyOrder);

#[derive(Clone, Debug, PartialEq, Eq)]
enum KeyOrder {
    Collated(Arc<[u8]>),
    Natural(String),
}

impl NameKey {
    #[must_use]
    pub fn new(name: &str) -> Self {
        Self(if crate::collate::available() {
            KeyOrder::Collated(crate::collate::key(name))
        } else {
            KeyOrder::Natural(name.to_lowercase())
        })
    }

    pub fn of_each<T: Sync>(items: &[T], name: impl Fn(&T) -> &str + Sync) -> Vec<Self> {
        crate::collate::for_each(items, |item| Self::new(name(item)))
    }
}

impl Ord for NameKey {
    fn cmp(&self, other: &Self) -> Ordering {
        match (&self.0, &other.0) {
            (KeyOrder::Collated(a), KeyOrder::Collated(b)) => a.cmp(b),
            (KeyOrder::Natural(a), KeyOrder::Natural(b)) => natural_cmp(a, b),
            (KeyOrder::Collated(_), KeyOrder::Natural(_)) => Ordering::Less,
            (KeyOrder::Natural(_), KeyOrder::Collated(_)) => Ordering::Greater,
        }
    }
}

impl PartialOrd for NameKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < ab.len() && j < bb.len() {
        let (ca, cb) = (ab[i], bb[j]);
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let si = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            let sj = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let na = trim_zeros(&ab[si..i]);
            let nb = trim_zeros(&bb[sj..j]);
            let ord = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
            if ord != Ordering::Equal {
                return ord;
            }
            let ord = (i - si).cmp(&(j - sj));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            if ca != cb {
                return char_rank(ca).cmp(&char_rank(cb));
            }
            i += 1;
            j += 1;
        }
    }
    (ab.len() - i).cmp(&(bb.len() - j))
}

const fn char_rank(c: u8) -> (u8, u8) {
    let group = if c.is_ascii_digit() {
        1
    } else if c.is_ascii() && !c.is_ascii_alphabetic() {
        0
    } else {
        2
    };
    (group, c)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SearchColumn {
    Name,
    Location,
    Type,
    Modified,
    Size,
}

impl SearchColumn {
    #[must_use]
    pub const fn starts_ascending(self) -> bool {
        matches!(self, Self::Name | Self::Location | Self::Type)
    }

    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Location => "location",
            Self::Type => "type",
            Self::Modified => "modified",
            Self::Size => "size",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchSort {
    pub column: SearchColumn,
    pub ascending: bool,
}

impl SearchSort {
    #[must_use]
    pub const fn new(column: SearchColumn) -> Self {
        Self {
            column,
            ascending: column.starts_ascending(),
        }
    }

    #[must_use]
    pub const fn flipped(self) -> Self {
        Self {
            column: self.column,
            ascending: !self.ascending,
        }
    }

    #[must_use]
    pub fn after_click(current: Option<Self>, column: SearchColumn) -> Option<Self> {
        match current {
            Some(sort) if sort.column == column => {
                (sort.ascending == column.starts_ascending()).then(|| sort.flipped())
            }
            _ => Some(Self::new(column)),
        }
    }
}

fn hit_location(hit: &SearchHit) -> String {
    hit.rel
        .rsplit_once(['\\', '/'])
        .map_or_else(String::new, |(parent, _)| parent.to_lowercase())
}

#[must_use]
pub fn sort_search_hits(hits: &[Arc<SearchHit>], sort: SearchSort) -> Vec<Arc<SearchHit>> {
    let directed = |ord: Ordering| if sort.ascending { ord } else { ord.reverse() };
    let mut out = hits.to_vec();
    match sort.column {
        SearchColumn::Name => out.sort_by(|a, b| directed(name_cmp(&a.entry, &b.entry))),
        SearchColumn::Modified => {
            out.sort_by(|a, b| directed(a.entry.modified.cmp(&b.entry.modified)));
        }
        SearchColumn::Size => out.sort_by(|a, b| directed(a.entry.size.cmp(&b.entry.size))),
        SearchColumn::Type => {
            let spec = SortSpec::by(SortColumn::Type, sort.ascending, true);
            let types = TypeKeys::for_entries(&spec, hits.iter().map(|h| &h.entry));
            out.sort_by(|a, b| directed(types.cmp(&a.entry, &b.entry)));
        }
        SearchColumn::Location => {
            let mut keyed: Vec<(String, Arc<SearchHit>)> = out
                .into_iter()
                .map(|hit| (hit_location(&hit), hit))
                .collect();
            keyed.sort_by(|a, b| directed(natural_cmp(&a.0, &b.0)));
            out = keyed.into_iter().map(|(_, hit)| hit).collect();
        }
    }
    out
}

fn trim_zeros(s: &[u8]) -> &[u8] {
    let n = s.iter().take_while(|&&c| c == b'0').count();
    &s[n..]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::EntryKind;
    use crate::time::days_from_civil;

    #[test]
    fn natural_order() {
        let mut v = vec!["file10", "file2", "file1", "file02", "a", "b1c", "b01c"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            v,
            ["a", "b1c", "b01c", "file1", "file2", "file02", "file10"]
        );
    }

    #[test]
    fn symbols_go_before_digits() {
        let mut v = vec![
            "01 folder two",
            "_folder one",
            "alpha",
            "(draft)",
            "1a",
            "z",
        ];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            v,
            [
                "(draft)",
                "_folder one",
                "1a",
                "01 folder two",
                "alpha",
                "z"
            ]
        );
        assert_eq!(natural_cmp("_text.txt", "01 text.txt"), Ordering::Less);
        assert_eq!(natural_cmp("a_b", "a1"), Ordering::Less);
    }

    #[test]
    fn natural_handles_cjk() {
        assert_eq!(natural_cmp("中文2", "中文10"), Ordering::Less);
        assert_eq!(natural_cmp("中", "中文"), Ordering::Less);
        assert_eq!(natural_cmp("報告", "報表"), "報告".cmp("報表"));
        assert_eq!(natural_cmp("照片_1", "專案_1"), "照片".cmp("專案"));
        assert_eq!(natural_cmp("a報", "a1"), Ordering::Greater);
    }

    #[test]
    fn natural_is_total_order_on_random_strings() {
        const ALPHABET: &[&str] = &[
            "a", "b", "0", "1", "9", "報", "表", "告", "照", "專", "é", "🙂", "_", ".",
        ];
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let words: Vec<String> = (0..400)
            .map(|_| {
                let len = (next() % 6) as usize;
                (0..len)
                    .map(|_| ALPHABET[(next() % ALPHABET.len() as u64) as usize])
                    .collect()
            })
            .collect();
        for a in &words {
            assert_eq!(natural_cmp(a, a), Ordering::Equal);
            for b in &words {
                assert_eq!(
                    natural_cmp(a, b),
                    natural_cmp(b, a).reverse(),
                    "{a:?} {b:?}"
                );
            }
        }
        let mut sorted = words;
        sorted.sort_by(|a, b| natural_cmp(a, b));
        for w in sorted.windows(3) {
            assert_ne!(natural_cmp(&w[0], &w[2]), Ordering::Greater);
        }
    }

    #[test]
    fn folders_lead_by_mode_and_direction() {
        let d = Entry::new("zzz", EntryKind::Dir, 0, None, 0);
        let f = Entry::new("aaa", EntryKind::File, 5, None, 0);
        for column in [
            SortColumn::Name,
            SortColumn::Modified,
            SortColumn::Size,
            SortColumn::Created,
            SortColumn::Extension,
            SortColumn::Attributes,
        ] {
            let up = SortSpec::by(column, true, false);
            assert_eq!(up.compare(&d, &f), Ordering::Less, "{column:?} ascending");
            assert_eq!(up.compare(&f, &d), Ordering::Greater);
            let down = SortSpec::by(column, false, false);
            assert_eq!(
                down.compare(&d, &f),
                Ordering::Greater,
                "{column:?} descending"
            );
            assert_eq!(down.compare(&f, &d), Ordering::Less);
            for ascending in [true, false] {
                let spec = SortSpec::by(column, ascending, false).with_always_first(true);
                assert_eq!(
                    spec.compare(&d, &f),
                    Ordering::Less,
                    "{column:?} always first, ascending {ascending}"
                );
                assert_eq!(spec.compare(&f, &d), Ordering::Greater);
            }
        }
        let by_type = SortSpec::by(SortColumn::Type, false, false);
        assert!(by_type.folders_lead());
        assert_eq!(by_type.compare(&d, &f), Ordering::Less);
        for always_first in [false, true] {
            let mixed_up =
                SortSpec::by(SortColumn::Name, true, true).with_always_first(always_first);
            assert_eq!(mixed_up.compare(&d, &f), Ordering::Greater);
            let mixed_down =
                SortSpec::by(SortColumn::Name, false, true).with_always_first(always_first);
            assert_eq!(mixed_down.compare(&d, &f), Ordering::Less);
        }
    }

    #[test]
    fn dates_keep_folders_apart() {
        use std::time::{Duration, UNIX_EPOCH};
        let at = |name: &str, kind: EntryKind, secs: u64| {
            Entry::new(
                name,
                kind,
                1,
                Some(UNIX_EPOCH + Duration::from_secs(secs)),
                0,
            )
            .with_created(Some(UNIX_EPOCH + Duration::from_secs(secs)))
        };
        let mut v = vec![
            at("old.txt", EntryKind::File, 10),
            at("mid-dir", EntryKind::Dir, 20),
            at("new.txt", EntryKind::File, 30),
            at("old-dir", EntryKind::Dir, 5),
        ];
        for column in [SortColumn::Modified, SortColumn::Created] {
            let down = SortSpec::by(column, false, false);
            down.sort(&mut v);
            assert_eq!(names(&v), ["new.txt", "old.txt", "mid-dir", "old-dir"]);
            down.with_always_first(true).sort(&mut v);
            assert_eq!(names(&v), ["mid-dir", "old-dir", "new.txt", "old.txt"]);
            let up = SortSpec::by(column, true, false);
            up.sort(&mut v);
            assert_eq!(names(&v), ["old-dir", "mid-dir", "old.txt", "new.txt"]);
            up.with_always_first(true).sort(&mut v);
            assert_eq!(names(&v), ["old-dir", "mid-dir", "old.txt", "new.txt"]);
            SortSpec::by(column, false, true).sort(&mut v);
            assert_eq!(names(&v), ["new.txt", "mid-dir", "old.txt", "old-dir"]);
        }
    }

    #[test]
    fn folder_placement_follows_the_primary_key() {
        let d = Entry::new("d", EntryKind::Dir, 0, None, 0);
        let f = Entry::new("f", EntryKind::File, 1, None, 0);
        let down_second =
            SortSpec::by(SortColumn::Name, true, false).shift_toggled(SortColumn::Modified);
        assert!(down_second.folders_lead());
        assert_eq!(down_second.compare(&d, &f), Ordering::Less);
        let down_first =
            SortSpec::by(SortColumn::Modified, false, false).shift_toggled(SortColumn::Name);
        assert!(!down_first.folders_lead());
        assert_eq!(down_first.compare(&d, &f), Ordering::Greater);
        assert!(down_first.with_always_first(true).folders_lead());
        assert_eq!(
            down_first.with_always_first(true).compare(&d, &f),
            Ordering::Less
        );
        assert!(SortSpec::by(SortColumn::Type, false, false).folders_lead());
        assert!(
            SortSpec::by(SortColumn::Name, true, false)
                .with_always_first(true)
                .toggled(SortColumn::Size)
                .always_first
        );
        let mixed = SortSpec::by(SortColumn::Name, false, true);
        assert_eq!(mixed.compare(&d, &f), Ordering::Greater);
        assert!(!SortSpec::by(SortColumn::Name, true, true).folders_apart());
    }

    #[test]
    fn sorts_by_creation_time_newest_first_by_default() {
        use std::time::{Duration, UNIX_EPOCH};
        let at = |name: &str, secs: u64| {
            Entry::new(name, EntryKind::File, 1, None, 0)
                .with_created(Some(UNIX_EPOCH + Duration::from_secs(secs)))
        };
        let mut v = vec![at("old", 10), at("new", 30), at("mid", 20)];
        let spec = SortSpec::default().toggled(SortColumn::Created);
        assert!(!spec.ascending, "date defaults to newest first");
        spec.sort(&mut v);
        let names: Vec<&str> = v.iter().map(|e| &*e.name).collect();
        assert_eq!(names, ["new", "mid", "old"]);
    }

    #[test]
    fn civil_dates_round_trip() {
        for (y, m, d) in [(1970, 1, 1), (2000, 2, 29), (2026, 11, 10), (2026, 12, 31)] {
            assert_eq!(civil_from_days(days_from_civil(y, m, d)), (y, m, d));
        }
        assert_eq!(days_from_civil(1970, 1, 1), 0);
    }

    #[test]
    fn date_sections_run_in_time_order() {
        use std::time::{Duration, UNIX_EPOCH};
        let days = DayBuckets {
            day: days_from_civil(2026, 11, 10),
            offset: 8 * 3600,
        };
        let day = |n: i64| {
            let secs = n * 86_400 - days.offset + 12 * 3600;
            Some(UNIX_EPOCH + Duration::from_secs(u64::try_from(secs).unwrap()))
        };
        let mut last = DateSection::Unknown;
        for n in days.day - 800..=days.day + 2 {
            let section = days.section(day(n));
            assert!(section >= last, "day {n}: {section:?} after {last:?}");
            last = section;
        }
        assert_eq!(days.section(day(days.day)), DateSection::Today);
        assert_eq!(days.section(day(days.day - 3)), DateSection::LastWeek);
        assert_eq!(days.section(None), DateSection::Unknown);
    }

    #[test]
    fn date_sections_take_the_folders_in() {
        use std::time::{Duration, UNIX_EPOCH};
        let days = DayBuckets {
            day: days_from_civil(2026, 11, 10),
            offset: 0,
        };
        let at = |name: &str, kind, ago: u64| {
            let today = u64::try_from(days.day).unwrap() * 86_400 + 12 * 3600;
            Entry::new(
                name,
                kind,
                1,
                Some(UNIX_EPOCH + Duration::from_secs(today - ago * 86_400)),
                0,
            )
        };
        let entries = vec![
            at("old-dir", EntryKind::Dir, 400),
            at("new.txt", EntryKind::File, 0),
            at("old.txt", EntryKind::File, 401),
            at("new-dir", EntryKind::Dir, 0),
        ];
        let order = |spec: SortSpec| {
            let mut v = entries.clone();
            spec.sort(&mut v);
            v.iter().map(|e| e.name.to_string()).collect::<Vec<_>>()
        };
        let newest = SortSpec::by(SortColumn::Modified, false, false);
        let grouped = SortSpec {
            sections: Some(days),
            ..newest
        };
        assert_eq!(order(newest), ["new.txt", "old.txt", "new-dir", "old-dir"]);
        assert_eq!(order(grouped), ["new.txt", "new-dir", "old.txt", "old-dir"]);
        let oldest = SortSpec {
            ascending: true,
            ..grouped
        };
        assert_eq!(order(oldest), ["old-dir", "old.txt", "new-dir", "new.txt"]);
        let first = grouped.with_always_first(true);
        assert_eq!(
            order(newest.with_always_first(true)),
            ["new-dir", "old-dir", "new.txt", "old.txt"]
        );
        assert_eq!(order(first), ["new-dir", "new.txt", "old-dir", "old.txt"]);
        assert_eq!(
            order(SortSpec {
                ascending: true,
                ..first
            }),
            ["old-dir", "old.txt", "new-dir", "new.txt"]
        );
        for always_first in [false, true] {
            let mixed = SortSpec {
                mixed: true,
                ..grouped.with_always_first(always_first)
            };
            assert!(mixed.date_sections().is_none());
            assert_eq!(order(mixed)[2..], ["old-dir", "old.txt"]);
        }
        let many: Vec<Entry> = (0..500u64)
            .map(|i| {
                let kind = if i % 3 == 0 {
                    EntryKind::Dir
                } else {
                    EntryKind::File
                };
                at(&format!("n{}", i % 17), kind, i * 7 % 900)
            })
            .collect();
        for (ascending, always_first) in
            [(true, false), (false, false), (true, true), (false, true)]
        {
            let spec = SortSpec {
                ascending,
                always_first,
                ..grouped
            };
            let mut merged = many.clone();
            spec.sort(&mut merged);
            let mut compared = many.clone();
            compared.sort_by(|a, b| spec.compare(a, b));
            let names = |v: &[Entry]| {
                v.iter()
                    .map(|e| (e.name.to_string(), e.modified))
                    .collect::<Vec<_>>()
            };
            assert_eq!(names(&merged), names(&compared));
        }
        for spec in [
            SortSpec {
                sections: Some(days),
                ..SortSpec::default()
            },
            SortSpec {
                mixed: true,
                ..grouped
            },
        ] {
            assert!(spec.date_sections().is_none());
        }
    }

    #[test]
    #[expect(clippy::too_many_lines, reason = "one table of cases")]
    fn groups_by_another_column() {
        use std::time::{Duration, UNIX_EPOCH};
        let days = DayBuckets {
            day: days_from_civil(2026, 11, 10),
            offset: 0,
        };
        let at = |name: &str, kind, size: u64, ago: u64| {
            let today = u64::try_from(days.day).unwrap() * 86_400 + 12 * 3600;
            Entry::new(
                name,
                kind,
                size,
                Some(UNIX_EPOCH + Duration::from_secs(today - ago * 86_400)),
                0,
            )
        };
        let entries = vec![
            at("b-big.txt", EntryKind::File, 5_000_000, 400),
            at("a-tiny.txt", EntryKind::File, 10, 0),
            at("c-tiny.txt", EntryKind::File, 20, 400),
            at("z-dir", EntryKind::Dir, 0, 0),
            at("a-big.txt", EntryKind::File, 6_000_000, 0),
            at("m-dir", EntryKind::Dir, 0, 400),
        ];
        let order = |spec: SortSpec| {
            let mut v = entries.clone();
            spec.sort(&mut v);
            v.iter().map(|e| e.name.to_string()).collect::<Vec<_>>()
        };
        let group = |column: SortColumn| GroupKey {
            column,
            ascending: column.starts_ascending(),
            folders_own: false,
            days,
        };
        let by_name = SortSpec::default();
        let sized = SortSpec {
            group: Some(group(SortColumn::Size)),
            ..by_name
        };
        assert_eq!(
            order(sized),
            [
                "m-dir",
                "z-dir",
                "a-big.txt",
                "b-big.txt",
                "a-tiny.txt",
                "c-tiny.txt"
            ]
        );
        let dated = SortSpec {
            group: Some(group(SortColumn::Modified)),
            ..by_name
        };
        assert_eq!(
            order(dated),
            [
                "z-dir",
                "a-big.txt",
                "a-tiny.txt",
                "m-dir",
                "b-big.txt",
                "c-tiny.txt"
            ]
        );
        let own = SortSpec {
            group: Some(GroupKey {
                folders_own: true,
                ..group(SortColumn::Modified)
            }),
            ..by_name
        };
        assert_eq!(
            order(own),
            [
                "m-dir",
                "z-dir",
                "a-big.txt",
                "a-tiny.txt",
                "b-big.txt",
                "c-tiny.txt"
            ]
        );
        let mixed = SortSpec {
            mixed: true,
            ..sized
        };
        assert_eq!(order(mixed)[..2], ["m-dir", "z-dir"]);
        let by_size_in_names = SortSpec {
            group: Some(group(SortColumn::Name)),
            ..SortSpec::by(SortColumn::Size, false, false)
        };
        for spec in [sized, dated, own, mixed, by_size_in_names] {
            let mut sorted = entries.clone();
            spec.sort(&mut sorted);
            let mut compared = entries.clone();
            compared.sort_by(|a, b| spec.compare(a, b));
            assert_eq!(names(&sorted), names(&compared), "{spec:?}");
            let with_sizes = spec.sorted_with_dir_sizes(&entries, &HashMap::new());
            assert_eq!(names(&with_sizes), names(&compared), "{spec:?}");
        }
    }

    #[test]
    fn name_groups_take_the_folders_in() {
        let dir = |name: &str| Entry::new(name, EntryKind::Dir, 0, None, 0);
        let file = |name: &str| Entry::new(name, EntryKind::File, 1, None, 0);
        let entries = vec![
            file("b1.txt"),
            dir("az"),
            file("a1.txt"),
            dir("ba"),
            file("a2.txt"),
            dir("aa"),
            dir("c"),
            file("7.txt"),
        ];
        let spec = |ascending, mixed, always_first, folders_own| SortSpec {
            group: Some(GroupKey {
                column: SortColumn::Name,
                ascending,
                folders_own,
                days: DayBuckets { day: 0, offset: 0 },
            }),
            ..SortSpec::by(SortColumn::Name, ascending, mixed).with_always_first(always_first)
        };
        let up_first = ["7.txt", "aa", "az", "a1.txt", "a2.txt", "ba", "b1.txt", "c"];
        let cases = [
            (
                "before files, A to Z",
                spec(true, false, false, false),
                up_first,
            ),
            (
                "always first, A to Z",
                spec(true, false, true, false),
                up_first,
            ),
            (
                "mixed, A to Z",
                spec(true, true, false, false),
                ["7.txt", "a1.txt", "a2.txt", "aa", "az", "b1.txt", "ba", "c"],
            ),
            (
                "before files, Z to A",
                spec(false, false, false, false),
                ["c", "b1.txt", "ba", "a2.txt", "a1.txt", "az", "aa", "7.txt"],
            ),
            (
                "always first, Z to A",
                spec(false, false, true, false),
                ["c", "ba", "b1.txt", "az", "aa", "a2.txt", "a1.txt", "7.txt"],
            ),
            (
                "mixed, Z to A",
                spec(false, true, false, false),
                ["c", "ba", "b1.txt", "az", "aa", "a2.txt", "a1.txt", "7.txt"],
            ),
            (
                "their own group, A to Z",
                spec(true, false, false, true),
                ["aa", "az", "ba", "c", "7.txt", "a1.txt", "a2.txt", "b1.txt"],
            ),
            (
                "their own group, Z to A",
                spec(false, false, false, true),
                ["b1.txt", "a2.txt", "a1.txt", "7.txt", "c", "ba", "az", "aa"],
            ),
        ];
        for (what, spec, want) in cases {
            let mut sorted = entries.clone();
            spec.sort(&mut sorted);
            assert_eq!(names(&sorted), want, "{what}");
            for turn in 0..entries.len() {
                let mut turned = entries.clone();
                turned.rotate_left(turn);
                spec.sort(&mut turned);
                assert_eq!(names(&turned), want, "{what}, turned by {turn}");
                spec.sort(&mut turned);
                assert_eq!(names(&turned), want, "{what}, again");
            }
            let mut compared = entries.clone();
            compared.sort_by(|a, b| spec.compare(a, b));
            assert_eq!(names(&compared), want, "{what}, by pairs");
            let sized = SortSpec {
                then: [
                    Some(SortKey {
                        column: SortColumn::Size,
                        ascending: true,
                    }),
                    None,
                ],
                ..spec
            };
            let sized = sized.sorted_with_dir_sizes(&entries, &HashMap::new());
            assert_eq!(names(&sized), want, "{what}, with folder sizes");
        }
    }

    #[test]
    #[ignore = "benchmark; run manually"]
    #[expect(
        clippy::print_stdout,
        reason = "a benchmark run by hand prints its timings"
    )]
    fn name_groups_speed() {
        let list: Vec<Entry> = (0..100_000u32)
            .map(|i| {
                let n = i.wrapping_mul(2_654_435_761) % 1_000_000;
                let letter = char::from(b'a' + (n % 26) as u8);
                if i % 3 == 0 {
                    Entry::new(format!("{letter}-folder {n}"), EntryKind::Dir, 0, None, 0)
                } else {
                    Entry::new(format!("{letter}-{n}.txt"), EntryKind::File, 1, None, 0)
                }
            })
            .collect();
        for (what, folders_own) in [("in the groups", false), ("their own group", true)] {
            let spec = SortSpec {
                group: Some(GroupKey {
                    column: SortColumn::Name,
                    ascending: true,
                    folders_own,
                    days: DayBuckets { day: 0, offset: 0 },
                }),
                ..SortSpec::default()
            };
            let mut took: Vec<std::time::Duration> = (0..15)
                .map(|_| {
                    let mut v = list.clone();
                    let started = std::time::Instant::now();
                    spec.sort(&mut v);
                    started.elapsed()
                })
                .collect();
            took.sort_unstable();
            println!("{what}: {:.2?}", took[took.len() / 2]);
        }
    }

    #[test]
    fn name_and_size_buckets() {
        assert_eq!(name_bucket("7up"), 0);
        assert_eq!(name_bucket("apple"), 1);
        assert_eq!(name_bucket("Zebra"), 26);
        assert_eq!(name_bucket("報告"), 2);
        assert_eq!(name_bucket("报告.docx"), 2);
        assert_eq!(name_bucket("中文"), 26);
        assert_eq!(name_bucket("Ａ計畫"), 1);
        assert_eq!(name_bucket("１月"), 0);
        assert_eq!(name_bucket("ファイル"), 27);
        assert_eq!(name_bucket("Ébauche"), 27);
        assert_eq!(name_bucket("_notes"), 27);
        assert_eq!(name_bucket(""), 27);
        assert_eq!(
            [0, 1, 16 * 1024, 1 << 20, 128 << 20, 1 << 30, 4 << 30].map(size_bucket),
            [0, 1, 2, 3, 4, 5, 6]
        );
    }

    #[test]
    fn mixed_sorts_folders_with_files() {
        let d = Entry::new("b", EntryKind::Dir, 0, None, 0);
        let f = Entry::new("a", EntryKind::File, 5, None, 0);
        let spec = SortSpec {
            mixed: true,
            ..SortSpec::default()
        };
        assert_eq!(spec.compare(&f, &d), Ordering::Less);
        assert!(spec.toggled(SortColumn::Size).mixed, "keeps mixed");
    }

    #[test]
    fn dimensions_order_by_pixel_count() {
        let entries = vec![
            Entry::new("a.png", EntryKind::File, 900, None, 0),
            Entry::new("b.png", EntryKind::File, 100, None, 0),
            Entry::new("c.png", EntryKind::File, 500, None, 0),
            Entry::new("d.txt", EntryKind::File, 50, None, 0),
        ];
        let pixels: HashMap<Arc<str>, u64> = [
            ("a.png".into(), 400_000),
            ("b.png".into(), 1_000_000),
            ("c.png".into(), 3_000_000),
        ]
        .into_iter()
        .collect();
        let names = |spec: SortSpec| -> Vec<String> {
            spec.sorted_with_extras(&entries, None, Some(&pixels), None, None)
                .iter()
                .map(|e| e.name.to_string())
                .collect()
        };
        let mut spec = SortSpec::by(SortColumn::Dimensions, true, false);
        assert_eq!(names(spec), ["d.txt", "a.png", "b.png", "c.png"]);
        spec.ascending = false;
        assert_eq!(names(spec), ["c.png", "b.png", "a.png", "d.txt"]);
        assert!(!SortColumn::Dimensions.starts_ascending(), "largest first");
        let plain = SortSpec::by(SortColumn::Dimensions, true, false)
            .sorted_with_extras(&entries, None, None, None, None);
        let plain: Vec<_> = plain.iter().map(|e| e.name.to_string()).collect();
        assert_eq!(plain, ["a.png", "b.png", "c.png", "d.txt"]);
        let both = SortSpec::by(SortColumn::Size, true, false)
            .shift_toggled(SortColumn::Dimensions)
            .sorted_with_extras(&entries, None, Some(&pixels), None, None);
        let both: Vec<_> = both.iter().map(|e| e.name.to_string()).collect();
        assert_eq!(both, ["d.txt", "b.png", "c.png", "a.png"]);
    }

    #[test]
    fn lengths_order_by_time_with_blanks_last() {
        let entries = vec![
            Entry::new("a.mp4", EntryKind::File, 100, None, 0),
            Entry::new("b.mp3", EntryKind::File, 200, None, 0),
            Entry::new("c.flac", EntryKind::File, 300, None, 0),
            Entry::new("d.txt", EntryKind::File, 50, None, 0),
            Entry::new("e.mkv", EntryKind::File, 400, None, 0),
        ];
        let lengths: HashMap<Arc<str>, u64> = [
            ("a.mp4".into(), 187_000),
            ("b.mp3".into(), 5_000),
            ("c.flac".into(), 3_723_000),
        ]
        .into_iter()
        .collect();
        let names = |spec: SortSpec| -> Vec<String> {
            spec.sorted_with_extras(&entries, None, None, Some(&lengths), None)
                .iter()
                .map(|e| e.name.to_string())
                .collect()
        };
        assert!(!SortColumn::Length.starts_ascending(), "longest first");
        let mut spec = SortSpec::by(SortColumn::Length, false, false);
        assert_eq!(names(spec), ["c.flac", "a.mp4", "b.mp3", "e.mkv", "d.txt"]);
        spec.ascending = true;
        assert_eq!(names(spec), ["b.mp3", "a.mp4", "c.flac", "d.txt", "e.mkv"]);
        let same = vec![
            Entry::new("x.mp4", EntryKind::File, 10, None, 0),
            Entry::new("y.mp4", EntryKind::File, 10, None, 0),
            Entry::new("z.mp4", EntryKind::File, 10, None, 0),
        ];
        let lengths: HashMap<Arc<str>, u64> = [("y.mp4".into(), 9_000), ("z.mp4".into(), 1_000)]
            .into_iter()
            .collect();
        for (ascending, want) in [
            (true, ["z.mp4", "y.mp4", "x.mp4"]),
            (false, ["y.mp4", "z.mp4", "x.mp4"]),
        ] {
            let mut spec =
                SortSpec::by(SortColumn::Size, true, false).shift_toggled(SortColumn::Length);
            spec.then[0] = spec.then[0].map(|key| SortKey { ascending, ..key });
            let sorted = spec.sorted_with_extras(&same, None, None, Some(&lengths), None);
            let sorted: Vec<_> = sorted.iter().map(|e| e.name.to_string()).collect();
            assert_eq!(sorted, want, "ascending {ascending}");
        }
    }

    #[test]
    fn bitrates_order_by_number_with_blanks_last() {
        let entries = vec![
            Entry::new("a.mp4", EntryKind::File, 100, None, 0),
            Entry::new("b.mp3", EntryKind::File, 200, None, 0),
            Entry::new("c.flac", EntryKind::File, 300, None, 0),
            Entry::new("d.txt", EntryKind::File, 50, None, 0),
        ];
        let bitrates: HashMap<Arc<str>, u64> = [
            ("a.mp4".into(), 4_500_000),
            ("b.mp3".into(), 128_000),
            ("c.flac".into(), 9_216_000),
        ]
        .into_iter()
        .collect();
        let names = |spec: SortSpec| -> Vec<String> {
            spec.sorted_with_extras(&entries, None, None, None, Some(&bitrates))
                .iter()
                .map(|e| e.name.to_string())
                .collect()
        };
        assert!(!SortColumn::Bitrate.starts_ascending(), "highest first");
        let mut spec = SortSpec::by(SortColumn::Bitrate, false, false);
        assert_eq!(names(spec), ["c.flac", "a.mp4", "b.mp3", "d.txt"]);
        spec.ascending = true;
        assert_eq!(names(spec), ["b.mp3", "a.mp4", "c.flac", "d.txt"]);
    }

    #[test]
    fn size_order_uses_computed_folder_sizes() {
        let entries = vec![
            Entry::new("a", EntryKind::Dir, 0, None, 0),
            Entry::new("b", EntryKind::Dir, 0, None, 0),
            Entry::new("c", EntryKind::Dir, 0, None, 0),
            Entry::new("f", EntryKind::File, 500, None, 0),
        ];
        let sizes: HashMap<Arc<str>, u64> =
            [("a".into(), 10), ("b".into(), 1000)].into_iter().collect();
        let names = |spec: SortSpec| -> Vec<String> {
            spec.sorted_with_dir_sizes(&entries, &sizes)
                .iter()
                .map(|e| e.name.to_string())
                .collect()
        };
        let mut spec = SortSpec::by(SortColumn::Size, false, false);
        assert_eq!(names(spec), ["f", "b", "a", "c"]);
        spec.always_first = true;
        assert_eq!(names(spec), ["b", "a", "c", "f"]);
        spec.always_first = false;
        spec.ascending = true;
        assert_eq!(names(spec), ["c", "a", "b", "f"]);
        spec.mixed = true;
        assert_eq!(
            names(spec),
            if cfg!(target_os = "macos") {
                ["a", "f", "b", "c"]
            } else {
                ["c", "a", "f", "b"]
            }
        );
        spec.column = SortColumn::Name;
        assert_eq!(names(spec), ["a", "b", "c", "f"]);
    }

    #[test]
    fn descending_reverses_within_group() {
        let a = Entry::new("a", EntryKind::File, 1, None, 0);
        let b = Entry::new("b", EntryKind::File, 1, None, 0);
        let spec = SortSpec::by(SortColumn::Name, false, false);
        assert_eq!(spec.compare(&a, &b), Ordering::Greater);
    }

    fn names(v: &[Entry]) -> Vec<&str> {
        v.iter().map(|e| &*e.name).collect()
    }

    #[test]
    fn shift_click_builds_up_to_three_keys() {
        let spec = SortSpec::default().toggled(SortColumn::Type);
        assert_eq!(spec.key_count(), 1);
        let spec = spec.shift_toggled(SortColumn::Size);
        assert_eq!(spec.key_count(), 2);
        assert_eq!(
            spec.key_of(SortColumn::Size),
            Some((1, false)),
            "size starts largest first"
        );
        let spec = spec.shift_toggled(SortColumn::Size);
        assert_eq!(spec.key_of(SortColumn::Size), Some((1, true)));
        let flipped = spec.shift_toggled(SortColumn::Type);
        assert_eq!(flipped.key_of(SortColumn::Type), Some((0, false)));
        assert_eq!(flipped.key_count(), 2, "flipping keeps the other keys");
        let spec = spec.shift_toggled(SortColumn::Modified);
        assert_eq!(spec.key_count(), 3);
        assert_eq!(spec.key_of(SortColumn::Modified), Some((2, false)));
        let spec = spec.shift_toggled(SortColumn::Name);
        assert_eq!(spec.key_count(), 3);
        assert_eq!(spec.key_of(SortColumn::Modified), None);
        assert_eq!(spec.key_of(SortColumn::Name), Some((2, true)));
        let single = spec.toggled(SortColumn::Type);
        assert_eq!(single, SortSpec::by(SortColumn::Type, false, false));
        assert_eq!(spec.toggled(SortColumn::Size).key_count(), 1);
        assert!(spec.uses(SortColumn::Size) && !single.uses(SortColumn::Size));
    }

    #[test]
    fn secondary_keys_break_ties_in_their_own_direction() {
        use std::time::{Duration, UNIX_EPOCH};
        let at = |name: &str, size: u64, secs: u64| {
            Entry::new(
                name,
                EntryKind::File,
                size,
                Some(UNIX_EPOCH + Duration::from_secs(secs)),
                0,
            )
        };
        let mut v = vec![
            at("b.txt", 5, 1),
            at("a.txt", 5, 1),
            at("c.jpg", 9, 3),
            at("d.txt", 9, 2),
            at("e.jpg", 1, 3),
        ];
        let spec = SortSpec::by(SortColumn::Type, true, false)
            .shift_toggled(SortColumn::Size)
            .shift_toggled(SortColumn::Modified);
        spec.sort(&mut v);
        assert_eq!(names(&v), ["c.jpg", "e.jpg", "d.txt", "a.txt", "b.txt"]);
        let spec = SortSpec::by(SortColumn::Type, false, false).shift_toggled(SortColumn::Size);
        spec.sort(&mut v);
        assert_eq!(names(&v), ["d.txt", "b.txt", "a.txt", "c.jpg", "e.jpg"]);
        v.push(Entry::new("zz", EntryKind::Dir, 0, None, 0));
        spec.sort(&mut v);
        assert_eq!(v[0].name.as_ref(), "zz");
        let by_size =
            SortSpec::by(SortColumn::Size, false, false).shift_toggled(SortColumn::Modified);
        by_size.sort(&mut v);
        assert_eq!(v.last().map(|e| e.name.as_ref()), Some("zz"));
        by_size.with_always_first(true).sort(&mut v);
        assert_eq!(v[0].name.as_ref(), "zz");
        let spec = SortSpec::by(SortColumn::Type, true, false).shift_toggled(SortColumn::Size);
        spec.sort(&mut v);
        assert_eq!(v[0].name.as_ref(), "zz");
    }

    #[test]
    fn secondary_size_key_uses_folder_sizes() {
        let entries = vec![
            Entry::new("x.a", EntryKind::Dir, 0, None, 0),
            Entry::new("y.a", EntryKind::Dir, 0, None, 0),
        ];
        let sizes: HashMap<Arc<str>, u64> = [("y.a".into(), 7)].into_iter().collect();
        let spec = SortSpec::by(SortColumn::Extension, true, false).shift_toggled(SortColumn::Size);
        let sorted = spec.sorted_with_dir_sizes(&entries, &sizes);
        assert_eq!(names(&sorted), ["y.a", "x.a"]);
    }

    #[test]
    fn sorts_by_extension_and_attributes() {
        let e = |name: &str, attrs: u32| Entry::new(name, EntryKind::File, 1, None, attrs);
        let mut v = vec![
            e("b.zip", 0x20),
            e("a.TXT", 0x21),
            e("c", 0x2),
            e("d.txt", 0),
        ];
        SortSpec::default()
            .toggled(SortColumn::Extension)
            .sort(&mut v);
        assert_eq!(names(&v), ["c", "a.TXT", "d.txt", "b.zip"]);
        SortSpec::default()
            .toggled(SortColumn::Attributes)
            .sort(&mut v);
        assert_eq!(names(&v), ["d.txt", "b.zip", "c", "a.TXT"]);
    }

    #[test]
    fn type_sorts_by_the_shown_type_text() {
        rust_i18n::set_locale("en");
        let f = |name: &str| Entry::new(name, EntryKind::File, 1, None, 0);
        let mut v = vec![
            f("z.log"),
            f("a.txt"),
            f("b.md"),
            f("c.dwg"),
            f("d.bak"),
            f("noext"),
            Entry::new("dir", EntryKind::Dir, 0, None, 0),
        ];
        SortSpec::by(SortColumn::Type, true, false).sort(&mut v);
        assert_eq!(
            names(&v),
            ["dir", "d.bak", "c.dwg", "noext", "b.md", "a.txt", "z.log"]
        );
        SortSpec::by(SortColumn::Type, false, false).sort(&mut v);
        assert_eq!(
            names(&v),
            ["dir", "z.log", "a.txt", "b.md", "noext", "c.dwg", "d.bak"]
        );
        SortSpec::by(SortColumn::Extension, true, false).sort(&mut v);
        assert_eq!(
            names(&v),
            ["dir", "noext", "d.bak", "c.dwg", "z.log", "b.md", "a.txt"]
        );
    }

    #[test]
    fn type_texts_are_frozen_per_sort() {
        rust_i18n::set_locale("en");
        let f = |name: &str| Entry::new(name, EntryKind::File, 1, None, 0);
        let v = vec![f("b.bak"), f("a.dwg")];
        let spec = SortSpec::by(SortColumn::Type, true, false);
        let types = TypeKeys::for_entries(&spec, &v);
        crate::format::set_type_name("dwg", Some("AutoCAD Drawing"));
        assert_eq!(spec.compare_with(&v[0], &v[1], &types), Ordering::Less);
        assert_eq!(spec.compare(&v[0], &v[1]), Ordering::Greater, "fresh texts");
    }

    #[test]
    fn sorting_while_type_names_arrive_is_a_total_order() {
        rust_i18n::set_locale("en");
        crate::format::start_type_names(|ext| Some(format!("Kind {ext}")), || {});
        let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let base: Vec<Entry> = (0..100_000)
            .map(|i| {
                Entry::new(
                    format!("file{i}.x{:03}", next() % 400),
                    EntryKind::File,
                    1,
                    None,
                    0,
                )
            })
            .collect();
        let spec = SortSpec::by(SortColumn::Type, true, false);
        for _ in 0..4 {
            let mut v = base.clone();
            spec.sort(&mut v);
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while (0..400).any(|n| {
            let probe = Entry::new(format!("f.x{n:03}"), EntryKind::File, 1, None, 0);
            crate::format::type_label(&probe) != format!("Kind x{n:03}")
        }) {
            assert!(std::time::Instant::now() < deadline, "names never arrived");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let mut v = base;
        spec.sort(&mut v);
        let types = TypeKeys::for_entries(&spec, &v);
        for w in v.windows(2) {
            assert_ne!(spec.compare_with(&w[0], &w[1], &types), Ordering::Greater);
        }
    }

    #[test]
    fn type_sort_follows_system_type_names() {
        rust_i18n::set_locale("en");
        let f = |name: &str| Entry::new(name, EntryKind::File, 1, None, 0);
        let mut v = vec![f("b.bak"), f("a.dwg")];
        let spec = SortSpec::by(SortColumn::Type, true, false);
        spec.sort(&mut v);
        assert_eq!(names(&v), ["b.bak", "a.dwg"], "BAK File, DWG File");
        crate::format::set_type_name("dwg", Some("AutoCAD Drawing"));
        spec.sort(&mut v);
        assert_eq!(names(&v), ["a.dwg", "b.bak"], "AutoCAD Drawing, BAK File");
        crate::format::set_type_name("dwg", Some("AutoCAD.Drawing.24"));
        spec.sort(&mut v);
        assert_eq!(names(&v), ["b.bak", "a.dwg"]);
    }

    #[test]
    fn type_order_follows_the_language() {
        let f = |name: &str| Entry::new(name, EntryKind::File, 1, None, 0);
        let mut v = vec![f("a.zzz"), f("b.txt")];
        let spec = SortSpec::by(SortColumn::Type, true, false);
        rust_i18n::set_locale("en");
        spec.sort(&mut v);
        assert_eq!(names(&v), ["b.txt", "a.zzz"], "Text Document, ZZZ File");
        rust_i18n::set_locale("zh-TW");
        spec.sort(&mut v);
        assert_eq!(names(&v), ["a.zzz", "b.txt"], "Latin text before CJK");
        rust_i18n::set_locale("en");
    }

    #[test]
    #[cfg(windows)]
    fn type_order_is_file_explorers() {
        if !crate::collate::available() {
            return;
        }
        rust_i18n::set_locale("en");
        let f = |name: &str| Entry::new(name, EntryKind::File, 1, None, 0);
        crate::format::set_type_name("t331z", Some("Zeta File"));
        crate::format::set_type_name("t331e", Some("Éclair File"));
        let mut v = vec![f("a.t331z"), f("b.t331e")];
        let spec = SortSpec::by(SortColumn::Type, true, false);
        spec.sort(&mut v);
        assert_eq!(names(&v), ["b.t331e", "a.t331z"]);

        crate::format::set_type_name("t331x", Some("应用程序"));
        crate::format::set_type_name("t331i", Some("配置设置"));
        crate::format::set_type_name("t331d", Some("DWG 文件"));
        let mut v = vec![f("a.t331x"), f("b.t331i"), f("c.t331d")];
        spec.sort(&mut v);
        let key = |e: &Entry| crate::collate::key(&crate::format::type_label(e).to_lowercase());
        for w in v.windows(2) {
            assert!(key(&w[0]) <= key(&w[1]), "{:?}", names(&v));
        }
        assert_eq!(names(&v)[0], "c.t331d", "Latin text first");
        let zh = |t: &str| crate::collate::key_for("zh-CN", t).unwrap();
        assert!(zh("配置设置") < zh("应用程序"));
        assert!(zh("dwg 文件") < zh("配置设置"));
    }

    #[test]
    fn three_keys_sort_100k_entries() {
        const EXTS: [&str; 5] = ["txt", "jpg", "rs", "md", ""];
        let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut v: Vec<Entry> = (0..100_000)
            .map(|i| {
                let ext = EXTS[(next() % 5) as usize];
                let name = if ext.is_empty() {
                    format!("file{i}")
                } else {
                    format!("file{i}.{ext}")
                };
                let modified = std::time::UNIX_EPOCH + std::time::Duration::from_secs(next() % 50);
                Entry::new(name, EntryKind::File, next() % 100, Some(modified), 0)
            })
            .collect();
        let spec = SortSpec::by(SortColumn::Type, true, false)
            .shift_toggled(SortColumn::Size)
            .shift_toggled(SortColumn::Modified);
        let started = std::time::Instant::now();
        spec.sort(&mut v);
        let took = started.elapsed();
        for w in v.windows(2) {
            assert_ne!(spec.compare(&w[0], &w[1]), Ordering::Greater);
        }
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
    }

    fn hit(rel: &str, size: u64, secs: Option<u64>) -> Arc<SearchHit> {
        let name = rel.rsplit(['\\', '/']).next().unwrap_or(rel);
        let modified = secs.map(|s| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s));
        Arc::new(SearchHit {
            rel: Arc::from(rel),
            entry: Entry::new(name, EntryKind::File, size, modified, 0),
            snippet: None,
        })
    }

    fn rels(hits: &[Arc<SearchHit>]) -> Vec<&str> {
        hits.iter().map(|h| &*h.rel).collect()
    }

    #[test]
    fn search_results_sort_by_each_column_and_keep_ties_in_relevance_order() {
        let hits = vec![
            hit(r"b\file10.txt", 5, Some(30)),
            hit(r"a\file2.txt", 9, Some(10)),
            hit(r"file1.txt", 5, None),
            hit(r"a\sub\x.txt", 1, Some(20)),
        ];
        let by = |column, ascending| sort_search_hits(&hits, SearchSort { column, ascending });
        let name = by(SearchColumn::Name, true);
        assert_eq!(
            rels(&name),
            [
                r"file1.txt",
                r"a\file2.txt",
                r"b\file10.txt",
                r"a\sub\x.txt"
            ]
        );
        let name = by(SearchColumn::Name, false);
        assert_eq!(rels(&name)[0], r"a\sub\x.txt");
        let place = by(SearchColumn::Location, true);
        assert_eq!(
            rels(&place),
            [
                r"file1.txt",
                r"a\file2.txt",
                r"a\sub\x.txt",
                r"b\file10.txt"
            ]
        );
        let date = by(SearchColumn::Modified, false);
        assert_eq!(
            rels(&date),
            [
                r"b\file10.txt",
                r"a\sub\x.txt",
                r"a\file2.txt",
                r"file1.txt"
            ]
        );
        let small = by(SearchColumn::Size, true);
        assert_eq!(
            rels(&small),
            [
                r"a\sub\x.txt",
                r"b\file10.txt",
                r"file1.txt",
                r"a\file2.txt"
            ]
        );
        let big = by(SearchColumn::Size, false);
        assert_eq!(
            rels(&big),
            [
                r"a\file2.txt",
                r"b\file10.txt",
                r"file1.txt",
                r"a\sub\x.txt"
            ]
        );
    }

    #[test]
    fn search_header_clicks_go_first_direction_then_back_then_relevance() {
        use SearchColumn::{Modified, Name};
        let first = SearchSort::after_click(None, Name);
        assert_eq!(first, Some(SearchSort::new(Name)));
        assert!(first.is_some_and(|s| s.ascending));
        let second = SearchSort::after_click(first, Name);
        assert_eq!(second.map(|s| s.ascending), Some(false));
        assert_eq!(SearchSort::after_click(second, Name), None);
        let date = SearchSort::after_click(first, Modified);
        assert_eq!(
            date.map(|s| (s.column, s.ascending)),
            Some((Modified, false))
        );
        assert_eq!(
            SearchSort::after_click(date, Modified).map(|s| s.ascending),
            Some(true)
        );
    }

    #[test]
    fn merging_new_entries_gives_the_order_of_a_whole_sort() {
        let exts = ["txt", "JPG", "rs", "", "tar.gz"];
        let all: Vec<Entry> = (0..400u64)
            .map(|i| {
                let kind = if i % 5 == 0 {
                    EntryKind::Dir
                } else {
                    EntryKind::File
                };
                let ext = exts[(i % 5) as usize];
                let name = if ext.is_empty() {
                    format!("File{}", i * 7 % 131)
                } else {
                    format!("file{}-{i}.{ext}", i * 7 % 131)
                };
                Entry::new(
                    name,
                    kind,
                    i * 37 % 5000,
                    Some(
                        std::time::UNIX_EPOCH
                            + std::time::Duration::from_secs(i * 13 % 97 * 86_400),
                    ),
                    0,
                )
            })
            .collect();
        let days = DayBuckets {
            day: 100,
            offset: 0,
        };
        let by_name = SortSpec::by(SortColumn::Name, true, false);
        let specs = [
            by_name,
            SortSpec::by(SortColumn::Name, false, false),
            SortSpec::by(SortColumn::Name, true, true),
            SortSpec::by(SortColumn::Size, false, false),
            SortSpec::by(SortColumn::Type, true, false),
            SortSpec::by(SortColumn::Modified, false, false).with_always_first(true),
            SortSpec {
                sections: Some(days),
                ..SortSpec::by(SortColumn::Modified, false, false)
            },
            SortSpec {
                group: Some(GroupKey {
                    column: SortColumn::Size,
                    ascending: true,
                    folders_own: false,
                    days,
                }),
                ..by_name
            },
        ];
        let names = |v: &[Entry]| v.iter().map(|e| e.name.to_string()).collect::<Vec<_>>();
        for spec in specs {
            let mut whole = all.clone();
            spec.sort(&mut whole);
            for shared in [false, true] {
                let mut shown: Arc<Vec<Entry>> = Arc::default();
                let mut held = Vec::new();
                let mut from = 0;
                for part in [1, 7, 50, 342] {
                    let fresh = all[from..from + part].to_vec();
                    from += part;
                    let room = if from == all.len() { 9 } else { 0 };
                    let merged = spec.merged(shown, fresh, room);
                    assert!(merged.capacity() >= merged.len() + room);
                    shown = Arc::new(merged);
                    if shared {
                        held.push(Arc::clone(&shown));
                    }
                }
                assert_eq!(
                    names(shown.as_slice()),
                    names(whole.as_slice()),
                    "{spec:?}, shared: {shared}"
                );
            }
        }
    }
}
