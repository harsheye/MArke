// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use super::records::{CDFH_LEN, CDFH_SIG, Central, corrupt, le16, le32, le64};
use super::{ArchiveError, ArchiveKind, ByteSplit, MAX_VOLUMES};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) const EOCD_SIG: u32 = 0x0605_4b50;
pub(super) const EOCD_LEN: usize = 22;
pub(super) const EOCD64_SIG: u32 = 0x0606_4b50;
pub(super) const EOCD64_LEN: usize = 56;
pub(super) const LOCATOR_SIG: u32 = 0x0706_4b50;
pub(super) const LOCATOR_LEN: usize = 20;
const SPANNING_SIG: u32 = 0x0807_4b50;
const TAIL_WINDOW: u64 = 22 + 65_535 + 20;
const LOOKAHEAD: u32 = 16;

pub(super) struct Parts {
    paths: Vec<PathBuf>,
    starts: Vec<u64>,
}

impl Parts {
    fn measure(paths: Vec<PathBuf>) -> Result<Self, ArchiveError> {
        let mut starts = Vec::with_capacity(paths.len() + 1);
        let mut end = 0u64;
        starts.push(end);
        for path in &paths {
            let meta = fs::metadata(path).map_err(|source| match source.kind() {
                io::ErrorKind::NotFound => ArchiveError::MissingPart { path: path.clone() },
                _ => ArchiveError::Open {
                    path: path.clone(),
                    source,
                },
            })?;
            end = end.saturating_add(meta.len());
            starts.push(end);
        }
        Ok(Self { paths, starts })
    }

    fn end(&self) -> u64 {
        self.starts.last().copied().unwrap_or(0)
    }

    fn start_of(&self, disk: u32) -> Option<u64> {
        let index = usize::try_from(disk).ok()?;
        self.starts
            .get(index)
            .copied()
            .filter(|_| index < self.paths.len())
    }
}

struct OpenPart {
    index: usize,
    file: File,
    pos: u64,
}

pub(super) struct SplitFile {
    parts: Arc<Parts>,
    tail: Arc<[u8]>,
    pos: u64,
    open: Option<OpenPart>,
}

impl SplitFile {
    fn new(parts: Arc<Parts>, tail: Arc<[u8]>) -> Self {
        Self {
            parts,
            tail,
            pos: 0,
            open: None,
        }
    }

    #[cfg(windows)]
    pub(super) fn joined(paths: Vec<PathBuf>) -> Result<Self, ArchiveError> {
        Ok(Self::new(Arc::new(Parts::measure(paths)?), Arc::default()))
    }

    fn fresh(&self) -> Self {
        Self::new(Arc::clone(&self.parts), Arc::clone(&self.tail))
    }

    fn len(&self) -> u64 {
        self.parts.end().saturating_add(self.tail.len() as u64)
    }
}

impl Read for SplitFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let parts = &*self.parts;
        let parts_end = parts.end();
        if self.pos >= parts_end {
            let Ok(skip) = usize::try_from(self.pos - parts_end) else {
                return Ok(0);
            };
            let rest = self.tail.get(skip..).unwrap_or_default();
            let n = rest.len().min(buf.len());
            buf[..n].copy_from_slice(&rest[..n]);
            self.pos += n as u64;
            return Ok(n);
        }
        let index = parts
            .starts
            .partition_point(|&start| start <= self.pos)
            .saturating_sub(1);
        let (Some(&start), Some(&end), Some(path)) = (
            parts.starts.get(index),
            parts.starts.get(index + 1),
            parts.paths.get(index),
        ) else {
            return Ok(0);
        };
        if self.open.as_ref().is_none_or(|part| part.index != index) {
            self.open = Some(OpenPart {
                index,
                file: File::open(path)?,
                pos: 0,
            });
        }
        let Some(part) = self.open.as_mut() else {
            return Ok(0);
        };
        let wanted = self.pos - start;
        if part.pos != wanted {
            part.file.seek(SeekFrom::Start(wanted))?;
            part.pos = wanted;
        }
        let room = usize::try_from(end - self.pos)
            .unwrap_or(usize::MAX)
            .min(buf.len());
        let n = part.file.read(&mut buf[..room])?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        part.pos += n as u64;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for SplitFile {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let (base, delta) = match to {
            SeekFrom::Start(pos) => {
                self.pos = pos;
                return Ok(pos);
            }
            SeekFrom::End(delta) => (self.len(), delta),
            SeekFrom::Current(delta) => (self.pos, delta),
        };
        self.pos = base
            .checked_add_signed(delta)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before the start"))?;
        Ok(self.pos)
    }
}

