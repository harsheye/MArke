// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use quick_xml::Reader;
use quick_xml::events::{BytesRef, BytesStart, Event};

pub const OCTET_STREAM: &str = "application/octet-stream";
pub const DIRECTORY: &str = "inode/directory";
pub const PLAIN_TEXT: &str = "text/plain";

#[derive(Debug)]
struct Glob {
    weight: u32,
    mime: String,
    pattern: String,
    case_sensitive: bool,
}

#[derive(Debug, Default)]
pub struct MimeDb {
    globs: Vec<Glob>,
    aliases: HashMap<String, String>,
    parents: HashMap<String, Vec<String>>,
    icons: HashMap<String, String>,
    generic_icons: HashMap<String, String>,
    magic: Vec<MagicRule>,
}

const MAX_HEAD: usize = 128 * 1024;
const TEXT_PEEK: usize = 512;

#[derive(Debug)]
struct MagicRule {
    priority: u32,
    mime: String,
    tests: Vec<MagicTest>,
}

#[derive(Debug)]
struct MagicTest {
    start: usize,
    range: usize,
    value: Vec<u8>,
    mask: Option<Vec<u8>>,
    children: Vec<Self>,
}

impl MagicTest {
    fn matches(&self, head: &[u8]) -> bool {
        let len = self.value.len();
        let found = (self.start..=self.start.saturating_add(self.range)).any(|at| {
            at.checked_add(len)
                .and_then(|end| head.get(at..end))
                .is_some_and(|window| match &self.mask {
                    Some(mask) => window
                        .iter()
                        .zip(&self.value)
                        .zip(mask)
                        .all(|((d, v), m)| d & m == v & m),
                    None => window == self.value,
                })
        });
        found && (self.children.is_empty() || self.children.iter().any(|c| c.matches(head)))
    }

    fn extent(&self) -> usize {
        let own = self
            .start
            .saturating_add(self.range)
            .saturating_add(self.value.len());
        self.children.iter().map(Self::extent).fold(own, usize::max)
    }
}

struct FlatTest {
    indent: usize,
    test: MagicTest,
}

fn nest(
    flat: &mut std::iter::Peekable<std::vec::IntoIter<FlatTest>>,
    indent: usize,
) -> Vec<MagicTest> {
    let mut out = Vec::new();
    while flat.peek().is_some_and(|t| t.indent >= indent) {
        let Some(FlatTest { mut test, .. }) = flat.next() else {
            break;
        };
        test.children = nest(flat, indent + 1);
        out.push(test);
    }
    out
}

fn parse_magic(data: &[u8]) -> Vec<MagicRule> {
    let Some(mut rest) = data.strip_prefix(b"MIME-Magic\0\n") else {
        return Vec::new();
    };
    let mut rules: Vec<MagicRule> = Vec::new();
    let mut flat: Vec<FlatTest> = Vec::new();
    let finish = |rules: &mut Vec<MagicRule>, flat: &mut Vec<FlatTest>| {
        if let Some(rule) = rules.last_mut() {
            rule.tests = nest(&mut std::mem::take(flat).into_iter().peekable(), 0);
        }
    };
    while !rest.is_empty() {
        if rest[0] == b'[' {
            finish(&mut rules, &mut flat);
            let Some(end) = rest.iter().position(|b| *b == b'\n') else {
                break;
            };
            let header = String::from_utf8_lossy(&rest[1..end]);
            let header = header.trim_end().trim_end_matches(']');
            if let Some((priority, mime)) = header.split_once(':') {
                rules.push(MagicRule {
                    priority: priority.parse().unwrap_or(50),
                    mime: mime.to_owned(),
                    tests: Vec::new(),
                });
            }
            rest = &rest[end + 1..];
        } else if let Some((test, after)) = parse_test(rest) {
            flat.push(test);
            rest = after;
        } else {
            break;
        }
    }
    finish(&mut rules, &mut flat);
    rules.retain(|r| !r.tests.is_empty());
    rules
}

