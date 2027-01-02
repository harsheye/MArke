// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Query syntax for global search (close to Everything):
//!
//! | Syntax | Meaning |
//! |---|---|
//! | `screenshots from last 5 days`, `videos in the past 3 months` | rolling modification window |
//! | `PDFs from last weekend`, `photos last week` | category and local modification date |
//! | `regex:^invoice`, `fuzzy:rprt` | filename pattern or explicit similar names |
//! | `report` | name match: as typed first, fuzzy (`rprt` finds report) only on request, see [`NameMatch`] |
//! | `'report` | as typed only (no similar results) |
//! | `docs\report` | last segment matches the name, the rest the containing folder |
//! | `ext:pdf`, `ext:pdf;docx`, `*.pdf` | extension |
//! | `size:>10mb`, `size:<1kb`, `size:1mb..10mb`, `size:large` | size (files only); `empty` `tiny` `small` `medium` `large` `huge` `gigantic` as in Everything |
//! | `dm:today`, `dm:yesterday`, `dm:thisweek`, `dm:thismonth`, `dm:thisyear` | modified date (local time; UI-language words also work, see `locales/core.yml`) |
//! | `dm:7d`, `dm:24h`, `dm:2w` | last N days / hours / weeks |
//! | `dm:2026`, `dm:2026-11`, `dm:2026-11-08`, `dm:>2026-01-01`, `dm:2026-01..2026-03` | date range |
//! | `*.*`, `report*`, `a*b`, `??.txt` | name patterns as in File Explorer: `*` any run of characters, `?` one character, the whole name ([`Wildcard`]) |
//! | `file:`, `folder:` | files only / folders only |
//! | `type:image`, `type:document;video` | file type ([`TypeFilter`]; `type:folder` is folders only) |
//! | `content:invoice`, `content:"due date"` | text inside files (this folder and subfolders only) |
//! | `tag:work`, `tag:work,"to do"` | any of these tags ([`crate::tags`]); two terms: both. The word for it in any language Arke has works too (`query.tag`) |
//!
//! Unknown `xxx:` is treated as part of the name. With filters but no name, results are
//! listed newest first. Quotes keep spaces inside one term. Pure computation, no file system
//! access.
//!
//! The search box's filter chips edit the text through [`set_facet`] and read it back with
//! [`type_state`] and friends, so the typed syntax and the chips are always one model.

use crate::filetype::{EXT_MAX, FileKind, ext_lowercase, kind_for_extension};
use crate::sort::{SearchColumn, SearchSort};
use crate::time::{civil_from_days, days_from_civil};
use crate::wildcard::{Wildcard, has_wildcard};

/// Clock for date parsing: current time and time zone (from the system in the app, fixed in tests).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Clock {
    /// Unix seconds.
    pub now: i64,
    /// Seconds local time is ahead of UTC (+28800 for UTC+8).
    pub utc_offset: i64,
}

/// Item type restriction from `file:` / `folder:`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Files only (also implied by a size filter).
    File,
    /// Folders only.
    Folder,
}

/// File type group for `type:` (and the Type chip).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TypeFilter {
    /// Folders.
    Folder,
    /// Documents: PDF, word processor, spreadsheet, slides and plain text.
    Document,
    /// Images.
    Image,
    /// Audio.
    Audio,
    /// Video.
    Video,
    /// Compressed archives and disk images.
    Archive,
    /// Source code, markup and config files.
    Code,
    /// Programs and installers.
    Executable,
}

impl TypeFilter {
    /// Every type, in chip order.
    pub const ALL: [Self; 8] = [
        Self::Folder,
        Self::Document,
        Self::Image,
        Self::Audio,
        Self::Video,
        Self::Archive,
        Self::Code,
        Self::Executable,
    ];

    /// Keyword written after `type:`.
    pub const fn keyword(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Document => "document",
            Self::Image => "image",
            Self::Audio => "audio",
            Self::Video => "video",
            Self::Archive => "archive",
            Self::Code => "code",
            Self::Executable => "app",
        }
    }

    fn parse(word: &str) -> Option<Self> {
        Some(match word {
            "folder" | "folders" | "dir" => Self::Folder,
            "document" | "documents" | "doc" | "docs" => Self::Document,
            "image" | "images" | "picture" | "pictures" | "pic" | "photo" => Self::Image,
            "audio" | "music" | "sound" => Self::Audio,
            "video" | "videos" | "movie" => Self::Video,
            "archive" | "archives" | "zip" | "compressed" => Self::Archive,
            "code" | "source" => Self::Code,
            "app" | "apps" | "exe" | "program" | "executable" => Self::Executable,
            _ => return None,
        })
    }

    /// Whether a file of this category belongs to the group (folders are checked separately).
    const fn has(self, kind: FileKind) -> bool {
        matches!(
            (self, kind),
            (
                Self::Document,
                FileKind::Pdf
                    | FileKind::Document
                    | FileKind::Spreadsheet
                    | FileKind::Presentation
                    | FileKind::Text
            ) | (Self::Image, FileKind::Image)
                | (Self::Audio, FileKind::Audio)
                | (Self::Video, FileKind::Video)
                | (Self::Archive, FileKind::Archive | FileKind::DiskImage)
                | (Self::Code, FileKind::Code)
                | (Self::Executable, FileKind::Executable)
        )
    }

    fn accepts(self, name: &str, is_dir: bool) -> bool {
        // macOS application bundles are directories in the index.
        if self == Self::Executable && is_dir {
            return name
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("app"));
        }
        if self == Self::Folder || is_dir {
            return self == Self::Folder && is_dir;
        }
        let ext = match name.rfind('.') {
            Some(at) if at > 0 => &name[at + 1..],
            _ => "",
        };
        let mut buf = [0; EXT_MAX];
        self.has(kind_for_extension(ext_lowercase(ext, &mut buf)))
    }
}

/// A bounded filename expression. Invalid expressions never match.
#[derive(Clone, Debug)]
pub struct FilenameRegex(String, Option<regex::Regex>);

impl PartialEq for FilenameRegex {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}
impl Eq for FilenameRegex {}

impl FilenameRegex {
    fn new(value: &str) -> Self {
        let pattern = value
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(value);
        let compiled = if pattern.is_empty() || pattern.len() > 2048 {
            None
        } else {
            regex::RegexBuilder::new(pattern)
                .case_insensitive(true)
                .size_limit(2_000_000)
                .dfa_size_limit(1_000_000)
                .build()
                .ok()
        };
        Self(pattern.to_owned(), compiled)
    }
}

/// Parsed global search input: name text plus filters (see the module docs).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    /// Name for fuzzy matching (may contain `folder\`).
    pub text: String,
    /// Extensions, lowercase without the dot.
    pub ext: Vec<String>,
    /// Size range in bytes, inclusive.
    pub size: Option<(u64, u64)>,
    /// Modified time [start, end) in Unix seconds.
    pub modified: Option<(i64, i64)>,
    /// Restrict to files or folders.
    pub kind: Option<Kind>,
    /// File type groups from `type:` (any of them).
    pub types: Vec<TypeFilter>,
    /// Text to find inside files (`content:`); may be empty while still being typed.
    pub content: Option<String>,
    /// Explorer-style name patterns (`*.*`, `a*b`, `x?`), compiled once by [`Self::parse`]; a
    /// name must match all of them. Filters like the rest: a walk applies them as it goes.
    pub globs: Vec<Wildcard>,
    /// Regular expressions applied to the complete filename including extension.
    pub patterns: Vec<FilenameRegex>,
    /// Explicitly include similar names even when some match exactly.
    pub fuzzy: bool,
    /// Containing folder selected by an English location phrase.
    pub location: Option<String>,
    /// Folder query terms that can match ancestors or the folder name.
    pub folder_context: Vec<String>,
    /// Names of tags: an item has one of each of these. Which items those are is only known to
    /// the list of tagged items, so whoever has it takes this out ([`std::mem::take`]) and searches
    /// among them; left in, nothing passes [`Self::accepts`].
    pub tags: Vec<Vec<String>>,
    /// How the name text matches (not part of the typed text; [`Self::parse`] gives
    /// [`NameMatch::Any`]).
    pub names: NameMatch,
    /// Which of the matches are listed when there are more than asked for (not part of the typed
    /// text either; [`Self::parse`] gives [`BestBy::Match`]).
    pub best: BestBy,
}

/// Which matches a search lists when there are more than it was asked for. Results put in the order
/// of a column have to be picked by it too: sorting the best matching ones by date afterwards
/// leaves out newer files that match no worse.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BestBy {
    /// How well the name matches; without a name (filters only) the newest.
    #[default]
    Match,
    /// The latest modified.
    Newest,
    /// The earliest modified.
    Oldest,
    /// The largest.
    Largest,
    /// The smallest.
    Smallest,
}

impl BestBy {
    /// Where an item comes among the matches, larger first; `None` for [`Self::Match`].
    /// `modified` is Unix seconds.
    #[inline]
    pub(crate) const fn place(self, modified: u32, size: u64) -> Option<u32> {
        match self {
            Self::Match => None,
            Self::Newest => Some(modified),
            Self::Oldest => Some(u32::MAX - modified),
            Self::Largest => Some(size_place(size)),
            Self::Smallest => Some(u32::MAX - size_place(size)),
        }
    }

    /// Whether the dates decide what is listed.
    pub const fn by_date(self) -> bool {
        matches!(self, Self::Newest | Self::Oldest)
    }

    /// Whether the sizes decide what is listed.
    pub const fn by_size(self) -> bool {
        matches!(self, Self::Largest | Self::Smallest)
    }
}