pub(super) enum Source {
    Plain(File),
    Split(SplitFile),
}

impl Read for Source {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(file) => file.read(buf),
            Self::Split(split) => split.read(buf),
        }
    }
}

impl Seek for Source {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        match self {
            Self::Plain(file) => file.seek(to),
            Self::Split(split) => split.seek(to),
        }
    }
}

pub(super) struct Reopen<'a> {
    archive: &'a Path,
    split: Option<SplitFile>,
}

impl Reopen<'_> {
    pub(super) fn open(&self) -> io::Result<Source> {
        match &self.split {
            Some(split) => Ok(Source::Split(split.fresh())),
            None => File::open(self.archive).map(Source::Plain),
        }
    }
}

impl Source {
    pub(super) fn open(
        mut file: File,
        archive: &Path,
        kind: ArchiveKind,
    ) -> Result<Self, ArchiveError> {
        let name = archive
            .file_name()
            .map_or_default(|n| n.to_string_lossy().into_owned());
        if let Some(split) = super::byte_split(&name) {
            return open_byte_split(archive, &name, &split, kind);
        }
        if kind == ArchiveKind::Zip {
            if let Ok(Some(end)) = read_end_record(&mut file)
                && end.disks() > 1
            {
                return spanned_zip(archive, &end).map(Self::Split);
            }
            file.rewind().map_err(|source| ArchiveError::Open {
                path: archive.to_path_buf(),
                source,
            })?;
        }
        Ok(Self::Plain(file))
    }

    pub(super) fn reopen_handle<'a>(&self, archive: &'a Path) -> Reopen<'a> {
        Reopen {
            archive,
            split: match self {
                Self::Plain(_) => None,
                Self::Split(split) => Some(split.fresh()),
            },
        }
    }
}


fn byte_volumes(
    first: &Path,
    name: &str,
    split: &ByteSplit,
) -> Result<(Vec<PathBuf>, PathBuf), ArchiveError> {
    let prefix = name.get(..split.prefix_len).unwrap_or(name);
    let volume = |n: u32| first.with_file_name(format!("{prefix}{n:0width$}", width = split.width));
    let mut paths = vec![first.to_path_buf()];
    let mut n = split.number.saturating_add(1);
    let next = loop {
        let path = volume(n);
        if n > MAX_VOLUMES || !path.is_file() {
            break path;
        }
        paths.push(path);
        n += 1;
    };
    if (n + 1..=n + LOOKAHEAD).any(|later| volume(later).is_file()) {
        return Err(ArchiveError::MissingPart { path: next });
    }
    Ok((paths, next))
}

fn open_byte_split(
    archive: &Path,
    name: &str,
    split: &ByteSplit,
    kind: ArchiveKind,
) -> Result<Source, ArchiveError> {
    let (paths, next) = byte_volumes(archive, name, split)?;
    let mut file = SplitFile::new(Arc::new(Parts::measure(paths)?), Arc::default());
    if truncated(&mut file, kind) {
        return Err(ArchiveError::MissingPart { path: next });
    }
    Ok(Source::Split(file))
}

fn truncated(file: &mut SplitFile, kind: ArchiveKind) -> bool {
    if kind == ArchiveKind::SevenZip {
        return seven_zip_end(file).is_some_and(|end| end > file.len());
    }
    matches!(read_end_record(file), Ok(None))
}

fn seven_zip_end(file: &mut SplitFile) -> Option<u64> {
    let mut head = [0u8; 32];
    file.rewind().ok()?;
    file.read_exact(&mut head).ok()?;
    if &head[..6] != b"7z\xBC\xAF\x27\x1C" {
        return None;
    }
    32u64
        .checked_add(le64(&head, 12))?
        .checked_add(le64(&head, 20))
}