fn parse_test(data: &[u8]) -> Option<(FlatTest, &[u8])> {
    fn number(data: &[u8]) -> (usize, &[u8]) {
        let digits = data.iter().take_while(|b| b.is_ascii_digit()).count();
        let n = std::str::from_utf8(&data[..digits])
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        (n, &data[digits..])
    }
    fn bytes(data: &[u8], len: usize) -> Option<(&[u8], &[u8])> {
        (data.len() >= len).then(|| data.split_at(len))
    }
    let (indent, data) = number(data);
    let data = data.strip_prefix(b">")?;
    let (start, data) = number(data);
    let data = data.strip_prefix(b"=")?;
    let (len, data) = bytes(data, 2)?;
    let len = usize::from(u16::from_be_bytes([len[0], len[1]]));
    let (value, mut data) = bytes(data, len)?;
    let (mut value, mut mask) = (value.to_vec(), None);
    let (mut word, mut range) = (1, 0);
    loop {
        match data.first() {
            Some(b'&') => {
                let (m, after) = bytes(&data[1..], len)?;
                mask = Some(m.to_vec());
                data = after;
            }
            Some(b'~') => (word, data) = number(&data[1..]),
            Some(b'+') => (range, data) = number(&data[1..]),
            Some(b'\n') => {
                data = &data[1..];
                break;
            }
            _ => return None,
        }
    }
    if word > 1 && len % word == 0 && cfg!(target_endian = "little") {
        for chunk in value.chunks_mut(word) {
            chunk.reverse();
        }
        if let Some(mask) = &mut mask {
            for chunk in mask.chunks_mut(word) {
                chunk.reverse();
            }
        }
    }
    let test = MagicTest {
        start,
        range,
        value,
        mask,
        children: Vec::new(),
    };
    Some((FlatTest { indent, test }, data))
}

fn read_head(path: &Path, limit: usize) -> Option<Vec<u8>> {
    use std::io::Read as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut head = Vec::new();
    file.take(limit as u64).read_to_end(&mut head).ok()?;
    Some(head)
}

static SYSTEM: OnceLock<MimeDb> = OnceLock::new();