/// A size in 32 bits that orders as the sizes do: the bits of a positive float grow with it. Sizes
/// closer together than a float tells apart count as equal.
const fn size_place(size: u64) -> u32 {
    (size as f32).to_bits()
}

impl From<Option<SearchSort>> for BestBy {
    /// What to pick for results in the order of `sort`. Names and folders have no value to pick
    /// by in passing, so those order the best matches.
    fn from(sort: Option<SearchSort>) -> Self {
        match sort {
            Some(SearchSort {
                column: SearchColumn::Modified,
                ascending,
            }) => {
                if ascending {
                    Self::Oldest
                } else {
                    Self::Newest
                }
            }
            Some(SearchSort {
                column: SearchColumn::Size,
                ascending,
            }) => {
                if ascending {
                    Self::Smallest
                } else {
                    Self::Largest
                }
            }
            _ => Self::Match,
        }
    }
}

/// What a query wants beside its text: how names match, and which matches when there are too many.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    /// See [`Query::names`].
    pub names: NameMatch,
    /// See [`Query::best`].
    pub best: BestBy,
}

impl From<NameMatch> for Wanted {
    fn from(names: NameMatch) -> Self {
        Self {
            names,
            best: BestBy::Match,
        }
    }
}

/// How a search matches the name text (#396). Searches list the names that have the text as
/// typed ([`Self::Exact`]); the ones that only have its letters in order ([`Self::Similar`])
/// are looked for only when asked, or when nothing matches as typed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NameMatch {
    /// Fuzzy, exact matches included (Ctrl+T).
    #[default]
    Any,
    /// As typed: every term appears in the name as it was typed.
    Exact,
    /// Fuzzy matches that aren't [`Self::Exact`] ones.
    Similar,
}

/// Folder-and-file phrasing helpers for [`Query::parse`].
fn category_filter(term: &str) -> Option<&'static str> {
    match term.to_ascii_lowercase().as_str() {
        "pdf" | "pdfs" => Some("ext:pdf"),
        "zip" | "zips" => Some("ext:zip"),
        "txt" | "text" | "texts" => Some("ext:txt;md;markdown;rtf;log;text"),
        "spreadsheet" | "spreadsheets" | "excel" => Some("ext:xls;xlsx;xlsm;csv;ods;numbers"),
        "presentation" | "presentations" | "slides" | "powerpoint" => Some("ext:ppt;pptx;key;odp"),
        "app" | "apps" | "application" | "applications" | "program" | "programs" => {
            Some("type:app")
        }
        "code" => Some("type:code"),
        "picture" | "photo" | "image" | "photos" | "images" | "pictures" => Some("type:image"),
        "video" | "videos" | "movie" | "movies" => Some("type:video"),
        "document" | "documents" | "docs" => Some("type:document"),
        "song" | "songs" | "music" | "audio" => Some("type:audio"),
        "archive" | "archives" => Some("type:archive"),
        "file" | "files" => Some("file:"),
        "folder" | "folders" | "directory" | "directories" => Some("folder:"),
        _ => None,
    }
}

fn looks_like_file(term: &str) -> bool {
    if has_wildcard(term) {
        return true;
    }
    let clean = term.trim_matches('"');
    clean.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && (1..=10).contains(&ext.len())
            && ext.chars().all(|c| c.is_ascii_alphanumeric())
            && ext.chars().any(|c| c.is_ascii_alphabetic())
    })
}

fn is_folder_prep(term: &str) -> bool {
    matches!(
        term.to_ascii_lowercase().as_str(),
        "from" | "in" | "inside" | "within" | "under"
    )
}

fn is_determiner(term: &str) -> bool {
    matches!(
        term.to_ascii_lowercase().as_str(),
        "this" | "the" | "that" | "a" | "an" | "my"
    )
}

fn is_subject_connector(term: &str) -> bool {
    matches!(
        term.to_ascii_lowercase().as_str(),
        "about" | "named" | "called" | "containing" | "with" | "name" | "of" | "for"
    )
}

fn is_after_connector(term: &str) -> bool {
    matches!(
        term.to_ascii_lowercase().as_str(),
        "named" | "called" | "of"
    )
}

const DAY: i64 = 86_400;
const KB: u64 = 1024;

impl Query {
    /// Parses `input`; unrecognized `xxx:` tokens stay part of the name text.
    pub fn parse(input: &str, clock: Clock) -> Self {
        let mut q = Self::default();
        let mut text: Vec<&str> = Vec::new();
        let words = tokens(input);
        let mut i = 0;
        while i < words.len() {
            let token = words[i].1;
            if let Some((count, span)) = relative_phrase(&words[i..], clock) {
                q.modified = Some(span);
                i += count;
                continue;
            }
            if let Some(value) = token.strip_prefix("fuzzy:") {
                q.fuzzy = true;
                if !value.is_empty() {
                    text.push(value);
                }
            } else if !q.apply_filter(token, clock) {
                text.push(token);
            }
            i += 1;
        }
        // Parse complete phrases only, leaving quoted filenames and regex tokens intact.
        let mut j = 0;
        while j < text.len() {
            let word = text[j].to_ascii_lowercase();
            let next = text
                .get(j + 1)
                .map(|w| w.to_ascii_lowercase())
                .unwrap_or_default();
            if matches!(
                word.as_str(),
                "downloaded"
                    | "downlaoded"
                    | "downloded"
                    | "downlod"
                    | "downlaod"
                    | "airdropped"
                    | "airdroped"
                    | "airdroppd"
                    | "airdrop"
            ) && (text.len() > 1 || q.modified.is_some())
            {
                q.location = Some("downloads".into());
                text.remove(j);
                if j > 0 && text[j - 1].eq_ignore_ascii_case("I") {
                    j -= 1;
                    text.remove(j);
                }
            } else if q.modified.is_some()
                && matches!(
                    word.as_str(),
                    "modified" | "edited" | "updated" | "changed" | "saved"
                )
            {
                text.remove(j);
                if j > 0 && text[j - 1].eq_ignore_ascii_case("I") {
                    j -= 1;
                    text.remove(j);
                }
            } else if matches!(word.as_str(), "last" | "latest" | "newest" | "recent")
                && (text.len() > 1
                    || q.location.is_some()
                    || q.modified.is_some()
                    || !q.types.is_empty()
                    || !q.ext.is_empty())
            {
                text.remove(j);
            } else if matches!(word.as_str(), "stuff" | "things" | "items" | "everything")
                && (q.location.is_some()
                    || q.modified.is_some()
                    || !q.types.is_empty()
                    || !q.ext.is_empty())
            {
                text.remove(j);
            } else if matches!(word.as_str(), "in" | "from" | "on")
                && matches!(
                    next.as_str(),
                    "downloads" | "desktop" | "documents" | "movies" | "pictures" | "music"
                )
            {
                q.location = Some(next);
                text.drain(j..j + 2);
            } else if matches!(
                word.as_str(),
                "over" | "under" | "above" | "below" | "larger" | "bigger" | "smaller"
            ) {
                let at = j + 1 + usize::from(next == "than");
                let Some(number) = text.get(at) else { break };
                let unit = text.get(at + 1).filter(|u| {
                    matches!(u.to_ascii_lowercase().as_str(), "kb" | "mb" | "gb" | "tb")
                });
                let value = format!(
                    "{}{}{}",
                    if matches!(word.as_str(), "under" | "below" | "smaller") {
                        "<"
                    } else {
                        ">"
                    },
                    number,
                    unit.copied().unwrap_or("")
                );
                if let Some(range) = parse_size_filter(&value) {
                    q.size = Some(range);
                    text.drain(j..at + 1 + usize::from(unit.is_some()));
                } else {
                    j += 1;
                }
            } else {
                j += 1;
            }
        }
        // Preserve a bare name such as "Valor". Interpret type nouns with a
        // subject, including "zip file about valor" and "valor dist folder".
        let mut terms = text.as_slice();
        while terms.len() > 1 || (q.modified.is_some() && !terms.is_empty()) {
            let Some((first, tail)) = terms.split_first() else {
                break;
            };
            if !matches!(
                first.to_ascii_lowercase().as_str(),
                "show"
                    | "me"
                    | "find"
                    | "get"
                    | "give"
                    | "bring"
                    | "fetch"
                    | "open"
                    | "pull"
                    | "locate"
                    | "please"
                    | "my"
                    | "all"
                    | "the"
                    | "a"
                    | "an"
                    | "search"
                    | "for"
            ) {
                break;
            }
            terms = tail;
        }
        if q.try_folder_scope(terms, clock) {
            if q.size.is_some() && q.kind.is_none() {
                q.kind = Some(Kind::File);
            }
            return q;
        }
        if terms
            .iter()
            .any(|word| category_filter(word) == Some("folder:"))
        {
            q.kind = Some(Kind::Folder);
            text = terms
                .iter()
                .copied()
                .filter(|word| {
                    category_filter(word) != Some("folder:")
                        && !matches!(
                            word.to_ascii_lowercase().as_str(),
                            "named"
                                | "called"
                                | "inside"
                                | "under"
                                | "within"
                                | "in"
                                | "about"
                                | "containing"
                        )
                })
                .collect();
        } else {
            // Support both “PDF files named assignment” and “my assignment PDF”.
            // Keep the subject even when no type noun follows a request prefix.
            let mut subject = terms;
            let mut filter = terms.first().and_then(|word| category_filter(word));
            if filter.is_some() {
                subject = &terms[1..];
                if filter == Some("file:")
                    && let Some(specific) = subject.first().and_then(|word| category_filter(word))
                {
                    filter = Some(specific);
                    subject = &subject[1..];
                }
            } else if let Some(suffix) = terms.last().and_then(|word| category_filter(word)) {
                filter = Some(suffix);
                subject = &terms[..terms.len() - 1];
                if suffix == "file:"
                    && let Some(specific) = subject.last().and_then(|word| category_filter(word))
                {
                    filter = Some(specific);
                    subject = &subject[..subject.len() - 1];
                }
            }
            if let Some(filter) = filter {
                q.apply_filter(filter, clock);
                while let Some((word, rest)) = subject.split_first() {
                    if !is_subject_connector(word)
                        && !is_determiner(word)
                        && category_filter(word) != Some("file:")
                    {
                        break;
                    }
                    subject = rest;
                }
            }
            text = subject.to_vec();
        }
        if q.kind == Some(Kind::Folder)
            && text.len() > 1
            && text.iter().all(|w| {
                w.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
            })
        {
            q.folder_context = text.iter().map(|w| w.to_lowercase()).collect();
            text.clear();
        }
        for word in &mut text {
            match word.to_ascii_lowercase().as_str() {
                "screenshots" | "screenshos" | "screensht" | "screenshts" | "screnshot"
                | "screnshots" | "screensot" | "screensots" | "screeshot" | "screeshots" => {
                    *word = "screenshot";
                }
                "vidoe" | "vidoes" | "vedio" | "vedios" => {
                    q.types.push(TypeFilter::Video);
                    *word = "";
                }
                "documets" | "docuemnts" | "documnts" => {
                    q.types.push(TypeFilter::Document);
                    *word = "";
                }
                _ => {}
            }
        }
        text.retain(|w| !w.is_empty());
        q.text = text.join(" ");
        // Size only makes sense for files (folder sizes are not in the listing).
        if q.size.is_some() && q.kind.is_none() {
            q.kind = Some(Kind::File);
        }
        q
    }