#[derive(Clone, Copy)]
struct Locator {
    disk: u32,
    offset: u64,
    disks: u32,
}

struct EndRecord {
    disk: u16,
    cd_disk: u16,
    entries: u16,
    cd_size: u32,
    cd_offset: u32,
    locator: Option<Locator>,
}

impl EndRecord {
    fn may_be_zip64(&self) -> bool {
        self.disk == u16::MAX
            || self.cd_disk == u16::MAX
            || self.entries == u16::MAX
            || self.cd_size == u32::MAX
            || self.cd_offset == u32::MAX
    }

    fn disks(&self) -> u32 {
        match self.locator {
            Some(locator) if self.may_be_zip64() => locator.disks.max(1),
            _ => u32::from(self.disk.max(self.cd_disk)) + 1,
        }
    }
}

fn read_end_record<R: Read + Seek>(reader: &mut R) -> io::Result<Option<EndRecord>> {
    let len = reader.seek(SeekFrom::End(0))?;
    let want = len.min(TAIL_WINDOW);
    reader.seek(SeekFrom::Start(len - want))?;
    let mut tail = Vec::new();
    reader.by_ref().take(want).read_to_end(&mut tail)?;
    let Some(last) = tail.len().checked_sub(EOCD_LEN) else {
        return Ok(None);
    };
    for at in (0..=last).rev() {
        let comment = usize::from(le16(&tail, at + 20));
        if le32(&tail, at) != EOCD_SIG || at + EOCD_LEN + comment > tail.len() {
            continue;
        }
        let locator = at
            .checked_sub(LOCATOR_LEN)
            .filter(|&l| le32(&tail, l) == LOCATOR_SIG)
            .map(|l| Locator {
                disk: le32(&tail, l + 4),
                offset: le64(&tail, l + 8),
                disks: le32(&tail, l + 16),
            });
        return Ok(Some(EndRecord {
            disk: le16(&tail, at + 4),
            cd_disk: le16(&tail, at + 6),
            entries: le16(&tail, at + 10),
            cd_size: le32(&tail, at + 12),
            cd_offset: le32(&tail, at + 16),
            locator,
        }));
    }
    Ok(None)
}

pub(super) fn is_spanned(file: &mut File) -> bool {
    read_end_record(file).is_ok_and(|end| end.is_some_and(|end| end.disks() > 1))
}

fn disk_paths(archive: &Path, disks: u32) -> Vec<PathBuf> {
    let name = archive
        .file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned());
    let stem = name
        .len()
        .checked_sub(".zip".len())
        .and_then(|cut| name.get(..cut))
        .unwrap_or(&name);
    (1..disks)
        .map(|n| archive.with_file_name(format!("{stem}.z{n:02}")))
        .chain(std::iter::once(archive.to_path_buf()))
        .collect()
}

fn spanned_zip(archive: &Path, end: &EndRecord) -> Result<SplitFile, ArchiveError> {
    let disks = end.disks();
    if disks > MAX_VOLUMES {
        return Err(corrupt("too many disks"));
    }
    let parts = Arc::new(Parts::measure(disk_paths(archive, disks))?);
    let mut raw = SplitFile::new(Arc::clone(&parts), Arc::default());
    let read_failed = |source| ArchiveError::Open {
        path: archive.to_path_buf(),
        source,
    };
    let (cd_disk, cd_offset, cd_size) = match end.locator.filter(|_| end.may_be_zip64()) {
        Some(locator) => {
            let at = parts
                .start_of(locator.disk)
                .and_then(|start| start.checked_add(locator.offset))
                .ok_or_else(|| corrupt("zip64 end record is on a disk that isn't there"))?;
            let mut record = [0u8; EOCD64_LEN];
            raw.seek(SeekFrom::Start(at)).map_err(read_failed)?;
            raw.read_exact(&mut record).map_err(read_failed)?;
            if le32(&record, 0) != EOCD64_SIG {
                return Err(corrupt("zip64 end record not found"));
            }
            (le32(&record, 20), le64(&record, 48), le64(&record, 40))
        }
        None => (
            u32::from(end.cd_disk),
            u64::from(end.cd_offset),
            u64::from(end.cd_size),
        ),
    };
    let start = parts
        .start_of(cd_disk)
        .and_then(|start| start.checked_add(cd_offset))
        .filter(|start| *start <= parts.end())
        .ok_or_else(|| corrupt("central directory is on a disk that isn't there"))?;
    if cd_size > parts.end() {
        return Err(corrupt("central directory is larger than the archive"));
    }
    let mut cd = Vec::new();
    raw.seek(SeekFrom::Start(start)).map_err(read_failed)?;
    raw.by_ref()
        .take(cd_size)
        .read_to_end(&mut cd)
        .map_err(read_failed)?;
    if cd.len() as u64 != cd_size {
        return Err(corrupt("central directory cut short"));
    }
    let mut marker = [0u8; 4];
    raw.rewind().map_err(read_failed)?;
    raw.read_exact(&mut marker).map_err(read_failed)?;
    let shift = if u32::from_le_bytes(marker) == SPANNING_SIG
        && lowest_offset_on_first_disk(&cd) == Some(0)
    {
        4
    } else {
        0
    };
    let (mut tail, count) = rewrite_central_directory(&cd, &parts.starts, shift)?;
    let cd_len = tail.len() as u64;
    tail.extend(end_records(count, cd_len, parts.end()));
    Ok(SplitFile::new(parts, tail.into()))
}