impl MimeDb {
    pub fn system() -> &'static Self {
        SYSTEM.get_or_init(|| {
            let mut db = Self::default();
            for dir in super::xdg::data_dirs().iter().rev().map(|d| d.join("mime")) {
                let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
                db.add(&read("globs2"), &read("aliases"), &read("subclasses"));
                db.add_icons(&read("icons"), &read("generic-icons"));
                db.add_magic(&std::fs::read(dir.join("magic")).unwrap_or_default());
            }
            db
        })
    }

    fn add_icons(&mut self, icons: &str, generic_icons: &str) {
        for (into, text) in [
            (&mut self.icons, icons),
            (&mut self.generic_icons, generic_icons),
        ] {
            for line in text.lines().filter(|l| !l.starts_with('#')) {
                if let Some((mime, icon)) = line.trim().split_once(':')
                    && !icon.is_empty()
                {
                    into.insert(mime.to_owned(), icon.to_owned());
                }
            }
        }
    }

    pub fn icon_names(&self, mime: &str) -> Vec<String> {
        let mime = self.canonical(mime);
        let mut names: Vec<String> = Vec::new();
        let mut add = |name: String| {
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
        };
        if let Some(icon) = self.icons.get(mime) {
            add(icon.clone());
        }
        add(mime.replace('/', "-"));
        match self.generic_icons.get(mime) {
            Some(generic) => add(generic.clone()),
            None => {
                if let Some((media, _)) = mime.split_once('/') {
                    add(format!("{media}-x-generic"));
                }
            }
        }
        names
    }

    pub fn has_thumbnailer(&self, mime: &str) -> bool {
        static TYPES: OnceLock<HashSet<String>> = OnceLock::new();
        let types = TYPES.get_or_init(|| {
            let mut types = HashSet::new();
            let installed = |program: &str| super::apps::find_program(program).is_some();
            for dir in super::xdg::data_dirs() {
                let Ok(listing) = std::fs::read_dir(dir.join("thumbnailers")) else {
                    continue;
                };
                for entry in listing.flatten() {
                    let path = entry.path();
                    if path.extension().is_none_or(|e| e != "thumbnailer") {
                        continue;
                    }
                    let text = std::fs::read_to_string(&path).unwrap_or_default();
                    for mime in thumbnailer_types(&text, installed) {
                        types.insert(self.canonical(&mime).to_owned());
                    }
                }
            }
            types
        });
        types.contains(self.canonical(mime))
    }

    pub fn system_if_read() -> Option<&'static Self> {
        SYSTEM.get()
    }

    fn add(&mut self, globs2: &str, aliases: &str, subclasses: &str) {
        let mut added = Vec::new();
        for line in globs2.lines().filter(|l| !l.starts_with('#')) {
            let mut fields = line.split(':');
            let (Some(weight), Some(mime), Some(pattern)) =
                (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let flags = fields.next().unwrap_or_default();
            if pattern == "__NOGLOBS__" {
                self.globs.retain(|g| g.mime != mime);
                continue;
            }
            added.push(Glob {
                weight: weight.parse().unwrap_or(50),
                mime: mime.to_owned(),
                pattern: pattern.to_owned(),
                case_sensitive: flags.split(',').any(|f| f == "cs"),
            });
        }
        added.append(&mut self.globs);
        self.globs = added;
        for (alias, mime) in pairs(aliases) {
            self.aliases.insert(alias, mime);
        }
        for (child, parent) in pairs(subclasses) {
            self.parents.entry(child).or_default().push(parent);
        }
    }

    fn add_magic(&mut self, data: &[u8]) {
        let mut added = parse_magic(data);
        added.append(&mut self.magic);
        self.magic = added;
        self.magic.sort_by_key(|r| std::cmp::Reverse(r.priority));
    }

    fn head_len(&self) -> usize {
        let extent = self
            .magic
            .iter()
            .flat_map(|r| &r.tests)
            .map(MagicTest::extent)
            .max()
            .unwrap_or(0);
        extent.clamp(TEXT_PEEK, MAX_HEAD)
    }

    pub fn types_of_head(&self, head: &[u8]) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for rule in &self.magic {
            if !out.contains(&rule.mime.as_str()) && rule.tests.iter().any(|t| t.matches(head)) {
                out.push(&rule.mime);
            }
        }
        out
    }

    fn names_candidates(&self, name: &str) -> Vec<&str> {
        let lower = name.to_lowercase();
        let matches = |g: &&Glob| {
            let subject = if g.case_sensitive { name } else { &lower };
            let pattern = if g.case_sensitive {
                g.pattern.clone()
            } else {
                g.pattern.to_lowercase()
            };
            glob_match(&pattern, subject)
        };
        let rank = |g: &Glob| {
            let literal = !g.pattern.contains(['*', '?', '[']);
            (g.weight, literal, g.pattern.len())
        };
        let mut best: Vec<&Glob> = Vec::new();
        for glob in self.globs.iter().filter(matches) {
            match best.first().map(|b| rank(glob).cmp(&rank(b))) {
                None | Some(std::cmp::Ordering::Equal) => best.push(glob),
                Some(std::cmp::Ordering::Greater) => best = vec![glob],
                Some(std::cmp::Ordering::Less) => {}
            }
        }
        let mut out: Vec<&str> = Vec::new();
        for glob in best {
            if !out.contains(&glob.mime.as_str()) {
                out.push(&glob.mime);
            }
        }
        out
    }

    pub fn type_of_name(&self, name: &str) -> Option<&str> {
        self.names_candidates(name).first().copied()
    }

    pub fn guess(&self, name: &str, head: Option<&[u8]>) -> String {
        if let Some(settled) = self.settled_by_name(name) {
            return settled.to_owned();
        }
        let named = self.names_candidates(name);
        let Some(head) = head else {
            return named.first().copied().unwrap_or(OCTET_STREAM).to_owned();
        };
        let magic = self.types_of_head(head);
        let found = if named.is_empty() {
            magic.first().copied()
        } else {
            let named: Vec<&str> = named.iter().map(|n| self.canonical(n)).collect();
            magic
                .iter()
                .find(|m| self.lineage(m).iter().any(|p| named.contains(&p.as_str())))
                .copied()
                .or_else(|| named.first().copied())
        };
        if let Some(mime) = found {
            return mime.to_owned();
        }
        if head_is_text(head) {
            PLAIN_TEXT
        } else {
            OCTET_STREAM
        }
        .to_owned()
    }

    pub fn type_of(&self, path: &Path) -> String {
        if path.is_dir() {
            return DIRECTORY.to_owned();
        }
        let name = path
            .file_name()
            .map_or_else(Default::default, |n| n.to_string_lossy());
        if let Some(settled) = self.settled_by_name(&name) {
            return settled.to_owned();
        }
        self.guess(&name, read_head(path, self.head_len()).as_deref())
    }

    fn settled_by_name(&self, name: &str) -> Option<&str> {
        match self.names_candidates(name).as_slice() {
            [only] if self.canonical(only) != OCTET_STREAM => Some(only),
            _ => None,
        }
    }

    pub fn canonical<'a>(&'a self, mime: &'a str) -> &'a str {
        self.aliases.get(mime).map_or(mime, String::as_str)
    }

    pub fn lineage(&self, mime: &str) -> Vec<String> {
        let mut out = vec![self.canonical(mime).to_owned()];
        let mut i = 0;
        while let Some(current) = out.get(i).cloned() {
            let mut next: Vec<String> = self.parents.get(&current).cloned().unwrap_or_default();
            if current.starts_with("text/") && current != PLAIN_TEXT {
                next.push(PLAIN_TEXT.to_owned());
            }
            for parent in next {
                let parent = self.canonical(&parent).to_owned();
                if !out.contains(&parent) {
                    out.push(parent);
                }
            }
            i += 1;
        }
        if !mime.starts_with("inode/") && !out.iter().any(|m| m == OCTET_STREAM) {
            out.push(OCTET_STREAM.to_owned());
        }
        out
    }
}