    /// Parses prepositional folder scopes such as `"get me file from this folder valor.dmg rusti"`
    /// or `"valor.dmg from rusti folder"` into folder + filename (`folder\file`) without forcing
    /// [`Kind::Folder`].
    fn try_folder_scope(&mut self, terms: &[&str], clock: Clock) -> bool {
        let Some(prep_idx) = terms.iter().position(|w| is_folder_prep(w)) else {
            return false;
        };
        if terms[..prep_idx]
            .iter()
            .any(|w| category_filter(w) == Some("folder:"))
        {
            return false;
        }
        let Some(rel_folder_idx) = terms[prep_idx + 1..]
            .iter()
            .position(|w| category_filter(w) == Some("folder:"))
        else {
            return false;
        };
        let folder_idx = prep_idx + 1 + rel_folder_idx;
        let before = &terms[..prep_idx];
        let between = &terms[prep_idx + 1..folder_idx];
        let after = &terms[folder_idx + 1..];
        let has_determiner = between.iter().any(|w| is_determiner(w));
        let has_file_cue = before
            .iter()
            .any(|w| category_filter(w).is_some() || looks_like_file(w))
            || self.kind == Some(Kind::File)
            || !self.ext.is_empty()
            || !self.types.is_empty();
        if prep_idx == 0 && !(has_determiner || between.is_empty()) {
            return false;
        }
        if prep_idx > 0 && !has_file_cue && !(between.is_empty() || has_determiner) {
            return false;
        }

        let mut before_names = Vec::new();
        for &word in before {
            if let Some(filter) = category_filter(word) {
                self.apply_filter(filter, clock);
            } else if !is_subject_connector(word) {
                before_names.push(word);
            }
        }
        let between_folder: Vec<&str> = between
            .iter()
            .copied()
            .filter(|w| !is_determiner(w))
            .collect();
        let after_terms: Vec<&str> = after
            .iter()
            .copied()
            .filter(|w| !is_after_connector(w))
            .collect();

        let (file_terms, folder_terms): (Vec<&str>, Vec<&str>) = if !between_folder.is_empty() {
            let mut files = before_names;
            files.extend(after_terms);
            (files, between_folder)
        } else if !before_names.is_empty() {
            (before_names, after_terms)
        } else if after_terms.len() >= 2 {
            let file_positions: Vec<usize> = after_terms
                .iter()
                .enumerate()
                .filter_map(|(i, w)| looks_like_file(w).then_some(i))
                .collect();
            if file_positions.len() == 1 {
                let idx = file_positions[0];
                let folders = after_terms
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != idx)
                    .map(|(_, &w)| w)
                    .collect();
                (vec![after_terms[idx]], folders)
            } else if has_determiner {
                (vec![after_terms[0]], after_terms[1..].to_vec())
            } else {
                (after_terms[1..].to_vec(), vec![after_terms[0]])
            }
        } else if let Some(&single) = after_terms.first() {
            if !looks_like_file(single) && (!self.ext.is_empty() || !self.types.is_empty()) {
                (Vec::new(), vec![single])
            } else {
                (vec![single], Vec::new())
            }
        } else {
            (Vec::new(), Vec::new())
        };

        if self.kind.is_none() && self.types.is_empty() {
            self.kind = Some(Kind::File);
        }
        if !file_terms.is_empty() && !folder_terms.is_empty() {
            self.text = format!("{}\\{}", folder_terms.join(" "), file_terms.join(" "));
        } else if !file_terms.is_empty() {
            self.text = file_terms.join(" ");
        } else if !folder_terms.is_empty() {
            self.location = Some(folder_terms.join(" "));
        }
        true
    }

    /// Whether any filter (extension, size, date, kind, type, wildcard name) is set. Content
    /// search (`content:`) is not one of them; see [`Self::content_needle`].
    pub const fn has_filters(&self) -> bool {
        self.location.is_some()
            || !self.folder_context.is_empty()
            || !self.ext.is_empty()
            || self.size.is_some()
            || self.modified.is_some()
            || self.kind.is_some()
            || !self.types.is_empty()
            || !self.globs.is_empty()
            || !self.patterns.is_empty()
            || !self.tags.is_empty()
    }

    /// Text to search for inside files: `content:` with something after it.
    pub fn content_needle(&self) -> Option<&str> {
        self.content.as_deref().filter(|c| !c.trim().is_empty())
    }

    /// No name text, no filters and no content text; searching it returns no hits.
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && !self.has_filters() && self.content_needle().is_none()
    }

    /// Same filters and content text (everything except the name text).
    pub fn same_filters(&self, other: &Self) -> bool {
        self.folder_context == other.folder_context
            && self.location == other.location
            && self.ext == other.ext
            && self.size == other.size
            && self.modified == other.modified
            && self.kind == other.kind
            && self.types == other.types
            && self.globs == other.globs
            && self.patterns == other.patterns
            && self.tags == other.tags
            && self.content_needle() == other.content_needle()
    }

    /// Apply folder context before ranking or truncating the result set.
    pub fn context_matches(&self, path: &std::path::Path) -> bool {
        if self.folder_context.is_empty() {
            return true;
        }
        // A match must describe the leaf too, otherwise every descendant
        // below a matching directory would also appear.
        let Some(leaf) = path.file_name() else {
            return false;
        };
        let leaf = leaf.to_string_lossy().to_lowercase();
        if !self.folder_context.iter().any(|word| leaf.contains(word)) {
            return false;
        }
        let lower = path.to_string_lossy().to_lowercase();
        self.folder_context.iter().all(|word| lower.contains(word))
    }

    /// Match an ancestor exactly, including when the indexed root is Downloads.
    pub fn accepts_parent(&self, path: &std::path::Path) -> bool {
        self.location.as_ref().is_none_or(|folder| {
            path.components()
                .any(|part| part.as_os_str().eq_ignore_ascii_case(folder.as_str()))
        })
    }

    /// Whether an item passes the filters (fuzzy name matching not included). `modified` is
    /// Unix seconds, 0 if unknown.
    pub fn accepts(&self, name: &str, is_dir: bool, size: u64, modified: i64) -> bool {
        match self.kind {
            Some(Kind::File) if is_dir => return false,
            Some(Kind::Folder) if !is_dir => return false,
            _ => {}
        }
        if !self
            .patterns
            .iter()
            .all(|p| p.1.as_ref().is_some_and(|re| re.is_match(name)))
        {
            return false;
        }
        if !self.tags.is_empty() || !self.globs.iter().all(|g| g.is_match(name)) {
            return false;
        }
        if !self.ext.is_empty() {
            let ext = match name.rfind('.') {
                Some(at) if at > 0 && !is_dir => &name[at + 1..],
                _ => return false,
            };
            if !self.ext.iter().any(|e| e.eq_ignore_ascii_case(ext)) {
                return false;
            }
        }
        if let Some((lo, hi)) = self.size
            && !(lo..=hi).contains(&size)
        {
            return false;
        }
        if let Some((lo, hi)) = self.modified
            && (modified == 0 || !(lo..hi).contains(&modified))
        {
            return false;
        }
        if !self.types.is_empty() && !self.types.iter().any(|t| t.accepts(name, is_dir)) {
            return false;
        }
        // Folders have no contents to search.
        !(is_dir && self.content_needle().is_some())
    }

    /// Show a useful error while a regular expression is incomplete.
    pub fn invalid_regex(&self) -> bool {
        self.patterns.iter().any(|p| p.1.is_none())
    }

    fn apply_filter(&mut self, token: &str, clock: Clock) -> bool {
        if let Some(names) = tag_names(token) {
            // Nothing typed after it yet: no filter.
            if !names.is_empty() {
                self.tags.push(names);
            }
            return true;
        }
        // *.pdf
        if let Some(ext) = token.strip_prefix("*.")
            && !ext.is_empty()
            && !ext.contains(['*', '?', '.', '\\', '/'])
        {
            self.ext.push(ext.to_lowercase());
            return true;
        }
        // Other wildcard names as File Explorer has them (`*.*`, `report*`, `a*b`, `??.txt`),
        // not paths, quoted terms or `key:value` terms.
        if has_wildcard(token) && !token.contains([':', '\\', '/', '"']) {
            self.globs.push(Wildcard::new(token));
            return true;
        }
        let Some((key, value)) = token.split_once(':') else {
            return false;
        };
        match key.to_ascii_lowercase().as_str() {
            "regex" | "re" => {
                self.patterns.push(FilenameRegex::new(value));
                true
            }
            "ext" if !value.is_empty() => {
                self.ext.extend(
                    value
                        .split([';', ','])
                        .map(|e| e.trim_start_matches('.').to_lowercase())
                        .filter(|e| !e.is_empty()),
                );
                true
            }
            "size" => match parse_size_filter(value) {
                Some(range) => {
                    self.size = Some(range);
                    true
                }
                None => false,
            },
            "dm" | "datemodified" => match parse_date_filter(value, clock) {
                Some(range) => {
                    self.modified = Some(range);
                    true
                }
                None => false,
            },
            "file" if value.is_empty() => {
                self.kind = Some(Kind::File);
                true
            }
            "folder" if value.is_empty() => {
                self.kind = Some(Kind::Folder);
                true
            }
            "type" if !value.is_empty() => {
                let types: Option<Vec<TypeFilter>> = value
                    .split([';', ','])
                    .filter(|t| !t.is_empty())
                    .map(|t| TypeFilter::parse(&t.to_ascii_lowercase()))
                    .collect();
                match types {
                    Some(types) if !types.is_empty() => {
                        self.types.extend(types);
                        true
                    }
                    _ => false,
                }
            }
            "content" => {
                self.content = Some(value.replace('"', ""));
                true
            }
            _ => false,
        }
    }
}