fn lowest_offset_on_first_disk(cd: &[u8]) -> Option<u32> {
    let mut at = 0;
    let mut lowest: Option<u32> = None;
    while let Some(head) = cd.get(at..at + CDFH_LEN) {
        if le32(head, 0) != CDFH_SIG {
            break;
        }
        let offset = le32(head, 42);
        if le16(head, 34) == 0 && offset != u32::MAX {
            lowest = Some(lowest.map_or(offset, |l| l.min(offset)));
        }
        at += CDFH_LEN
            + usize::from(le16(head, 28))
            + usize::from(le16(head, 30))
            + usize::from(le16(head, 32));
    }
    lowest
}

pub(super) fn rewrite_central_directory(
    cd: &[u8],
    starts: &[u64],
    first_shift: u64,
) -> Result<(Vec<u8>, u64), ArchiveError> {
    let mut out = Vec::with_capacity(cd.len());
    let mut count = 0u64;
    let mut at = 0;
    while at < cd.len() {
        let (entry, next) = Central::at(cd, at)?;
        let base = usize::try_from(entry.disk)
            .ok()
            .filter(|&d| d + 1 < starts.len())
            .and_then(|d| starts.get(d))
            .ok_or_else(|| corrupt("entry on a disk that isn't there"))?;
        let shift = if entry.disk == 0 { first_shift } else { 0 };
        let absolute = base
            .checked_add(entry.offset)
            .and_then(|sum| sum.checked_add(shift))
            .ok_or_else(|| corrupt("bad central directory entry"))?;
        entry.write(absolute, &mut out)?;
        count += 1;
        at = next;
    }
    Ok((out, count))
}