fn pairs(text: &str) -> impl Iterator<Item = (String, String)> + '_ {
    text.lines().filter_map(|line| {
        let (a, b) = line.trim().split_once(' ')?;
        Some((a.to_owned(), b.trim().to_owned()))
    })
}

fn thumbnailer_types(text: &str, installed: impl Fn(&str) -> bool) -> Vec<String> {
    let mut inside = false;
    let mut fields: Vec<(&str, &str)> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == "[Thumbnailer Entry]";
        } else if inside && let Some((k, v)) = line.split_once('=') {
            fields.push((k.trim(), v.trim()));
        }
    }
    let get = |key: &str| fields.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
    let program = get("TryExec").or_else(|| {
        let exec = get("Exec")?;
        let first = exec.split_whitespace().next()?;
        Some(first.trim_matches(|c| c == '"' || c == '\''))
    });
    let Some(program) = program.filter(|p| !p.is_empty()) else {
        return Vec::new();
    };
    if !installed(program) {
        return Vec::new();
    }
    get("MimeType").map_or_else(Vec::new, |list| {
        list.split(';')
            .map(str::trim)
            .filter(|t| t.contains('/'))
            .map(str::to_owned)
            .collect()
    })
}

pub fn comment(mime: &str, ui_locale: &str) -> Option<String> {
    let (media, sub) = mime.split_once('/')?;
    let part = |s: &str| !s.is_empty() && !s.starts_with('.') && !s.contains(['/', '\\']);
    if !part(media) || !part(sub) {
        return None;
    }
    let languages = super::apps::locale_keys(&ui_locale.replace('-', "_"));
    super::xdg::data_dirs().iter().find_map(|dir| {
        let path = dir.join("mime").join(media).join(format!("{sub}.xml"));
        let xml = std::fs::read_to_string(path).ok()?;
        comment_in(&xml, &languages)
    })
}