// ───────────────────────── Tags ─────────────────────────

/// Whether `word` is "tag" as a search has it: in English, or in any language Arke has
/// (`query.tag` in `locales/core.yml`, comma-separated alternatives), so a search written down in
/// one works after another was chosen.
fn is_tag_word(word: &str) -> bool {
    static WORDS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let words = WORDS.get_or_init(|| {
        let mut words = vec![String::from("tag")];
        for locale in rust_i18n::available_locales!() {
            let local = rust_i18n::t!("query.tag", locale = &locale);
            words.extend(local.split(',').map(|word| word.trim().to_lowercase()));
        }
        words
    });
    let word = word.to_lowercase();
    words.contains(&word)
}

/// The names in a `tag:` term, as an input method may have typed its colon and commas too; `None`
/// for another term.
fn tag_names(token: &str) -> Option<Vec<String>> {
    let (word, names) = token.split_once([':', '：'])?;
    if !is_tag_word(word) {
        return None;
    }
    let mut quoted = false;
    let names = names.split(|c| {
        quoted ^= c == '"';
        !quoted && matches!(c, ',' | '，')
    });
    Some(
        names
            .map(|name| name.replace('"', "").trim().to_owned())
            .filter(|name| !name.is_empty())
            .collect(),
    )
}

/// The term that finds what has any of the tags called `names`, with `word` for "tag" in the
/// interface's language.
#[must_use]
pub fn tag_term<'a>(word: &str, names: impl IntoIterator<Item = &'a str>) -> String {
    let names: Vec<String> = names
        .into_iter()
        .map(|name| {
            if name.contains(|c: char| c.is_whitespace() || c == '，') {
                format!("\"{name}\"")
            } else {
                name.to_owned()
            }
        })
        .collect();
    format!("{word}:{}", names.join(","))
}

/// Whether the text has a `tag:` term with a name in it. Asked as rows are drawn: a text with no
/// colon is told apart at once.
#[must_use]
pub fn has_tag_term(input: &str) -> bool {
    input.contains([':', '：'])
        && tokens(input)
            .iter()
            .any(|(_, token)| tag_term_names(token).is_some())
}

/// The names a `tag:` term asks for (any of them); `None` for another term.
#[must_use]
pub fn tag_term_names(term: &str) -> Option<Vec<String>> {
    tag_names(term).filter(|names| !names.is_empty())
}

// ───────────────────────── Terms and chips ─────────────────────────

/// Splits input into terms at whitespace outside double quotes; each with its byte offset.
fn tokens(input: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = None;
    let mut quoted = false;
    for (at, ch) in input.char_indices() {
        if ch == '"' {
            quoted = !quoted;
        }
        if ch.is_whitespace() && !quoted {
            if let Some(s) = start.take() {
                out.push((s, &input[s..at]));
            }
        } else if start.is_none() {
            start = Some(at);
        }
    }
    if let Some(s) = start {
        out.push((s, &input[s..]));
    }
    out
}

/// Which chip a term belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Facet {
    /// `type:`, `folder:`, `file:`, `ext:`, `*.x`.
    Type,
    /// `size:`.
    Size,
    /// `dm:`.
    Date,
    /// `content:`.
    Content,
    /// `tag:`. It has no chip in the panel: the tags' own list and menu are where it is chosen.
    Tag,
}

/// The facet of one term, `None` for name text (anything not recognized as a filter).
fn facet_of(token: &str) -> Option<Facet> {
    if tag_names(token).is_some() {
        return Some(Facet::Tag);
    }
    let mut q = Query::default();
    if token
        .split_once(':')
        .is_some_and(|(key, _)| key.eq_ignore_ascii_case("regex") || key.eq_ignore_ascii_case("re"))
    {
        return None;
    }
    if !q.apply_filter(token, Clock::default()) || !q.globs.is_empty() {
        // A wildcard name has no chip: it stays in the text, where it is typed.
        return None;
    }
    Some(if q.size.is_some() {
        Facet::Size
    } else if q.modified.is_some() {
        Facet::Date
    } else if q.content.is_some() {
        Facet::Content
    } else {
        Facet::Type
    })
}

/// Size chip presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizePreset {
    /// Over 1 MB.
    Over1Mb,
    /// Over 100 MB.
    Over100Mb,
    /// Over 1 GB.
    Over1Gb,
    /// Empty files.
    Empty,
}

impl SizePreset {
    /// Every preset, in chip order.
    pub const ALL: [Self; 4] = [Self::Over1Mb, Self::Over100Mb, Self::Over1Gb, Self::Empty];

    /// The term the chip writes.
    pub const fn term(self) -> &'static str {
        match self {
            Self::Over1Mb => "size:>1mb",
            Self::Over100Mb => "size:>100mb",
            Self::Over1Gb => "size:>1gb",
            Self::Empty => "size:empty",
        }
    }
}

/// Date modified chip presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DatePreset {
    /// Today.
    Today,
    /// This week (from Monday).
    ThisWeek,
    /// This month.
    ThisMonth,
    /// This year.
    ThisYear,
}

impl DatePreset {
    /// Every preset, in chip order.
    pub const ALL: [Self; 4] = [Self::Today, Self::ThisWeek, Self::ThisMonth, Self::ThisYear];

    /// The term the chip writes.
    pub const fn term(self) -> &'static str {
        match self {
            Self::Today => "dm:today",
            Self::ThisWeek => "dm:thisweek",
            Self::ThisMonth => "dm:thismonth",
            Self::ThisYear => "dm:thisyear",
        }
    }
}

/// What a chip shows for the current text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FacetState<T> {
    /// No term for this facet.
    Off,
    /// Exactly one of the presets.
    Preset(T),
    /// Something else typed by hand (the raw terms, shown as the chip label).
    Custom(String),
}

/// Terms of one facet in `input`, in order.
fn facet_terms(input: &str, facet: Facet) -> Vec<&str> {
    tokens(input)
        .into_iter()
        .filter(|(_, t)| facet_of(t) == Some(facet))
        .map(|(_, t)| t)
        .collect()
}

fn state_of<T: Copy>(terms: &[&str], found: Option<T>) -> FacetState<T> {
    match (terms, found) {
        ([], _) => FacetState::Off,
        ([_], Some(preset)) => FacetState::Preset(preset),
        _ => FacetState::Custom(terms.join(" ")),
    }
}

/// Type chip state: a single `type:x` (or `folder:`) is that preset.
pub fn type_state(input: &str) -> FacetState<TypeFilter> {
    let terms = facet_terms(input, Facet::Type);
    let found = match terms.as_slice() {
        [term] => {
            let q = Query::parse(term, Clock::default());
            match (q.types.as_slice(), q.kind, q.ext.is_empty()) {
                ([t], None, true) => Some(*t),
                ([], Some(Kind::Folder), true) => Some(TypeFilter::Folder),
                _ => None,
            }
        }
        _ => None,
    };
    state_of(&terms, found)
}

/// Size chip state: a term with the same range as a preset (`size:>1MB` too) is that preset.
pub fn size_state(input: &str) -> FacetState<SizePreset> {
    let terms = facet_terms(input, Facet::Size);
    let found = match terms.as_slice() {
        [term] => {
            let size = Query::parse(term, Clock::default()).size;
            SizePreset::ALL
                .into_iter()
                .find(|p| Query::parse(p.term(), Clock::default()).size == size)
        }
        _ => None,
    };
    state_of(&terms, found)
}

/// Date chip state: a term with the same range as a preset (UI-language words too) is that
/// preset.
pub fn date_state(input: &str, clock: Clock) -> FacetState<DatePreset> {
    let terms = facet_terms(input, Facet::Date);
    let found = match terms.as_slice() {
        [term] => {
            let range = Query::parse(term, clock).modified;
            DatePreset::ALL
                .into_iter()
                .find(|p| Query::parse(p.term(), clock).modified == range)
        }
        _ => None,
    };
    state_of(&terms, found)
}