pub(super) fn end_records(count: u64, cd_len: u64, cd_offset: u64) -> Vec<u8> {
    let wide = count >= u64::from(u16::MAX)
        || cd_len >= u64::from(u32::MAX)
        || cd_offset >= u64::from(u32::MAX);
    let mut out = Vec::with_capacity(EOCD64_LEN + LOCATOR_LEN + EOCD_LEN);
    if wide {
        out.extend_from_slice(&EOCD64_SIG.to_le_bytes());
        out.extend_from_slice(&44u64.to_le_bytes());
        out.extend_from_slice(&45u16.to_le_bytes());
        out.extend_from_slice(&45u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        for value in [count, count, cd_len, cd_offset] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&LOCATOR_SIG.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&cd_offset.saturating_add(cd_len).to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
    }
    out.extend_from_slice(&EOCD_SIG.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    let entries = u16::try_from(count).unwrap_or(u16::MAX);
    out.extend_from_slice(&entries.to_le_bytes());
    out.extend_from_slice(&entries.to_le_bytes());
    out.extend_from_slice(&u32::try_from(cd_len).unwrap_or(u32::MAX).to_le_bytes());
    out.extend_from_slice(&u32::try_from(cd_offset).unwrap_or(u32::MAX).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::super::records::ZIP64_EXTRA_ID;
    use super::*;

    fn entry(name: &str, disk: u16, offset: u32, extra: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&CDFH_SIG.to_le_bytes());
        out.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&5u32.to_le_bytes());
        out.extend_from_slice(&5u32.to_le_bytes());
        out.extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&u16::try_from(extra.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&disk.to_le_bytes());
        out.extend_from_slice(&[0; 6]);
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(extra);
        out
    }

    fn field(id: u16, data: &[u8]) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        out.extend_from_slice(&u16::try_from(data.len()).unwrap().to_le_bytes());
        out.extend_from_slice(data);
        out
    }

    fn parsed(cd: &[u8]) -> (u16, u32, Vec<u8>) {
        let name = usize::from(le16(cd, 28));
        let extra = usize::from(le16(cd, 30));
        let from = CDFH_LEN + name;
        (le16(cd, 34), le32(cd, 42), cd[from..from + extra].to_vec())
    }

    const WIDE: u64 = 0x1_0000_0000;

    #[test]
    fn offsets_become_absolute_and_use_zip64_only_when_they_must() {
        let starts = [0, 1000, WIDE + 500, WIDE + 9000];
        let cd = entry("a", 1, 40, &[]);
        let (out, count) = rewrite_central_directory(&cd, &starts, 0).unwrap();
        assert_eq!(count, 1);
        assert_eq!(parsed(&out), (0, 1040, vec![]));
        let cd = entry("a", 0, 0, &[]);
        let (out, _) = rewrite_central_directory(&cd, &starts, 4).unwrap();
        assert_eq!(parsed(&out).1, 4);

        let other = field(0x5455, &[1, 2, 3]);
        let cd = entry("a", 2, 70, &other);
        let (out, _) = rewrite_central_directory(&cd, &starts, 0).unwrap();
        let (disk, offset, extra) = parsed(&out);
        assert_eq!((disk, offset), (0, u32::MAX));
        let mut expected = field(ZIP64_EXTRA_ID, &(WIDE + 570).to_le_bytes());
        expected.extend_from_slice(&other);
        assert_eq!(extra, expected);

        let mut data = Vec::new();
        data.extend_from_slice(&9u64.to_le_bytes());
        data.extend_from_slice(&10u64.to_le_bytes());
        data.extend_from_slice(&2u32.to_le_bytes());
        let mut cd = entry("a", u16::MAX, u32::MAX, &field(ZIP64_EXTRA_ID, &data));
        cd[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        let (out, _) = rewrite_central_directory(&cd, &starts, 0).unwrap();
        let (disk, offset, extra) = parsed(&out);
        assert_eq!((disk, offset), (0, u32::MAX));
        let mut kept = 9u64.to_le_bytes().to_vec();
        kept.extend_from_slice(&(WIDE + 510).to_le_bytes());
        assert_eq!(extra, field(ZIP64_EXTRA_ID, &kept));

        let mut data = Vec::new();
        data.extend_from_slice(&9u64.to_le_bytes());
        data.extend_from_slice(&10u64.to_le_bytes());
        data.extend_from_slice(&1u32.to_le_bytes());
        let mut cd = entry("a", u16::MAX, u32::MAX, &field(ZIP64_EXTRA_ID, &data));
        cd[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        let (out, _) = rewrite_central_directory(&cd, &starts, 0).unwrap();
        let (disk, offset, extra) = parsed(&out);
        assert_eq!((disk, offset), (0, 1010));
        assert_eq!(extra, field(ZIP64_EXTRA_ID, &9u64.to_le_bytes()));
    }

    #[test]
    fn parts_and_tail_read_as_one_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut paths = Vec::new();
        for (i, bytes) in [&b"abc"[..], b"", b"defgh", b"i"].iter().enumerate() {
            let path = dir.path().join(format!("p{i}"));
            fs::write(&path, bytes).unwrap();
            paths.push(path);
        }
        let parts = Arc::new(Parts::measure(paths).unwrap());
        let mut file = SplitFile::new(parts, Arc::from(&b"TAIL"[..]));
        let mut all = Vec::new();
        file.read_to_end(&mut all).unwrap();
        assert_eq!(all, b"abcdefghiTAIL");
        assert_eq!(file.len(), 13);

        file.seek(SeekFrom::Start(2)).unwrap();
        let mut four = [0u8; 4];
        file.read_exact(&mut four).unwrap();
        assert_eq!(&four, b"cdef");
        file.seek(SeekFrom::End(-5)).unwrap();
        all.clear();
        file.read_to_end(&mut all).unwrap();
        assert_eq!(all, b"iTAIL");
        file.seek(SeekFrom::Current(-7)).unwrap();
        file.read_exact(&mut four).unwrap();
        assert_eq!(&four, b"ghiT");
        assert!(file.seek(SeekFrom::Current(-100)).is_err());
        let mut again = file.fresh();
        again.read_exact(&mut four).unwrap();
        assert_eq!(&four, b"abcd");

        let missing = Parts::measure(vec![dir.path().join("nope")]);
        assert!(matches!(missing, Err(ArchiveError::MissingPart { .. })));
    }

    #[test]
    fn the_end_record_says_how_many_disks() {
        let record = |disk: u16| {
            let mut out = vec![7u8; 50];
            out.extend_from_slice(&EOCD_SIG.to_le_bytes());
            out.extend_from_slice(&disk.to_le_bytes());
            out.extend_from_slice(&disk.to_le_bytes());
            out.extend_from_slice(&[1, 0, 1, 0]);
            out.extend_from_slice(&[0; 10]);
            out
        };
        let disks = |bytes: Vec<u8>| {
            read_end_record(&mut io::Cursor::new(bytes))
                .unwrap()
                .map(|end| end.disks())
        };
        assert_eq!(disks(record(0)), Some(1));
        assert_eq!(disks(record(2)), Some(3));
        assert_eq!(disks(vec![7u8; 100]), None);
        let mut wide = vec![7u8; 50];
        wide.extend_from_slice(&end_records(3, 200, WIDE));
        assert_eq!(disks(wide), Some(1));
        let mut commented = record(1);
        let at = commented.len() - EOCD_LEN;
        commented[at + 20] = 4;
        commented.extend_from_slice(b"PK\x05\x06");
        assert_eq!(disks(commented), Some(2));
    }

    #[test]
    fn bad_directories_are_errors_not_panics() {
        let starts = [0, 100];
        let good = entry("a", 0, 0, &[]);
        assert!(rewrite_central_directory(&good[..30], &starts, 0).is_err());
        let mut wrong = good;
        wrong[0] = 0;
        assert!(rewrite_central_directory(&wrong, &starts, 0).is_err());
        assert!(rewrite_central_directory(&entry("a", 5, 0, &[]), &starts, 0).is_err());
        let short = entry("a", 0, u32::MAX, &field(ZIP64_EXTRA_ID, &[1, 2, 3]));
        assert!(rewrite_central_directory(&short, &starts, 0).is_err());
        let missing = entry("a", 0, u32::MAX, &[]);
        assert!(rewrite_central_directory(&missing, &starts, 0).is_err());
    }

    #[test]
    fn end_records_use_zip64_only_when_a_number_does_not_fit() {
        let small = end_records(3, 200, 1000);
        assert_eq!(small.len(), EOCD_LEN);
        assert_eq!(le32(&small, 0), EOCD_SIG);
        assert_eq!(le16(&small, 10), 3);
        assert_eq!(le32(&small, 12), 200);
        assert_eq!(le32(&small, 16), 1000);

        let wide = end_records(3, 200, WIDE);
        assert_eq!(wide.len(), EOCD64_LEN + LOCATOR_LEN + EOCD_LEN);
        assert_eq!(le32(&wide, 0), EOCD64_SIG);
        assert_eq!(le64(&wide, 48), WIDE);
        assert_eq!(le32(&wide, EOCD64_LEN), LOCATOR_SIG);
        assert_eq!(le64(&wide, EOCD64_LEN + 8), WIDE + 200);
        let end = EOCD64_LEN + LOCATOR_LEN;
        assert_eq!(le32(&wide, end), EOCD_SIG);
        assert_eq!(le32(&wide, end + 16), u32::MAX);
        assert_eq!(le32(&wide, end + 12), 200);
    }
}