fn comment_in(xml: &str, languages: &[String]) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    let mut current: Option<Option<String>> = None;
    let mut text = String::new();
    let mut found: Vec<(Option<String>, String)> = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "comment" => {
                current = Some(language_of(&e));
                text.clear();
            }
            Ok(Event::Text(t)) if current.is_some() => text.push_str(&t.xml10_content()),
            Ok(Event::GeneralRef(r)) if current.is_some() => text.extend(ref_char(&r)),
            Ok(Event::End(e)) if e.local_name().as_ref() == "comment" => {
                if let Some(language) = current.take() {
                    let comment = text.trim();
                    if !comment.is_empty() {
                        found.push((language, comment.to_owned()));
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    languages
        .iter()
        .find_map(|l| found.iter().find(|(lang, _)| lang.as_ref() == Some(l)))
        .or_else(|| {
            let english = languages.is_empty() || languages.iter().any(|l| l.starts_with("en"));
            english
                .then(|| found.iter().find(|(lang, _)| lang.is_none()))
                .flatten()
        })
        .map(|(_, comment)| comment.clone())
}

pub(super) fn language_of(e: &BytesStart) -> Option<String> {
    let mut attrs = e.attributes();
    attrs.with_checks(false);
    attrs
        .flatten()
        .find(|a| a.key.as_ref() == "xml:lang")
        .map(|a| a.value.into_owned())
}

pub(super) fn ref_char(r: &BytesRef) -> Option<char> {
    if let Ok(Some(c)) = r.resolve_char_ref() {
        return Some(c);
    }
    match &**r {
        "lt" => Some('<'),
        "gt" => Some('>'),
        "amp" => Some('&'),
        "apos" => Some('\''),
        "quot" => Some('"'),
        _ => None,
    }
}

fn head_is_text(head: &[u8]) -> bool {
    let head = &head[..head.len().min(TEXT_PEEK)];
    !head.contains(&0)
        && match std::str::from_utf8(head) {
            Ok(_) => true,
            Err(e) => e.error_len().is_none(),
        }
}

pub(super) fn glob_match(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        let step = match p.get(pi) {
            Some('*') => {
                star = Some((pi, ti));
                pi += 1;
                continue;
            }
            Some('?') => Some(pi + 1),
            Some('[') => class_match(&p, pi, t[ti]),
            Some(c) if *c == t[ti] => Some(pi + 1),
            _ => None,
        };
        match (step, star) {
            (Some(next), _) => {
                pi = next;
                ti += 1;
            }
            (None, Some((sp, st))) => {
                pi = sp + 1;
                ti = st + 1;
                star = Some((sp, st + 1));
            }
            (None, None) => return false,
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

fn class_match(p: &[char], at: usize, c: char) -> Option<usize> {
    let mut i = at + 1;
    let negated = matches!(p.get(i), Some('!' | '^'));
    if negated {
        i += 1;
    }
    let mut found = false;
    let mut first = true;
    while let Some(&ch) = p.get(i) {
        if ch == ']' && !first {
            return (found != negated).then_some(i + 1);
        }
        if p.get(i + 1) == Some(&'-') && p.get(i + 2).is_some_and(|e| *e != ']') {
            found |= (ch..=p[i + 2]).contains(&c);
            i += 3;
        } else {
            found |= ch == c;
            i += 1;
        }
        first = false;
    }
    (c == '[').then_some(at + 1)
}

#[cfg(test)]
mod tests {
    use super::{MimeDb, comment_in, glob_match, parse_magic, thumbnailer_types};

    fn db() -> MimeDb {
        let mut db = MimeDb::default();
        db.add(
            "# comment\n\
             50:image/jpeg:*.jpg\n\
             50:application/gzip:*.gz\n\
             50:application/x-compressed-tar:*.tar.gz\n\
             50:text/x-csrc:*.c:cs\n\
             50:text/x-c++src:*.C:cs\n\
             50:text/x-makefile:makefile\n\
             10:text/x-readme:README*\n\
             50:application/x-old:*.old\n",
            "application/x-pdf application/pdf\n",
            "text/x-csrc text/plain\napplication/x-compressed-tar application/gzip\n",
        );
        db.add(
            "50:application/x-old:__NOGLOBS__\n55:text/x-new:*.old\n",
            "",
            "",
        );
        db
    }

    #[test]
    fn names_give_their_type() {
        let db = db();
        assert_eq!(db.type_of_name("photo.JPG"), Some("image/jpeg"));
        assert_eq!(
            db.type_of_name("src.tar.gz"),
            Some("application/x-compressed-tar")
        );
        assert_eq!(db.type_of_name("a.gz"), Some("application/gzip"));
        assert_eq!(db.type_of_name("main.c"), Some("text/x-csrc"));
        assert_eq!(db.type_of_name("main.C"), Some("text/x-c++src"));
        assert_eq!(db.type_of_name("Makefile"), Some("text/x-makefile"));
        assert_eq!(db.type_of_name("README.c"), Some("text/x-csrc"));
        assert_eq!(db.type_of_name("README"), Some("text/x-readme"));
        assert_eq!(db.type_of_name("a.old"), Some("text/x-new"));
        assert_eq!(db.type_of_name("noext"), None);
    }

    #[test]
    fn types_have_their_parents() {
        let db = db();
        assert_eq!(db.canonical("application/x-pdf"), "application/pdf");
        assert_eq!(
            db.lineage("text/x-csrc"),
            ["text/x-csrc", "text/plain", "application/octet-stream"]
        );
        assert_eq!(
            db.lineage("application/x-compressed-tar"),
            [
                "application/x-compressed-tar",
                "application/gzip",
                "application/octet-stream"
            ]
        );
        assert_eq!(
            db.lineage("text/x-unknown"),
            ["text/x-unknown", "text/plain", "application/octet-stream"]
        );
        assert_eq!(db.lineage("inode/directory"), ["inode/directory"]);
    }

    #[test]
    fn globs_match_as_in_a_shell() {
        assert!(glob_match("*.tar.gz", "a.tar.gz"));
        assert!(!glob_match("*.tar.gz", "a.tar.gzx"));
        assert!(glob_match("*.[ch]", "x.h"));
        assert!(!glob_match("*.[!ch]", "x.h"));
        assert!(glob_match("*.[a-c]", "x.b"));
        assert!(glob_match("?akefile", "Makefile"));
        assert!(glob_match("README*", "README"));
        assert!(glob_match("*", ""));
        assert!(glob_match("[x", "[x"));
        assert!(glob_match("*.日本", "ファイル.日本"));
    }

    #[test]
    fn types_have_icon_names_best_first() {
        let mut db = db();
        db.add_icons(
            "application/x-old:old-own\n",
            "# comment\napplication/x-compressed-tar:package-x-generic\n",
        );
        db.add_icons("", "application/x-compressed-tar:archive-generic\n");
        assert_eq!(
            db.icon_names("application/x-compressed-tar"),
            ["application-x-compressed-tar", "archive-generic"]
        );
        assert_eq!(
            db.icon_names("application/x-old"),
            ["old-own", "application-x-old", "application-x-generic"]
        );
        assert_eq!(
            db.icon_names("image/jpeg"),
            ["image-jpeg", "image-x-generic"]
        );
        assert_eq!(
            db.icon_names("application/x-pdf"),
            ["application-pdf", "application-x-generic"]
        );
    }

    #[test]
    fn comments_come_in_the_language_asked_only() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<mime-type xmlns="http://www.freedesktop.org/standards/shared-mime-info" type="image/png">
  <!--Created automatically by update-mime-database. DO NOT EDIT!-->
  <comment>PNG image</comment>
  <comment xml:lang="zh_TW">PNG 影像</comment>
  <comment xml:lang="pt">imagem PNG</comment>
  <comment xml:lang="fr">image PNG &amp; co</comment>
  <comment xml:lang="de"></comment>
  <acronym>PNG</acronym>
</mime-type>"#;
        let langs = |list: &[&str]| list.iter().map(|l| (*l).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            comment_in(xml, &langs(&["zh_TW", "zh"])).as_deref(),
            Some("PNG 影像")
        );
        assert_eq!(
            comment_in(xml, &langs(&["pt_BR", "pt"])).as_deref(),
            Some("imagem PNG")
        );
        assert_eq!(
            comment_in(xml, &langs(&["fr"])).as_deref(),
            Some("image PNG & co")
        );
        assert_eq!(comment_in(xml, &langs(&["de"])), None);
        assert_eq!(comment_in(xml, &langs(&["ko"])), None);
        assert_eq!(
            comment_in(xml, &langs(&["en_US", "en"])).as_deref(),
            Some("PNG image")
        );
        assert_eq!(comment_in(xml, &[]).as_deref(), Some("PNG image"));
        assert_eq!(comment_in("<mime-type/>", &[]), None);
    }

    #[test]
    fn thumbnailers_count_only_when_installed() {
        let text = "[Thumbnailer Entry]\n\
                    TryExec=evince-thumbnailer\n\
                    Exec=evince-thumbnailer -s %s %u %o\n\
                    MimeType=application/pdf;image/tiff;\n";
        assert_eq!(
            thumbnailer_types(text, |p| p == "evince-thumbnailer"),
            ["application/pdf", "image/tiff"]
        );
        assert!(thumbnailer_types(text, |_| false).is_empty());
        let exec = "[Thumbnailer Entry]\nExec=\"/opt/t/thumb\" %i %o\nMimeType=font/ttf\n";
        assert_eq!(
            thumbnailer_types(exec, |p| p == "/opt/t/thumb"),
            ["font/ttf"]
        );
        let other = "[Other]\nExec=x\nMimeType=a/b\n";
        assert!(thumbnailer_types(other, |_| true).is_empty());
    }

    type Line<'a> = (&'a str, &'a [u8], &'a [u8]);

    fn magic_file(sections: &[(&str, &[Line])]) -> Vec<u8> {
        let mut out = b"MIME-Magic\0\n".to_vec();
        for (header, lines) in sections {
            out.extend_from_slice(format!("[{header}]\n").as_bytes());
            for (line, value, suffix) in *lines {
                out.extend_from_slice(line.as_bytes());
                out.push(b'=');
                out.extend_from_slice(&u16::try_from(value.len()).unwrap().to_be_bytes());
                out.extend_from_slice(value);
                out.extend_from_slice(suffix);
                out.push(b'\n');
            }
        }
        out
    }

    fn sniffing_db() -> MimeDb {
        let mut db = db();
        db.add(
            "50:image/png:*.png\n\
             50:application/pdf:*.pdf\n\
             50:application/octet-stream:*.bin\n\
             50:text/plain:*.txt\n\
             50:video/mp2t:*.ts\n\
             50:text/vnd.trolltech.linguist:*.ts\n\
             50:text/x-shellscript:*.sh\n",
            "",
            "text/x-shellscript text/plain\ntext/x-script text/plain\n",
        );
        db.add_magic(&magic_file(&[
            ("50:image/png", &[(">0", b"\x89PNG\r\n\x1a\n", b"")]),
            ("50:application/pdf", &[(">0", b"%PDF-", b"")]),
            ("50:application/zip", &[(">0", b"PK\x03\x04", b"")]),
            ("50:application/x-executable", &[(">0", b"\x7fELF", b"")]),
            (
                "50:text/x-shellscript",
                &[(">0", b"#!/bin/sh", b"+0"), (">0", b"#!/bin/bash", b"")],
            ),
            (
                "50:video/mp2t",
                &[(">0", b"\x47", b""), ("1>188", b"\x47", b"")],
            ),
            (
                "50:text/vnd.trolltech.linguist",
                &[(">0", b"<?xml", b""), ("1>0", b"<TS", b"+200")],
            ),
            ("50:application/x-masked", &[(">2", b"\xa0", b"&\xf0")]),
            ("50:application/x-ranged", &[(">0", b"MAGIC", b"+3")]),
            ("50:application/x-word", &[(">0", b"\x12\x34", b"~2")]),
            ("40:application/x-low", &[(">0", b"%PDF-", b"")]),
            ("80:application/x-high", &[(">0", b"%PDF-1.9", b"")]),
        ]));
        db
    }

    #[test]
    fn magic_is_read_with_its_nesting_masks_ranges_and_words() {
        let db = sniffing_db();
        assert_eq!(
            db.types_of_head(b"%PDF-1.7\n"),
            ["application/pdf", "application/x-low"]
        );
        assert_eq!(db.types_of_head(b"%PDF-1.9")[0], "application/x-high");
        let mut ts = vec![0u8; 190];
        ts[0] = 0x47;
        assert!(!db.types_of_head(&ts).contains(&"video/mp2t"));
        ts[188] = 0x47;
        assert!(db.types_of_head(&ts).contains(&"video/mp2t"));
        assert!(
            db.types_of_head(b"xx\xa7")
                .contains(&"application/x-masked")
        );
        assert!(
            !db.types_of_head(b"xx\xb7")
                .contains(&"application/x-masked")
        );
        assert!(
            db.types_of_head(b"abMAGIC")
                .contains(&"application/x-ranged")
        );
        assert!(
            !db.types_of_head(b"abcdMAGIC")
                .contains(&"application/x-ranged")
        );
        let word = if cfg!(target_endian = "little") {
            [0x34, 0x12]
        } else {
            [0x12, 0x34]
        };
        assert!(db.types_of_head(&word).contains(&"application/x-word"));
        assert_eq!(db.head_len(), 512);
    }

    #[test]
    fn content_decides_when_the_name_cannot() {
        let db = sniffing_db();
        let png = b"\x89PNG\r\n\x1a\n....";
        assert_eq!(db.guess("photo", Some(png)), "image/png");
        assert_eq!(db.guess("photo.weird", Some(png)), "image/png");
        assert_eq!(db.guess("doc.bin", Some(b"%PDF-1.4")), "application/pdf");
        assert_eq!(
            db.guess("blob.bin", Some(b"\0\0\0\0")),
            "application/octet-stream"
        );
        assert_eq!(
            db.guess("run", Some(b"#!/bin/sh\necho\n")),
            "text/x-shellscript"
        );
        assert_eq!(
            db.guess("a.ts", Some(b"<?xml version><TS>")),
            "text/vnd.trolltech.linguist"
        );
        assert_eq!(db.guess("a.ts", Some(b"zzz")), "video/mp2t");
        assert_eq!(db.guess("a.ts", None), "video/mp2t");
        assert_eq!(db.guess("notes", Some(b"hello\n")), "text/plain");
        assert_eq!(
            db.guess("notes", Some(b"\0\x01")),
            "application/octet-stream"
        );
        assert_eq!(db.guess("notes", Some(b"")), "text/plain");
        assert_eq!(db.guess("notes", None), "application/octet-stream");
        assert_eq!(db.guess("fake.png", Some(b"%PDF-1.4")), "image/png");
        assert_eq!(db.guess("a.txt", Some(b"%PDF-1.4")), "text/plain");
    }

    #[test]
    fn a_magic_file_that_breaks_gives_what_came_before() {
        let mut db = MimeDb::default();
        let mut data = magic_file(&[("50:image/png", &[(">0", b"\x89PNG", b"")])]);
        data.extend_from_slice(b"[50:application/pdf]\n>0=\0\x09%PD");
        db.add_magic(&data);
        assert_eq!(db.types_of_head(b"\x89PNG"), ["image/png"]);
        let mut db = MimeDb::default();
        db.add_magic(b"nonsense");
        assert!(db.types_of_head(b"anything").is_empty());
    }

    fn file(dir: &std::path::Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn files_are_typed_by_their_content() {
        let dir = tempfile::tempdir().unwrap();
        let db = sniffing_db();
        let at = |name: &str, bytes: &[u8]| db.type_of(&file(dir.path(), name, bytes));
        assert_eq!(at("photo", b"\x89PNG\r\n\x1a\n"), "image/png");
        assert_eq!(at("report.bin", b"%PDF-1.5"), "application/pdf");
        assert_eq!(at("archive", b"PK\x03\x04rest"), "application/zip");
        assert_eq!(at("prog", b"\x7fELF\x02\x01"), "application/x-executable");
        assert_eq!(at("script", b"#!/bin/bash\nls\n"), "text/x-shellscript");
        assert_eq!(at("empty", b""), "text/plain");
        assert_eq!(at("x.png", b"not a png"), "image/png");
        assert_eq!(
            db.type_of(&dir.path().join("missing")),
            "application/octet-stream"
        );
        assert_eq!(db.type_of(dir.path()), "inode/directory");
    }

    #[test]
    fn what_cannot_be_read_is_not_waited_for() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let db = sniffing_db();
        let fifo = dir.path().join("pipe");
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: `c` is a NUL-terminated path that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert_eq!(db.type_of(&fifo), "application/octet-stream");
        let named = dir.path().join("pipe.ts");
        let c = std::ffi::CString::new(named.to_str().unwrap()).unwrap();
        // SAFETY: as above.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert_eq!(db.type_of(&named), "video/mp2t");
        let secret = file(dir.path(), "secret", b"%PDF-1.4");
        std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o000)).unwrap();
        let readable = std::fs::File::open(&secret).is_ok();
        let got = db.type_of(&secret);
        assert_eq!(
            got,
            if readable {
                "application/pdf"
            } else {
                "application/octet-stream"
            }
        );
    }

    #[test]
    fn the_system_database_sniffs_real_files() {
        let Some(system) = MimeDb::system_if_read().or_else(|| {
            std::path::Path::new("/usr/share/mime/magic")
                .exists()
                .then(MimeDb::system)
        }) else {
            return;
        };
        let Ok(magic) = std::fs::read("/usr/share/mime/magic") else {
            return;
        };
        let whole = parse_magic(&magic);
        let sections = magic
            .split(|b| *b == b'\n')
            .filter(|l| l.starts_with(b"["))
            .count();
        assert!(
            whole.len() > 100 && whole.len() * 100 >= sections * 90,
            "{} of {sections} sections",
            whole.len()
        );
        let dir = tempfile::tempdir().unwrap();
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0";
        let at = |name: &str, bytes: &[u8]| system.type_of(&file(dir.path(), name, bytes));
        if system.types_of_head(png).is_empty() {
            return;
        }
        assert_eq!(system.canonical(&at("photo", png)), "image/png");
        assert_eq!(system.canonical(&at("photo.dat", png)), "image/png");
        assert_eq!(at("doc.bin", b"%PDF-1.7\n%\xe2\xe3\n"), "application/pdf");
        assert_eq!(
            at("noext", b"\x7fELF\x02\x01\x01\0"),
            "application/x-executable"
        );
        assert_eq!(
            system.canonical(&at("run", b"#!/bin/sh\necho hi\n")),
            "application/x-shellscript"
        );
        assert!(
            system
                .canonical(&at("bundle", b"PK\x03\x04\x14\0\0\0"))
                .ends_with("zip")
        );
        assert_eq!(at("plain", b"just words\n"), "text/plain");
    }
}