/// Replaces every term of `facet` with `term` (or just removes them with `None`). Other text
/// keeps its order; the new term goes where the first old one was, or at the end.
pub fn set_facet(input: &str, facet: Facet, term: Option<&str>) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut placed = false;
    for (_, token) in tokens(input) {
        if facet_of(token) == Some(facet) {
            if !placed && let Some(term) = term {
                out.push(term);
            }
            placed = true;
        } else {
            out.push(token);
        }
    }
    if !placed && let Some(term) = term {
        out.push(term);
    }
    out.join(" ")
}

/// Whether the text has a `content:` term (the "search in file contents" chip is on).
pub fn has_content_term(input: &str) -> bool {
    !facet_terms(input, Facet::Content).is_empty()
}

/// Turns content search on or off. On: the name text moves into one `content:"…"` term (an
/// empty `content:""` when there is no text, ready to type into). Off: the content text becomes
/// name text again. Filters stay.
pub fn set_content_search(input: &str, on: bool) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut words: Vec<String> = Vec::new();
    for (_, token) in tokens(input) {
        match facet_of(token) {
            Some(Facet::Content) => {
                let value = token
                    .split_once(':')
                    .map_or("", |(_, v)| v)
                    .replace('"', "");
                if !value.trim().is_empty() {
                    words.push(value.trim().to_string());
                }
            }
            Some(_) => out.push(token.to_string()),
            None => words.push(token.to_string()),
        }
    }
    let text = words.join(" ");
    if on {
        out.push(format!("content:\"{text}\""));
    } else if !text.is_empty() {
        out.push(text);
    }
    out.join(" ")
}

/// The conditions in `input` (Type, Size, Date and Tag terms, which the search box shows as tokens), in
/// order, and the text left. `finished_only`: a term still being typed (the last one, with nothing
/// after it) stays in the text, and the text keeps its own spacing, less the space after each term
/// taken; otherwise every condition is taken and the text is trimmed. `content:` stays in the
/// text, where it is typed.
pub fn take_conditions(input: &str, finished_only: bool) -> (Vec<String>, String) {
    let found = tokens(input);
    let open_end = !input.ends_with(char::is_whitespace);
    let mut terms = Vec::new();
    let mut rest = String::with_capacity(input.len());
    let mut from = 0;
    for (i, &(at, token)) in found.iter().enumerate() {
        // A quote still open (`tag:"to `) is a name still being typed, space and all.
        let unclosed = token.matches('"').count() % 2 == 1;
        let typing = finished_only && (open_end || unclosed) && i + 1 == found.len();
        let condition = matches!(
            facet_of(token),
            Some(Facet::Type | Facet::Size | Facet::Date | Facet::Tag)
        );
        if !condition || typing {
            continue;
        }
        rest.push_str(&input[from..at]);
        terms.push(token.to_owned());
        let end = at + token.len();
        from = input[end..]
            .chars()
            .next()
            .filter(|c| c.is_whitespace())
            .map_or(end, |c| end + c.len_utf8());
    }
    rest.push_str(&input[from..]);
    if !finished_only {
        rest = rest.trim().to_owned();
    }
    (terms, rest)
}

/// The query of conditions `terms` and the text typed with them, as one search box text: the
/// conditions first, the text as typed.
pub fn join_conditions(terms: &[String], text: &str) -> String {
    let mut out = terms.join(" ");
    if !text.is_empty() {
        if !out.is_empty() && !text.starts_with(char::is_whitespace) {
            out.push(' ');
        }
        out.push_str(text);
    }
    out
}

/// Input without any `content:` term (for "This PC", which can't search contents).
pub fn without_content(input: &str) -> String {
    set_facet(input, Facet::Content, None)
}

// ───────────────────────── Size ─────────────────────────

fn parse_size(s: &str) -> Option<u64> {
    let s = s.trim().to_ascii_lowercase();
    let digits_end = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(s.len());
    let (num, unit) = s.split_at(digits_end);
    let num: f64 = num.parse().ok()?;
    let mult = match unit {
        "" | "b" => 1,
        "k" | "kb" => KB,
        "m" | "mb" => KB * KB,
        "g" | "gb" => KB * KB * KB,
        "t" | "tb" => KB * KB * KB * KB,
        _ => return None,
    };
    let bytes = (num * mult as f64) as u64;
    Some(bytes)
}

/// Size filter -> [min, max] inclusive.
fn parse_size_filter(value: &str) -> Option<(u64, u64)> {
    let named = match value.to_ascii_lowercase().as_str() {
        "empty" => Some((0, 0)),
        "tiny" => Some((1, 10 * KB)),
        "small" => Some((10 * KB + 1, 100 * KB)),
        "medium" => Some((100 * KB + 1, KB * KB)),
        "large" => Some((KB * KB + 1, 16 * KB * KB)),
        "huge" => Some((16 * KB * KB + 1, 128 * KB * KB)),
        "gigantic" => Some((128 * KB * KB + 1, u64::MAX)),
        _ => None,
    };
    if named.is_some() {
        return named;
    }
    if let Some((a, b)) = value.split_once("..") {
        return Some((parse_size(a)?, parse_size(b)?));
    }
    if let Some(v) = value.strip_prefix(">=") {
        return Some((parse_size(v)?, u64::MAX));
    }
    if let Some(v) = value.strip_prefix("<=") {
        return Some((0, parse_size(v)?));
    }
    if let Some(v) = value.strip_prefix('>') {
        return Some((parse_size(v)?.saturating_add(1), u64::MAX));
    }
    if let Some(v) = value.strip_prefix('<') {
        return Some((0, parse_size(v)?.checked_sub(1)?));
    }
    let v = parse_size(value.strip_prefix('=').unwrap_or(value))?;
    Some((v, v))
}

// ───────────────────────── Dates ─────────────────────────

/// Recognize complete date phrases and leave quoted filename text alone.
fn relative_phrase(words: &[(usize, &str)], clock: Clock) -> Option<(usize, (i64, i64))> {
    let mut prefix = 0;
    if matches!(
        words[0].1.to_ascii_lowercase().as_str(),
        "from" | "in" | "within" | "over" | "during"
    ) {
        prefix += 1;
    }
    if words.get(prefix)?.1.eq_ignore_ascii_case("the") {
        prefix += 1;
    }
    let word = words.get(prefix)?.1.to_ascii_lowercase();
    if matches!(word.as_str(), "last" | "past") {
        let count = words.get(prefix + 1)?.1.to_ascii_lowercase();
        let number = match count.as_str() {
            "a" | "an" | "one" => Some(1),
            "two" => Some(2),
            "three" => Some(3),
            "four" => Some(4),
            "five" => Some(5),
            "six" => Some(6),
            "seven" => Some(7),
            "eight" => Some(8),
            "nine" => Some(9),
            "ten" => Some(10),
            "eleven" => Some(11),
            "twelve" => Some(12),
            _ => count.parse::<u32>().ok(),
        };
        if let Some(n) = number {
            let unit = words.get(prefix + 2)?.1.to_ascii_lowercase();
            return Some((prefix + 3, rolling_span(n, &unit, clock)?));
        }
        if word == "past" || matches!(count.as_str(), "hour" | "day" | "minute") {
            return Some((prefix + 2, rolling_span(1, &count, clock)?));
        }
    }
    let (len, key) = match word.as_str() {
        "today" | "yesterday" => (1, word),
        "last" | "this" => {
            let unit = words.get(prefix + 1)?.1.to_ascii_lowercase();
            if !matches!(unit.as_str(), "week" | "month" | "year" | "weekend") {
                return None;
            }
            (2, word + &unit)
        }
        _ => return None,
    };
    Some((prefix + len, parse_date_span(&key, clock)?))
}

// Count back from the current instant. Calendar units keep the local time
// and clamp to the last valid day, e.g. March 31 minus one month.
fn rolling_span(n: u32, unit: &str, clock: Clock) -> Option<(i64, i64)> {
    if n == 0 {
        return None;
    }
    let n = i64::from(n);
    let start = match unit {
        "minute" | "minutes" | "min" | "mins" => clock.now.checked_sub(n * 60)?,
        "hour" | "hours" | "hr" | "hrs" => clock.now.checked_sub(n * 3600)?,
        "day" | "days" => clock.now.checked_sub(n * DAY)?,
        "week" | "weeks" | "wk" | "wks" => clock.now.checked_sub(n * 7 * DAY)?,
        "month" | "months" | "year" | "years" => {
            let local = clock.now.checked_add(clock.utc_offset)?;
            let (year, month, day) = civil_from_days(local.div_euclid(DAY));
            let months = if unit.starts_with("year") { n * 12 } else { n };
            let target = year * 12 + month - 1 - months;
            let y = target.div_euclid(12);
            let m = target.rem_euclid(12) + 1;
            let first = days_from_civil(y, m, 1);
            let next = days_from_civil(y + i64::from(m == 12), m % 12 + 1, 1);
            (first + day.min(next - first) - 1)
                .checked_mul(DAY)?
                .checked_add(local.rem_euclid(DAY))?
                .checked_sub(clock.utc_offset)?
        }
        _ => return None,
    };
    Some((start, clock.now.checked_add(1)?))
}

fn date_word(s: &str) -> String {
    const WORDS: [&str; 5] = ["today", "yesterday", "thisweek", "thismonth", "thisyear"];
    for word in WORDS {
        let local = rust_i18n::t!(format!("query.dm.{word}"));
        if local.split(',').any(|w| w.trim() == s) {
            return word.to_string();
        }
    }
    s.to_string()
}

/// One date term -> [start, end) in Unix seconds.
fn parse_date_span(s: &str, clock: Clock) -> Option<(i64, i64)> {
    let local_day = (clock.now + clock.utc_offset).div_euclid(DAY);
    // Unix seconds at local midnight of a day.
    let start = |day: i64| day * DAY - clock.utc_offset;
    let (y, m, _) = civil_from_days(local_day);
    let word = date_word(&s.to_lowercase());
    let span = match word.as_str() {
        "today" => (start(local_day), start(local_day + 1)),
        "yesterday" => (start(local_day - 1), start(local_day)),
        "lastweek" | "lastweekend" | "thisweekend" => {
            let monday = local_day - (local_day + 3).rem_euclid(7);
            match word.as_str() {
                "lastweek" => (start(monday - 7), start(monday)),
                "lastweekend" => (start(monday - 2), start(monday)),
                _ => (start(monday + 5), start(monday + 7)),
            }
        }
        "lastmonth" => {
            let (py, pm) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
            (
                start(days_from_civil(py, pm, 1)),
                start(days_from_civil(y, m, 1)),
            )
        }
        "lastyear" => (
            start(days_from_civil(y - 1, 1, 1)),
            start(days_from_civil(y, 1, 1)),
        ),
        "thisweek" => {
            // Weeks start on Monday (1970-01-01 was a Thursday).
            let monday = local_day - (local_day + 3).rem_euclid(7);
            (start(monday), start(monday + 7))
        }
        "thismonth" => {
            let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            (
                start(days_from_civil(y, m, 1)),
                start(days_from_civil(ny, nm, 1)),
            )
        }
        "thisyear" => (
            start(days_from_civil(y, 1, 1)),
            start(days_from_civil(y + 1, 1, 1)),
        ),
        other => {
            // 7d, 24h, 2w: a recent period.
            let unit = match other.chars().last()? {
                'd' => DAY,
                'h' => 3600,
                'w' => 7 * DAY,
                _ => return parse_calendar(other, start),
            };
            let n: i64 = other[..other.len() - 1].parse().ok()?;
            (clock.now - n * unit, i64::MAX)
        }
    };
    Some(span)
}

/// 2026, 2026-11, 2026-11-08 (`/` and `.` also accepted).
fn parse_calendar(s: &str, start: impl Fn(i64) -> i64) -> Option<(i64, i64)> {
    let parts: Vec<i64> = s
        .split(['-', '/', '.'])
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    match parts.as_slice() {
        [y] if *y >= 1970 => Some((
            start(days_from_civil(*y, 1, 1)),
            start(days_from_civil(y + 1, 1, 1)),
        )),
        [y, m] if (1..=12).contains(m) => {
            let (ny, nm) = if *m == 12 { (y + 1, 1) } else { (*y, m + 1) };
            Some((
                start(days_from_civil(*y, *m, 1)),
                start(days_from_civil(ny, nm, 1)),
            ))
        }
        [y, m, d] if (1..=12).contains(m) && (1..=31).contains(d) => {
            let day = days_from_civil(*y, *m, *d);
            Some((start(day), start(day + 1)))
        }
        _ => None,
    }
}

fn parse_date_filter(value: &str, clock: Clock) -> Option<(i64, i64)> {
    if let Some((a, b)) = value.split_once("..") {
        return Some((parse_date_span(a, clock)?.0, parse_date_span(b, clock)?.1));
    }
    if let Some(v) = value.strip_prefix(">=") {
        return Some((parse_date_span(v, clock)?.0, i64::MAX));
    }
    if let Some(v) = value.strip_prefix("<=") {
        return Some((i64::MIN, parse_date_span(v, clock)?.1));
    }
    if let Some(v) = value.strip_prefix('>') {
        return Some((parse_date_span(v, clock)?.1, i64::MAX));
    }
    if let Some(v) = value.strip_prefix('<') {
        return Some((i64::MIN, parse_date_span(v, clock)?.0));
    }
    parse_date_span(value.strip_prefix('=').unwrap_or(value), clock)
}

// ───────────────────────── Exact and similar ─────────────────────────

/// A term with no marks of its own (`!` `^` `'` `$`, or a `\` escaping one): fuzzy unless made a
/// substring.
fn is_plain(term: &str) -> bool {
    !term.starts_with(['!', '^', '\'', '\\']) && !term.ends_with('$')
}

/// Name text for [`NameMatch::Exact`]: every plain term becomes a substring term (`'term`), so a
/// name matches only when it contains each term as typed. Marked terms keep their meaning.
pub fn exact_text(text: &str) -> String {
    let terms: Vec<String> = text
        .split_whitespace()
        .map(|term| {
            if is_plain(term) {
                format!("'{term}")
            } else {
                term.to_string()
            }
        })
        .collect();
    terms.join(" ")
}

/// Name text for fuzzy matching ([`NameMatch::Any`] and [`NameMatch::Similar`]): plain ASCII
/// terms of 1-2 chars match as substrings (like Everything). Fuzzy matching that short hits
/// almost every name (`ca` matches anything with c then a, over a million names on C:), which is
/// useless and slow. Two CJK chars are already specific, so those stay fuzzy.
pub fn fuzzy_text(text: &str) -> String {
    let terms: Vec<String> = text
        .split_whitespace()
        .map(|term| {
            if is_plain(term) && term.is_ascii() && term.len() <= 2 {
                format!("'{term}")
            } else {
                term.to_string()
            }
        })
        .collect();
    terms.join(" ")
}

/// Whether similar results can add anything to the exact ones for this name text
/// ([`Query::text`]): it has a term that matches fuzzily, and doesn't start with `'` (which asks
/// for exact matches only).
pub fn has_similar(text: &str) -> bool {
    let text = text.trim_start();
    !text.starts_with('\'')
        && text
            .split_whitespace()
            .any(|term| is_plain(term) && (!term.is_ascii() || term.len() > 2))
}

/// Looks like filter syntax (Ctrl+T uses it to tell it's not a path).
pub fn has_filter_syntax(input: &str) -> bool {
    Query::parse(input, Clock::default()).has_filters()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFFSET: i64 = 8 * 3600;

    /// 2026-11-08 (Sunday) 20:00, UTC+8.
    fn tw() -> Clock {
        Clock {
            now: local(2026, 11, 8) + 20 * 3600,
            utc_offset: OFFSET,
        }
    }

    fn local(y: i64, m: i64, d: i64) -> i64 {
        days_from_civil(y, m, d) * DAY - OFFSET
    }

    /// The search box's tokens: Type, Size and Date terms come out of the text; `content:` and
    /// plain words stay. While typing, the last term stays until a space ends it.
    #[test]
    fn conditions_come_out_of_the_text_and_back() {
        let owned = |terms: &[&str]| terms.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            take_conditions("report type:image size:>1mb", false),
            (owned(&["type:image", "size:>1mb"]), "report".to_owned())
        );
        assert_eq!(
            take_conditions(r#"dm:thisweek content:"pay me""#, false),
            (owned(&["dm:thisweek"]), r#"content:"pay me""#.to_owned())
        );
        assert_eq!(
            take_conditions("ext:jpg mem", true),
            (owned(&["ext:jpg"]), "mem".to_owned())
        );
        assert_eq!(
            take_conditions("foo ext:jp", true),
            (Vec::new(), "foo ext:jp".to_owned()),
            "still being typed"
        );
        assert_eq!(
            take_conditions("*.pdf ", true),
            (owned(&["*.pdf"]), String::new())
        );
        assert_eq!(
            take_conditions("a foo:bar", true),
            (Vec::new(), "a foo:bar".to_owned())
        );
        assert_eq!(
            join_conditions(&owned(&["type:image"]), "a"),
            "type:image a"
        );
        assert_eq!(join_conditions(&owned(&["type:image"]), ""), "type:image");
        assert_eq!(join_conditions(&[], "x "), "x ");
    }

    /// `tag:` in any language, as an input method types it too: one term is any of its tags, two
    /// terms both.
    #[test]
    fn tags_are_asked_for_by_name() {
        let tags = |input: &str| Query::parse(input, tw()).tags;
        assert_eq!(tags("tag:work"), [["work"]]);
        assert_eq!(tags("標籤:工作，要修 report"), [["工作", "要修"]]);
        assert_eq!(tags("标签：工作"), [["工作"]]);
        assert_eq!(
            tags(r#"TAG:"to do",work type:image tag:old"#),
            [vec!["to do", "work"], vec!["old"]]
        );
        let q = Query::parse("tag:work", tw());
        assert!(!q.is_empty() && q.has_filters());
        assert!(
            !q.accepts("a.txt", false, 1, 0),
            "only the list of tags can tell"
        );
        assert!(Query::parse("tag:", tw()).is_empty(), "still being typed");
        assert_eq!(tag_term("標籤", ["工作", "to do"]), r#"標籤:工作,"to do""#);
        assert_eq!(
            take_conditions(r#"a 標籤:"to do" b"#, false),
            (vec![r#"標籤:"to do""#.to_owned()], "a b".to_owned())
        );
        // A name with a space in it, still being typed: it stays in the box as it is.
        assert_eq!(
            take_conditions(r#"a tag:"to "#, true),
            (Vec::new(), r#"a tag:"to "#.to_owned())
        );
        assert_eq!(
            take_conditions(r#"tag:"to do" "#, true),
            (vec![r#"tag:"to do""#.to_owned()], String::new())
        );
        assert_eq!(set_facet("tag:work a", Facet::Tag, None), "a");
        assert_eq!(Query::parse("stage:work", tw()).text, "stage:work");
    }

    #[test]
    fn conversational_search() {
        let clock = tw();
        for (phrase, text, age) in [
            ("screenshots from last 5 days", "screenshot", 5 * DAY),
            (
                "show me screenshots from the past 24 hours",
                "screenshot",
                DAY,
            ),
            (
                "show me my screenshots in the past 24 hours",
                "screenshot",
                DAY,
            ),
            ("past 24 hours", "", DAY),
            ("show me everything I edited in the past day", "", DAY),
            ("last 2 weeks", "", 14 * DAY),
            (
                "find my assignment from the last two weeks",
                "assignment",
                14 * DAY,
            ),
            (
                "PDF files named my assignment over the past 3 months",
                "assignment",
                92 * DAY,
            ),
        ] {
            let q = Query::parse(phrase, clock);
            assert_eq!(q.text, text, "{phrase}");
            assert_eq!(
                q.modified,
                Some((clock.now - age, clock.now + 1)),
                "{phrase}"
            );
            assert!(q.accepts("assignment.pdf", false, 10, clock.now - age));
            assert!(!q.accepts("assignment.pdf", false, 10, clock.now - age - 1));
            assert!(!q.accepts("assignment.pdf", false, 10, clock.now + 1));
        }
        for (phrase, name) in [
            ("my assignment pdf", "assignment.PDF"),
            ("video files about assignment", "assignment.mov"),
            ("my assignment text file", "assignment.txt"),
            ("show me my assignment spreadsheet", "assignment.xlsx"),
            ("presentation called assignment", "assignment.key"),
        ] {
            let q = Query::parse(phrase, clock);
            assert_eq!(q.text, "assignment", "{phrase}");
            assert!(q.accepts(name, false, 0, 0), "{phrase}");
            assert!(!q.accepts("assignment.gif", false, 0, 0), "{phrase}");
        }
        assert_eq!(Query::parse("my assignment", clock).text, "assignment");
        assert_eq!(
            Query::parse("show me my assignment", clock).text,
            "assignment"
        );
        let q = Query::parse("open the Calendar application", clock);
        assert_eq!(q.text, "Calendar");
        assert!(q.accepts("Calendar.app", true, 0, 0));
        assert!(!q.accepts("Calendar", true, 0, 0));
        for literal in [
            r#""last 5 days""#,
            "last 0 days",
            "past 999999999999999 weeks",
            "last 3 slides",
        ] {
            assert_eq!(Query::parse(literal, clock).modified, None);
        }
        let march = Clock {
            now: local(2024, 3, 31) + 7200,
            utc_offset: OFFSET,
        };
        assert_eq!(
            Query::parse("last 1 month", march).modified.unwrap().0,
            local(2024, 2, 29) + 7200
        );
        assert_eq!(
            Query::parse("last 3 months", march).modified.unwrap().0,
            local(2023, 12, 31) + 7200
        );
    }

    #[test]
    fn smart_search() {
        let zip = Query::parse("zip file about valor", tw());
        assert_eq!(zip.text, "valor");
        assert!(zip.accepts("valor-master.zip", false, 10, 0));
        assert!(!zip.accepts("valor-master.txt", false, 10, 0));
        let dist = Query::parse("valor dist folder", tw());
        assert_eq!(dist.kind, Some(Kind::Folder));
        assert!(dist.text.is_empty());
        for phrase in [
            "valor dist folder rusti",
            "valor rusti dist folder",
            "dist folder rusti valor",
            "folder dist under valor rusti",
        ] {
            let q = Query::parse(phrase, tw());
            assert_eq!(q.kind, Some(Kind::Folder));
            assert!(q.context_matches(std::path::Path::new(
                "/Users/me/Valor/source/rusti/valor/build/dist"
            )));
            assert!(!q.context_matches(std::path::Path::new("/Valor/rusti/dist/assets")));
            assert!(!q.context_matches(std::path::Path::new("/Valor/build/dist")));
        }
        assert!(dist.context_matches(std::path::Path::new("/Users/me/Valor/src/dist")));
        assert!(!dist.context_matches(std::path::Path::new("/Users/me/Other/dist")));
        assert!(!dist.accepts("dist.o", false, 1, 0));
        let video = Query::parse("video downloaded yesterday", tw());
        assert_eq!(
            video.modified,
            Some((local(2026, 11, 7), local(2026, 11, 8)))
        );
        assert_eq!(video.types, vec![TypeFilter::Video]);
        for phrase in [
            "downloaded videos",
            "show me videos in Downloads",
            "videos I downloaded last week",
        ] {
            let query = Query::parse(phrase, tw());
            assert_eq!(query.types, vec![TypeFilter::Video]);
            assert!(query.accepts_parent(std::path::Path::new("/Users/test/Downloads/nested")));
            assert!(!query.accepts_parent(std::path::Path::new("/Users/test/Movies")));
        }
        assert_eq!(
            Query::parse("videos over 5 MB", tw()).size,
            parse_size_filter(">5mb")
        );
        let q = Query::parse("PDFs from last weekend", tw());
        assert!(q.text.is_empty());
        assert_eq!(q.modified, Some((local(2026, 10, 31), local(2026, 11, 2))));
        assert!(q.accepts("A.PDF", false, 0, local(2026, 11, 1)));
        assert!(!q.accepts("A.pdf", false, 0, local(2026, 11, 2)));
        assert!(!q.accepts("A.jpg", false, 0, local(2026, 11, 1)));
        let q = Query::parse(r#"pdf from last week regex:"^invoice \d+\.pdf$""#, tw());
        assert_eq!(q.modified, Some((local(2026, 10, 26), local(2026, 11, 2))));
        assert!(q.accepts("Invoice 45.pdf", false, 0, local(2026, 10, 26)));
        assert!(!q.accepts("other.pdf", false, 0, local(2026, 10, 26)));
        assert!(Query::parse("regex:[", tw()).invalid_regex());
        let q = Query::parse("fuzzy:rprt ext:pdf", tw());
        assert!(q.fuzzy);
        assert_eq!(q.text, "rprt");
        assert_eq!(Query::parse(r#""last week""#, tw()).modified, None);

        for phrase in [
            "get me file from this folder valor.dmg rusti",
            "get me file valor.dmg from this folder rusti",
            "get me file from this folder rusti valor.dmg",
            "get me valor.dmg from rusti folder",
            "valor.dmg from rusti folder",
        ] {
            let q = Query::parse(phrase, tw());
            assert_eq!(q.kind, Some(Kind::File), "{phrase}");
            assert_eq!(q.text, r"rusti\valor.dmg", "{phrase}");
            assert!(q.accepts("valor.dmg", false, 100, 0), "{phrase}");
            assert!(!q.accepts("valor.dmg", true, 0, 0), "{phrase}");
        }
        let pdf_folder = Query::parse("get me pdfs from this folder rusti", tw());
        assert_eq!(pdf_folder.ext, vec!["pdf"]);
        assert_eq!(pdf_folder.location.as_deref(), Some("rusti"));
        assert!(pdf_folder.text.is_empty());

        let single_file = Query::parse("get me file from this folder valor.dmg", tw());
        assert_eq!(single_file.kind, Some(Kind::File));
        assert_eq!(single_file.text, "valor.dmg");
    }

    #[test]
    fn civil_dates_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(days_from_civil(2026, 11, 8)), (2026, 11, 8));
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        // Local date of tw().now is 2026-11-08.
        assert_eq!(
            civil_from_days((tw().now + tw().utc_offset).div_euclid(DAY)),
            (2026, 11, 8)
        );
    }

    /// #1254: File Explorer wildcards are name filters, not fuzzy text.
    #[test]
    fn wildcard_names_are_filters() {
        let q = Query::parse("*.*", tw());
        assert!(q.text.is_empty() && q.ext.is_empty());
        assert!(q.has_filters() && !q.is_empty());
        assert!(q.accepts("README", false, 1, 0));
        assert!(q.accepts("src", true, 0, 0));

        // `*.png` stays an extension match.
        let q = Query::parse("*.png", tw());
        assert_eq!(q.ext, ["png"]);
        assert!(q.globs.is_empty());

        let q = Query::parse("a* ??.txt", tw());
        assert_eq!(q.globs.len(), 2);
        assert!(q.accepts("ab.txt", false, 1, 0));
        assert!(!q.accepts("axb", false, 1, 0), "the second pattern fails");
        assert!(!q.accepts("xb.txt", false, 1, 0), "the first fails");
        assert!(!q.accepts("a.txt", false, 1, 0), "`??` is two characters");
        let q = Query::parse("report* ext:docx foo", tw());
        assert_eq!(q.text, "foo");
        assert!(q.accepts("Report_1.docx", false, 1, 0));
        assert!(!q.accepts("my report.docx", false, 1, 0));
        assert!(!q.accepts("Report_1.txt", false, 1, 0));

        // Paths, quoted terms and `key:value` terms are left alone.
        assert_eq!(Query::parse(r"docs\a*", tw()).text, r"docs\a*");
        assert_eq!(Query::parse("foo:b*", tw()).text, "foo:b*");
        assert!(Query::parse(r#""a*b""#, tw()).globs.is_empty());
        // Changing the pattern changes the filters (a walk restarts).
        assert!(!Query::parse("a*", tw()).same_filters(&Query::parse("b*", tw())));
        // No chip for a pattern: it stays in the text.
        assert_eq!(
            take_conditions("*.* foo", false),
            (vec![], "*.* foo".into())
        );
    }

    #[test]
    fn parses_names_and_filters() {
        let q = Query::parse("report ext:pdf;DOCX size:>10mb dm:today", tw());
        assert_eq!(q.text, "report");
        assert_eq!(q.ext, ["pdf", "docx"]);
        assert_eq!(q.size, Some((10 * KB * KB + 1, u64::MAX)));
        assert_eq!(q.kind, Some(Kind::File), "size implies files");
        assert_eq!(q.modified, Some((local(2026, 11, 8), local(2026, 11, 9))));

        let q = Query::parse(r"docs\report *.md folder:", tw());
        assert_eq!(q.text, r"docs\report");
        assert_eq!(q.ext, ["md"]);
        assert_eq!(q.kind, Some(Kind::Folder));

        // Unknown terms become name text: drive letters, mistyped filters.
        let q = Query::parse("C: size:abc foo:bar", tw());
        assert_eq!(q.text, "C: size:abc foo:bar");
        assert!(!q.has_filters());
        assert!(Query::parse("  ", tw()).is_empty());
        assert!(has_filter_syntax("ext:pdf"));
        assert!(!has_filter_syntax(r"C:\Users"));
    }

    #[test]
    fn size_and_date_forms() {
        let size = |v| Query::parse(&format!("size:{v}"), tw()).size;
        assert_eq!(size("1.5kb"), Some((1536, 1536)));
        assert_eq!(size("<1kb"), Some((0, 1023)));
        assert_eq!(size("1mb..2mb"), Some((KB * KB, 2 * KB * KB)));
        assert_eq!(size("empty"), Some((0, 0)));
        assert_eq!(size("gigantic").map(|s| s.1), Some(u64::MAX));

        // Date keywords are also accepted in the UI language; the zh-TW words are the point.
        rust_i18n::set_locale("zh-TW");
        let dm = |v: &str| Query::parse(&format!("dm:{v}"), tw()).modified;
        assert_eq!(dm("這週"), dm("thisweek"), "UI-language word");
        rust_i18n::set_locale("zh-CN");
        assert_eq!(dm("本周"), dm("thisweek"), "zh-CN word");
        assert_eq!(dm("这个月"), dm("thismonth"), "zh-CN word");
        assert_eq!(dm("今年"), dm("thisyear"), "zh-CN word");
        rust_i18n::set_locale("zh-TW");
        assert_eq!(dm("昨天"), Some((local(2026, 11, 7), local(2026, 11, 8))));
        // 2026-11-08 is a Sunday: this week is 11-02 (Mon) to 11-09.
        assert_eq!(
            dm("thisweek"),
            Some((local(2026, 11, 2), local(2026, 11, 9)))
        );
        assert_eq!(
            dm("thismonth"),
            Some((local(2026, 11, 1), local(2026, 12, 1)))
        );
        assert_eq!(dm("2026-12"), Some((local(2026, 12, 1), local(2027, 1, 1))));
        assert_eq!(
            dm("2026/1/31"),
            Some((local(2026, 1, 31), local(2026, 2, 1)))
        );
        assert_eq!(dm("7d"), Some((tw().now - 7 * DAY, i64::MAX)));
        assert_eq!(dm(">2026-01-01"), Some((local(2026, 1, 2), i64::MAX)));
        assert_eq!(
            dm("2026-01..2026-03"),
            Some((local(2026, 1, 1), local(2026, 4, 1)))
        );
        assert_eq!(dm("13/40"), None);
    }

    #[test]
    fn accepts_checks_every_filter() {
        let q = Query::parse("ext:pdf size:>1kb dm:2026", tw());
        let in_2026 = local(2026, 6, 1);
        assert!(q.accepts("a.PDF", false, 2048, in_2026));
        assert!(!q.accepts("a.pdf", false, 10, in_2026), "too small");
        assert!(!q.accepts("a.txt", false, 2048, in_2026), "extension");
        assert!(!q.accepts("a.pdf", false, 2048, local(2025, 6, 1)), "date");
        assert!(!q.accepts("a.pdf", false, 2048, 0), "unknown date");
        assert!(
            !q.accepts(".pdf", false, 2048, in_2026),
            "a leading dot alone is not an extension"
        );
        let folders = Query::parse("folder:", tw());
        assert!(folders.accepts("src", true, 0, 0));
        assert!(!folders.accepts("a.rs", false, 1, 0));
    }

    #[test]
    fn type_and_content_terms() {
        let q = Query::parse("type:image;document report", tw());
        assert_eq!(q.types, [TypeFilter::Image, TypeFilter::Document]);
        assert_eq!(q.text, "report");
        assert!(q.accepts("a.JPG", false, 1, 1));
        assert!(
            q.accepts("notes.md", false, 1, 1),
            "text counts as a document"
        );
        assert!(!q.accepts("a.rs", false, 1, 1));
        assert!(!q.accepts("photos", true, 0, 1), "folders are not images");
        let folders = Query::parse("type:folder", tw());
        assert!(folders.accepts("photos", true, 0, 0));
        assert!(!folders.accepts("a.jpg", false, 1, 0));
        // Unknown type words stay name text.
        assert_eq!(Query::parse("type:banana", tw()).text, "type:banana");

        let q = Query::parse(r#"ext:txt content:"due date" memo"#, tw());
        assert_eq!(q.content_needle(), Some("due date"));
        assert_eq!(q.text, "memo");
        assert_eq!(q.ext, ["txt"]);
        assert!(!q.accepts("docs", true, 0, 1), "folders have no contents");
        let q = Query::parse("content:", tw());
        assert_eq!(q.content.as_deref(), Some(""));
        assert_eq!(q.content_needle(), None, "still being typed");
        assert!(q.is_empty());
        assert!(!Query::parse("content:x", tw()).is_empty());
    }

    #[test]
    fn chips_read_and_write_the_text() {
        // Writing replaces the facet's term in place and keeps everything else.
        let input = "report dm:7d size:<1kb";
        assert_eq!(
            set_facet(input, Facet::Size, Some(SizePreset::Over1Gb.term())),
            "report dm:7d size:>1gb"
        );
        assert_eq!(
            set_facet(input, Facet::Date, None),
            "report size:<1kb",
            "removing a chip removes its term"
        );
        assert_eq!(
            set_facet("report", Facet::Type, Some("type:image")),
            "report type:image"
        );
        assert_eq!(
            set_facet("a ext:pdf type:code b", Facet::Type, Some("type:video")),
            "a type:video b",
            "every type term is replaced by one"
        );

        // Reading: presets are recognized however they were typed, the rest shows as typed.
        assert_eq!(
            type_state("x type:IMAGE"),
            FacetState::Preset(TypeFilter::Image)
        );
        assert_eq!(
            type_state("folder:"),
            FacetState::Preset(TypeFilter::Folder)
        );
        assert_eq!(type_state("*.pdf"), FacetState::Custom("*.pdf".into()));
        assert_eq!(type_state("report"), FacetState::Off);
        assert_eq!(
            size_state("size:>1MB"),
            FacetState::Preset(SizePreset::Over1Mb)
        );
        assert_eq!(
            size_state("size:>2mb"),
            FacetState::Custom("size:>2mb".into())
        );
        assert_eq!(
            date_state("dm:thisweek", tw()),
            FacetState::Preset(DatePreset::ThisWeek)
        );
        rust_i18n::set_locale("zh-TW");
        assert_eq!(
            date_state("dm:今天", tw()),
            FacetState::Preset(DatePreset::Today),
            "UI-language words light the chip too"
        );
        rust_i18n::set_locale("en");
        assert_eq!(
            date_state("dm:7d", tw()),
            FacetState::Custom("dm:7d".into())
        );
        assert_eq!(size_state("size:abc"), FacetState::Off, "not a size term");
    }

    #[test]
    fn content_toggle_moves_the_name_text() {
        assert_eq!(
            set_content_search("due date ext:txt", true),
            r#"ext:txt content:"due date""#
        );
        assert_eq!(set_content_search("ext:txt", true), r#"ext:txt content:"""#);
        assert!(has_content_term(r#"content:"""#));
        assert_eq!(
            set_content_search(r#"ext:txt content:"due date""#, false),
            "ext:txt due date"
        );
        assert_eq!(set_content_search(r#"content:"""#, false), "");
        assert_eq!(without_content(r#"a content:"x y" b"#), "a b");
        // Quoted terms stay whole when other chips edit the text.
        assert_eq!(
            set_facet(r#"content:"x y" size:empty"#, Facet::Size, None),
            r#"content:"x y""#
        );
    }

    /// #396: exact text makes every plain term a substring; fuzzy text only the short ones.
    /// Marked terms keep their meaning in both.
    #[test]
    fn exact_and_fuzzy_name_text() {
        assert_eq!(exact_text("validrive"), "'validrive");
        assert_eq!(exact_text("  cargo  ab 中文 "), "'cargo 'ab '中文");
        assert_eq!(
            exact_text("^src !test .md$ 'x"),
            "^src !test .md$ 'x",
            "already exact"
        );
        assert_eq!(fuzzy_text("cargo ab 中文"), "cargo 'ab 中文");
        assert_eq!(fuzzy_text("^a b$"), "^a b$");
        // Similar results only when a term matches fuzzily, never with a leading `'`.
        assert!(has_similar("validrive"));
        assert!(has_similar("ab 相簿"), "CJK terms match fuzzily");
        assert!(!has_similar("ab cd"), "short terms are substrings anyway");
        assert!(!has_similar("'validrive"), "exact only");
        assert!(!has_similar("  'validrive other"), "exact only");
        assert!(!has_similar("^report .pdf$ !old"));
        assert!(!has_similar(""));
        // The parsed name text: filters aren't part of it.
        assert!(!has_similar(&Query::parse("ext:pdf dm:today", tw()).text));
        assert_eq!(Query::parse("report", tw()).names, NameMatch::Any);
    }
}
