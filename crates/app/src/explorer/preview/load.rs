// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use arke_core::archive::{ArchiveListing, archive_kind};
use arke_core::archive_path::in_archive;
use arke_core::filetype::{FileKind, file_kind, known_kind, preview_kind, sniffed_kind};
use arke_core::format::format_size;
use arke_core::site::off_disk;
use arke_core::text::decode_text;
use arke_core::{Entry, Fs};
use gpui::{Context, Pixels, point, px};

use super::super::{AppEvent, spawn_thread};
use super::markdown::{MdHead, MdView, Page, can_parse};
use super::office::{SlidesView, WorkbookView, load_office};
use super::pane::PreviewPane;
use super::text::{Reader, TextDoc, TextHead, TextSource, TextUpdate};
use super::{
    ARCHIVE_ITEMS, FOLDER_ITEMS, GzipInner, IMAGE_SIDE, LOADING_GRACE, MdImage, PREVIEW_DELAY,
    PageTurn, PdfPage, PdfView, Preview, PreviewBody, PreviewData, Saved, TEXT_HEAD,
    markdown_lines, saved_since, split_lines, turned,
};
use crate::shell::Shell;

#[derive(Default)]
pub(super) struct PdfCache;

thread_local! {
    static PDF_PAGES: std::cell::RefCell<std::collections::VecDeque<(PdfKey, PdfPage)>> =
        std::cell::RefCell::default();
}

pub(super) const PDF_CACHE: usize = 24;
pub(super) const PDF_CACHE_BYTES: usize = 96 << 20;

pub(super) const fn page_bytes(page: &PdfPage) -> usize {
    (page.width as usize) * (page.height as usize) * 4
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PdfKey {
    path: PathBuf,
    modified: Option<std::time::SystemTime>,
    size: u64,
    page: u32,
    target: (u32, u32),
}

impl PdfKey {
    fn new(path: &Path, entry: &Entry, page: u32, target: (u32, u32)) -> Self {
        Self {
            path: path.to_path_buf(),
            modified: entry.modified,
            size: entry.size,
            page,
            target,
        }
    }
}

impl PdfCache {
    pub(super) fn register_droppable(cx: &mut gpui::App) {
        crate::droppable::register(cx, "rendered PDF pages", Self::drop_pages);
    }

    fn drop_pages(cx: &mut gpui::App, _reason: crate::droppable::Reason) {
        let pages = PDF_PAGES.with_borrow_mut(std::mem::take);
        for (_, page) in pages {
            if Arc::strong_count(&page.image) == 1 {
                crate::media::drop_image_later(page.image, cx);
            }
        }
    }

    #[expect(
        clippy::unused_self,
        reason = "a tab's handle: the pages are shared by all tabs"
    )]
    fn get(&mut self, key: &PdfKey) -> Option<PdfPage> {
        PDF_PAGES.with_borrow_mut(|pages| {
            let ix = pages.iter().position(|(k, _)| {
                k.page == key.page
                    && k.size == key.size
                    && k.modified == key.modified
                    && k.path == key.path
                    && close_enough(k.target, key.target)
            })?;
            let hit = pages.remove(ix)?;
            let page = hit.1.clone();
            pages.push_back(hit);
            Some(page)
        })
    }

    #[expect(
        clippy::unused_self,
        reason = "a tab's handle: the pages are shared by all tabs"
    )]
    fn put(&mut self, key: PdfKey, page: PdfPage) {
        PDF_PAGES.with_borrow_mut(|pages| {
            pages.retain(|(k, _)| *k != key);
            pages.push_back((key, page));
            let mut bytes: usize = pages.iter().map(|(_, p)| page_bytes(p)).sum();
            while pages.len() > 1 && (pages.len() > PDF_CACHE || bytes > PDF_CACHE_BYTES) {
                if let Some((_, old)) = pages.pop_front() {
                    bytes -= page_bytes(&old);
                }
            }
        });
    }
}

pub(super) fn close_enough(have: (u32, u32), want: (u32, u32)) -> bool {
    let near = |a: u32, b: u32| a.abs_diff(b) * 10 <= b.max(1);
    near(have.0, want.0) && near(have.1, want.1)
}

pub(super) fn device_px(v: Pixels, scale: f32) -> u32 {
    (f32::from(v) * scale).round().max(1.) as u32
}

pub(super) fn page_serves(have: (u32, u32), image: (u32, u32), want: (u32, u32)) -> bool {
    close_enough(have, want) || super::pdf_pane::fills(image, want)
}

pub(super) fn load_pdf(
    shell: &dyn Shell,
    path: &Path,
    page: u32,
    target: (u32, u32),
) -> PreviewData {
    match shell.render_pdf(path, page, target) {
        Ok(render) => {
            let (width, height, pages) = (render.image.width, render.image.height, render.pages);
            crate::media::to_render_image(render.image).map_or_else(
                || PreviewData::Unreadable(t!("preview.pdf_unreadable").into_owned()),
                |image| PreviewData::Pdf {
                    page,
                    target,
                    render: PdfPage {
                        image,
                        width,
                        height,
                        pages,
                    },
                },
            )
        }
        Err(e) if e.pdf_component_missing() => {
            PreviewData::Unreadable(t!("preview.pdf_missing").into_owned())
        }
        Err(e) => {
            log::info!("pdf preview of {} failed: {e}", path.display());
            PreviewData::Unreadable(t!("preview.pdf_unreadable").into_owned())
        }
    }
}

pub(super) fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
}

pub(super) fn load_folder(
    fs: &dyn Fs,
    path: &Path,
    show_hidden: bool,
    sort: arke_core::SortSpec,
) -> PreviewData {
    let Ok(iter) = fs.read_dir(path) else {
        return PreviewData::Nothing;
    };
    let mut entries: Vec<Entry> = iter
        .filter_map(Result::ok)
        .filter(|e| !e.concealed(show_hidden))
        .collect();
    sort.sort(&mut entries);
    let total = entries.len();
    entries.truncate(FOLDER_ITEMS);
    PreviewData::Folder { entries, total }
}

pub(super) fn archive_preview(
    listing: Result<ArchiveListing, arke_core::archive::ArchiveError>,
) -> PreviewData {
    match listing {
        Ok(listing) => PreviewData::Archive(listing.into_tree_order()),
        Err(e) => PreviewData::Unreadable(e.to_string()),
    }
}

pub(super) const SVG_MAX_SOURCE: u64 = 8 * 1024 * 1024;
pub(super) const SVG_PROBE_SIDE: u32 = 512;

pub(super) const SVG_MAX_TAGS: usize = 150_000;

pub(super) fn svg_is_self_contained(bytes: &[u8]) -> bool {
    let mut tags = 0;
    let mut at = 0;
    while let Some(found) = bytes[at..].iter().position(|&b| b == b'<') {
        at += found + 1;
        tags += 1;
        if tags > SVG_MAX_TAGS {
            return false;
        }
        let name_len = bytes[at..]
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
            .count();
        let name = &bytes[at..at + name_len];
        let local = name
            .iter()
            .rposition(|&b| b == b':')
            .map_or(name, |colon| &name[colon + 1..]);
        if !(local == b"image" || local == b"feImage") {
            continue;
        }
        let rest = &bytes[at..];
        let mut quote = None;
        let end = rest
            .iter()
            .position(|&b| match (quote, b) {
                (None, b'"' | b'\'') => {
                    quote = Some(b);
                    false
                }
                (Some(q), _) if q == b => {
                    quote = None;
                    false
                }
                (None, b'>') => true,
                _ => false,
            })
            .unwrap_or(rest.len());
        let tag = &rest[..end];
        let mut from = 0;
        while let Some(h) = find(&tag[from..], b"href") {
            let value = tag[from + h + 4..]
                .iter()
                .skip_while(|b| b.is_ascii_whitespace())
                .skip(1)
                .skip_while(|b| b.is_ascii_whitespace())
                .skip(1)
                .copied()
                .take(5)
                .collect::<Vec<u8>>();
            if !(value.starts_with(b"#") || value.eq_ignore_ascii_case(b"data:")) {
                return false;
            }
            from += h + 4;
        }
    }
    true
}

pub(super) fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

pub(super) fn parse_svg_file(
    fs: &dyn Fs,
    renderer: &gpui::SvgRenderer,
    path: &Path,
    size: u64,
) -> Option<gpui::ParsedSvg> {
    if size == 0 || size > SVG_MAX_SOURCE {
        return None;
    }
    let bytes = fs.read(path, SVG_MAX_SOURCE).ok()?;
    if !svg_is_self_contained(&bytes) {
        return None;
    }
    renderer.parse_svg(&bytes).ok()
}

pub(super) fn load_svg(
    fs: &dyn Fs,
    renderer: &gpui::SvgRenderer,
    path: &Path,
    size: u64,
) -> PreviewData {
    use gpui::{DevicePixels, SvgSize};
    let device = |v: u32| DevicePixels(i32::try_from(v).unwrap_or(i32::MAX));
    let Some(parsed) = parse_svg_file(fs, renderer, path, size) else {
        return PreviewData::Nothing;
    };
    let Ok(probe) = renderer.render_parsed(
        &parsed,
        SvgSize::Size(gpui::size(device(SVG_PROBE_SIDE), device(SVG_PROBE_SIDE))),
    ) else {
        return PreviewData::Nothing;
    };
    let probe_size = probe.size(0);
    let aspect = u32::try_from(probe_size.width.0).unwrap_or(1).max(1) as f32
        / u32::try_from(probe_size.height.0).unwrap_or(1).max(1) as f32;
    let picture = if aspect >= 1. {
        renderer.render_parsed(
            &parsed,
            SvgSize::Size(gpui::size(device(IMAGE_SIDE), device(IMAGE_SIDE))),
        )
    } else {
        let width = (IMAGE_SIDE as f32 * aspect).round().max(1.) as u32;
        renderer.render_parsed(
            &parsed,
            SvgSize::ExactSize(gpui::size(device(width), device(IMAGE_SIDE))),
        )
    };
    let Ok(image) = picture else {
        return PreviewData::Nothing;
    };
    let rendered_size = image.size(0);
    PreviewData::Image {
        width: u32::try_from(rendered_size.width.0).unwrap_or(1),
        height: u32::try_from(rendered_size.height.0).unwrap_or(1),
        image,
        info: None,
    }
}

pub(super) fn load_gzip(fs: &dyn Fs, shell: &dyn Shell, path: &Path, entry: &Entry) -> PreviewData {
    if off_disk(path) {
        return PreviewData::Nothing;
    }
    let Ok(reader) = fs.open(path) else {
        return PreviewData::Nothing;
    };
    let Ok(info) = arke_core::gzip::inspect(reader, TEXT_HEAD) else {
        return PreviewData::Nothing;
    };
    let name = info.name.unwrap_or_else(|| {
        let stem = entry
            .name
            .get(..entry.name.len().saturating_sub(".gz".len()))
            .unwrap_or_default();
        let name = if stem.is_empty() { &entry.name } else { stem };
        name.to_owned()
    });
    let decode = |bytes: &[u8]| shell.decode_ansi(bytes);
    let text = if info.head.is_empty() {
        None
    } else {
        decode_text(&info.head, &decode).map(|(text, encoding)| {
            let marks = Path::new(&name)
                .extension()
                .and_then(|e| e.to_str())
                .and_then(arke_core::highlight::lang_for)
                .map_or_default(|lang| arke_core::highlight::highlight(&text, lang));
            (split_lines(&text, &marks), encoding)
        })
    };
    PreviewData::Gzip {
        inner: GzipInner {
            name,
            size: info.size,
        },
        text,
    }
}

pub(super) fn gzip_summary(inner: &GzipInner) -> String {
    match inner.size {
        Some(size) => format!("{} ({})", inner.name, format_size(size)),
        None => inner.name.clone(),
    }
}

pub(super) fn markdown_page(text: &str) -> Page {
    let placeholder = t!("preview.md_image");
    Page::new(arke_core::markdown::parse_with(
        &markdown_lines(text),
        &placeholder,
    ))
}

const MD_IMAGE_SIDE: u32 = 1000;

pub(super) fn markdown_picture(
    fs: &dyn Fs,
    dir: &Path,
    inside: Option<&Path>,
    src: &str,
) -> Option<MdImage> {
    let path = dir.join(arke_core::markdown::local_image_path(src)?);
    if let (Ok(real), Some(inside)) = (std::fs::canonicalize(&path), inside)
        && !real.starts_with(inside)
    {
        return None;
    }
    let bytes = fs
        .read(&path, arke_core::filetype::MAX_THUMBNAIL_SOURCE)
        .ok()?;
    let photo = arke_core::thumbs::decode_photo(&bytes, MD_IMAGE_SIDE).ok()?;
    let (width, height) = (photo.image.width, photo.image.height);
    let image = crate::media::to_render_image(photo.image)?;
    Some(MdImage {
        image,
        width,
        height,
    })
}

pub(super) fn picture_data(picture: arke_core::thumbs::Thumbnail) -> PreviewData {
    let (width, height) = (picture.width, picture.height);
    crate::media::to_render_image(picture).map_or(PreviewData::Nothing, |image| {
        PreviewData::Image {
            image,
            width,
            height,
            info: None,
        }
    })
}

fn photo_data(photo: arke_core::thumbs::Photo) -> PreviewData {
    crate::media::to_render_image(photo.image).map_or(PreviewData::Nothing, |image| {
        PreviewData::Image {
            image,
            width: photo.width,
            height: photo.height,
            info: photo.info,
        }
    })
}

static NO_SIZE_LOGGED: arke_core::once::Seen = arke_core::once::Seen::new();

fn shell_picture(fs: &dyn Fs, shell: &dyn Shell, path: &Path, entry: &Entry) -> PreviewData {
    let Some(picture) = shell.video_thumbnail(path, IMAGE_SIDE).ok().flatten() else {
        return PreviewData::Nothing;
    };
    let jxl = arke_core::filetype::is_jxl_extension(entry.extension());
    if !jxl && !arke_core::filetype::can_read_photo_header(entry) {
        return picture_data(picture);
    }
    let cache = crate::media::thumb_cache();
    let meta = arke_core::photo_meta::load(cache, fs, path, entry.modified, entry.size);
    if meta.aspect().is_none() {
        return if jxl {
            if NO_SIZE_LOGGED.first("jxl") {
                log::info!(
                    "preview: {} has no readable size (header not a JPEG XL one, or the read \
                     failed), so no preview; it is read again next time",
                    path.display()
                );
            }
            PreviewData::Nothing
        } else {
            picture_data(picture)
        };
    }
    crate::media::to_render_image(picture).map_or(PreviewData::Nothing, |image| {
        PreviewData::Image {
            image,
            width: meta.width,
            height: meta.height,
            info: None,
        }
    })
}

fn unseen_size(
    fs: &dyn Fs,
    path: &Path,
    entry: &Entry,
) -> Option<arke_core::media_info::MediaDetails> {
    if !arke_core::filetype::is_jxl_extension(entry.extension())
        || !arke_core::filetype::can_read_photo_header(entry)
    {
        return None;
    }
    let cache = crate::media::thumb_cache();
    let meta = arke_core::photo_meta::load(cache, fs, path, entry.modified, entry.size);
    meta.aspect()?;
    Some(arke_core::media_info::MediaDetails {
        width: Some(meta.width),
        height: Some(meta.height),
        ..Default::default()
    })
}

pub(super) fn shows_pixel_size(path: &Path, entry: &Entry) -> bool {
    let ext = entry.extension();
    let kind = known_kind(path, entry);
    !matches!(kind, FileKind::Video | FileKind::Audio | FileKind::Font)
        && (kind == FileKind::Image || !arke_core::filetype::is_unknown_type(entry))
        && ext != "svg"
        && (!arke_core::filetype::is_shell_image_extension(ext)
            || arke_core::filetype::is_jxl_extension(ext))
        && arke_core::filetype::design_file(ext).is_none()
}

type MediaDetailsCache = arke_core::recent::Recent<
    (PathBuf, Option<std::time::SystemTime>, u64),
    Option<arke_core::media_info::MediaDetails>,
>;
static MEDIA_DETAILS: std::sync::LazyLock<parking_lot::Mutex<MediaDetailsCache>> =
    std::sync::LazyLock::new(|| parking_lot::Mutex::new(MediaDetailsCache::new(256)));

pub(in crate::explorer) fn media_details_of(
    shell: &dyn Shell,
    path: &Path,
    entry: &Entry,
) -> Option<arke_core::media_info::MediaDetails> {
    if !matches!(known_kind(path, entry), FileKind::Video | FileKind::Audio)
        || entry.is_cloud_placeholder()
        || entry.size == 0
        || off_disk(path)
    {
        return None;
    }
    let key = (path.to_path_buf(), entry.modified, entry.size);
    let cached = MEDIA_DETAILS.lock().get(&key).copied();
    if let Some(known) = cached {
        return known;
    }
    let read = shell.media_details(path).ok()?;
    MEDIA_DETAILS.lock().insert(key, read);
    read
}

fn load_archive(
    fs: &dyn Fs,
    shell: &dyn Shell,
    path: &Path,
    entry: &Entry,
    archive: arke_core::archive::ArchiveKind,
) -> PreviewData {
    let decode = |bytes: &[u8]| shell.decode_ansi(bytes);
    let remote = off_disk(path);
    let by_path = |archive| {
        archive_preview(arke_core::archive::list_path(
            archive,
            path,
            ARCHIVE_ITEMS,
            &decode,
        ))
    };
    if archive.needs_path() || entry.name.ends_with(".001") {
        if remote {
            return PreviewData::Nothing;
        }
        return by_path(archive);
    }
    let Ok(reader) = fs.open(path) else {
        return PreviewData::Nothing;
    };
    let mut reader = std::io::BufReader::with_capacity(8 << 10, reader);
    let head = std::io::BufRead::fill_buf(&mut reader).unwrap_or_default();
    let head = &head[..head.len().min(arke_core::archive::HEAD_LEN)];
    let archive = arke_core::archive::kind_by_head(head).unwrap_or(archive);
    if archive.needs_path() {
        return if remote {
            PreviewData::Nothing
        } else {
            by_path(archive)
        };
    }
    let listing = arke_core::archive::list(archive, reader, ARCHIVE_ITEMS, &decode);
    archive_preview(match listing {
        Err(arke_core::archive::ArchiveError::NotZip { .. }) if !remote => {
            arke_core::archive::list_path(archive, path, ARCHIVE_ITEMS, &decode)
        }
        listing => listing,
    })
}

const UNPACK_MAX: u64 = 512 << 20;

enum Refused {
    Locked,
    TooLarge,
    Failed(String),
    MovedOn,
}

fn wants_file(kind: FileKind, entry: &Entry) -> bool {
    if arke_core::office::office_kind(&entry.name).is_some() {
        return false;
    }
    if let Some(archive) = archive_kind(&entry.name) {
        return archive.needs_path() || entry.name.ends_with(".001");
    }
    entry.extension() == "gz"
        || arke_core::filetype::design_file(entry.extension()).is_some()
        || arke_core::filetype::can_raw_thumbnail(entry)
        || arke_core::filetype::can_shell_image_thumbnail(entry)
        || matches!(kind, FileKind::Pdf | FileKind::Video | FileKind::Audio)
}

fn readable(
    fs: &dyn Fs,
    shell: &dyn Shell,
    path: &Path,
    entry: &Entry,
    unpacking: &crate::shell::OpProgress,
) -> Result<PathBuf, Refused> {
    if !in_archive(path) || entry.is_dir_like() {
        return Ok(path.to_path_buf());
    }
    if shell.needs_password(path) {
        return Err(Refused::Locked);
    }
    if !wants_file(sniffed_kind(fs, path, entry), entry) {
        return Ok(path.to_path_buf());
    }
    if entry.size > UNPACK_MAX {
        return Err(Refused::TooLarge);
    }
    match shell.local_copies(&[path.to_path_buf()], false, unpacking) {
        Ok(mut copies) => copies.pop().ok_or(Refused::MovedOn),
        Err(error) if error.is_cancelled() => Err(Refused::MovedOn),
        Err(error) => Err(Refused::Failed(error.to_string())),
    }
}

pub(super) fn load(
    fs: &dyn Fs,
    shell: &dyn Shell,
    path: &Path,
    entry: &Entry,
    show_hidden: bool,
    sort: arke_core::SortSpec,
    pdf_target: (u32, u32),
    svg: &gpui::SvgRenderer,
) -> PreviewData {
    let kind = preview_kind(fs, path, entry);
    let size = entry.size;
    if entry.is_dir_like() {
        return load_folder(fs, path, show_hidden, sort);
    }
    if let Some(office) = arke_core::office::office_kind(&entry.name) {
        return load_office(fs, path, size, office, 0);
    }
    if let Some(archive) = archive_kind(&entry.name) {
        return load_archive(fs, shell, path, entry, archive);
    }
    if entry.extension() == "gz" {
        return load_gzip(fs, shell, path, entry);
    }
    if let Some(design) = arke_core::filetype::design_file(entry.extension())
        .filter(|_| arke_core::filetype::can_design_thumbnail(entry))
        .filter(|_| !off_disk(path))
    {
        return arke_core::thumbs::design_thumbnail(fs, path, design, IMAGE_SIDE)
            .map_or_else(|| windows_picture(fs, shell, path, entry), picture_data);
    }
    if arke_core::filetype::can_raw_thumbnail(entry) && !off_disk(path) {
        return arke_core::thumbs::raw_photo(fs, path, IMAGE_SIDE)
            .map_or(PreviewData::Nothing, photo_data);
    }
    if let Some(picture) = handler_picture(fs, shell, path, entry, kind) {
        return picture;
    }
    match kind {
        FileKind::Image if entry.extension() == "svg" => load_svg(fs, svg, path, size),
        FileKind::Image if arke_core::filetype::can_shell_image_thumbnail(entry) => {
            shell_picture(fs, shell, path, entry)
        }
        FileKind::Image
            if arke_core::filetype::can_oversized_thumbnail(entry) && !off_disk(path) =>
        {
            shell_picture(fs, shell, path, entry)
        }
        FileKind::Image if size <= arke_core::filetype::MAX_THUMBNAIL_SOURCE => {
            let Ok(bytes) = fs.read(path, arke_core::filetype::MAX_THUMBNAIL_SOURCE) else {
                return PreviewData::Nothing;
            };
            match arke_core::thumbs::decode_photo(&bytes, IMAGE_SIDE) {
                Ok(photo) => photo_data(photo),
                Err(error) => {
                    note_undecoded(path, size, &error);
                    windows_picture(fs, shell, path, entry)
                }
            }
        }
        FileKind::Pdf => match load_pdf(shell, path, 0, pdf_target) {
            PreviewData::Unreadable(why) => match windows_picture(fs, shell, path, entry) {
                PreviewData::Nothing => PreviewData::Unreadable(why),
                picture => picture,
            },
            page => page,
        },
        FileKind::Video | FileKind::Audio if size > 0 && !entry.is_cloud_placeholder() => shell
            .video_thumbnail(path, IMAGE_SIDE)
            .ok()
            .flatten()
            .map_or(PreviewData::Nothing, picture_data),
        FileKind::Text | FileKind::Code => load_text(fs, shell, path, entry),
        #[cfg(target_os = "macos")]
        _ if size > 0 && !entry.is_cloud_placeholder() && !off_disk(path) => shell
            .video_thumbnail(path, IMAGE_SIDE)
            .ok()
            .flatten()
            .map_or(PreviewData::Nothing, picture_data),
        _ => PreviewData::Nothing,
    }
}

fn handler_picture(
    fs: &dyn Fs,
    shell: &dyn Shell,
    path: &Path,
    entry: &Entry,
    kind: FileKind,
) -> Option<PreviewData> {
    let asks = matches!(
        kind,
        FileKind::Other | FileKind::Font | FileKind::Text | FileKind::Code
    ) && arke_core::filetype::can_handler_thumbnail(entry)
        && crate::type_facts::THUMBNAILS.look_up(entry.extension());
    asks.then(|| windows_picture(fs, shell, path, entry))
        .filter(|picture| !matches!(picture, PreviewData::Nothing))
}

fn load_text(fs: &dyn Fs, shell: &dyn Shell, path: &Path, entry: &Entry) -> PreviewData {
    let Ok(bytes) = fs.read_head(path, TEXT_HEAD) else {
        return PreviewData::Nothing;
    };
    let decode = |bytes: &[u8]| shell.decode_ansi(bytes);
    let decoded = decode_text(&bytes, &decode);
    note_decoding(
        path,
        &bytes,
        decoded.as_ref().map(|(_, encoding)| *encoding),
    );
    let decoded = decoded.filter(|(text, _)| {
        !arke_core::filetype::is_unknown_type(entry)
            || text
                .chars()
                .all(|c| arke_core::filetype::is_text_unit(c.into()))
    });
    let Some((text, encoding)) = decoded else {
        return PreviewData::Nothing;
    };
    let goes_on = entry.size.max(bytes.len() as u64) > TEXT_HEAD;
    if is_markdown(path) && (!goes_on || can_parse(entry.size)) {
        return PreviewData::Markdown(MdHead {
            page: markdown_page(&text),
            rest: goes_on.then(|| path.to_path_buf()),
        });
    }
    let lang = path
        .extension()
        .and_then(|e| e.to_str())
        .and_then(arke_core::highlight::lang_for);
    let marks = lang.map_or_default(|lang| arke_core::highlight::highlight(&text, lang));
    let more = bytes.len() as u64 >= TEXT_HEAD && {
        let file = arke_core::archive_path::holding_file(path);
        !off_disk(&file) && !arke_core::fs::is_network_path(&file)
    };
    PreviewData::Text(TextHead {
        lines: split_lines(&text, &marks),
        encoding,
        source: more.then(|| TextSource {
            path: path.to_path_buf(),
            first: arke_core::text::bom_len(&bytes) as u64,
            encoding,
            lang,
        }),
    })
}

static UNDECODED_LOGGED: arke_core::once::Seen = arke_core::once::Seen::new();

fn note_undecoded(path: &Path, size: u64, error: &arke_core::thumbs::DecodeError) {
    if UNDECODED_LOGGED.first(&format!("{} {size}", path.display())) {
        log::info!(
            "preview: {} ({size} bytes) not decoded: {error}",
            path.file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
        );
    }
}

fn windows_picture(fs: &dyn Fs, shell: &dyn Shell, path: &Path, entry: &Entry) -> PreviewData {
    let may_try = !off_disk(path)
        && !entry.is_cloud_placeholder()
        && entry.size > 0
        && entry.size <= arke_core::filetype::MAX_OVERSIZED_SOURCE;
    if may_try {
        shell_picture(fs, shell, path, entry)
    } else {
        PreviewData::Nothing
    }
}

static DECODINGS_LOGGED: arke_core::once::Seen = arke_core::once::Seen::new();

fn decoding_note(
    path: &Path,
    bytes: &[u8],
    found: Option<arke_core::text::TextEncoding>,
) -> Option<(String, String)> {
    use arke_core::text::{TextEncoding, decode_route};
    match found {
        Some(TextEncoding::Utf8) => None,
        Some(encoding) => {
            let (label, route) = (encoding.label(), decode_route(bytes, encoding));
            Some((
                format!("{label}: {route}"),
                format!("preview: {} decoded as {label} ({route})", path.display()),
            ))
        }
        None => Some((
            "undecodable".to_owned(),
            format!(
                "preview: {} not decoded as text (it looks binary); no text shown",
                path.display()
            ),
        )),
    }
}

fn note_decoding(path: &Path, bytes: &[u8], found: Option<arke_core::text::TextEncoding>) {
    if let Some((case, line)) = decoding_note(path, bytes, found)
        && DECODINGS_LOGGED.first(&case)
    {
        log::info!("{line}");
    }
}

impl PreviewPane {
    pub(in crate::explorer) fn show(
        &mut self,
        path: PathBuf,
        entry: Entry,
        cx: &mut Context<Self>,
    ) {
        let pdf_target = self.pdf_target();
        let mut same_item = false;
        if let Some(preview) = self.preview.as_mut().filter(|p| p.path == path) {
            let change = saved_since(&preview.entry, &entry);
            if change != Saved::Same {
                let created = preview.entry.created;
                preview.entry = entry.clone();
                preview.entry.created = preview.entry.created.or(created);
            }
            if change != Saved::Content {
                self.sync_same_item(pdf_target, change == Saved::Details, cx);
                return;
            }
            same_item = true;
        }
        if !same_item {
            self.reset_zoom(cx);
        }
        self.start_preview(path, entry, pdf_target, cx);
    }

    pub(super) fn sync_same_item(
        &mut self,
        pdf_target: (u32, u32),
        details: bool,
        cx: &mut Context<Self>,
    ) {
        if details {
            cx.notify();
        }
        if let Some(PreviewBody::Pdf(view)) = self.preview.as_ref().map(|p| &p.body)
            && view.pending.is_none()
            && !page_serves(
                view.target,
                (view.render.width, view.render.height),
                pdf_target,
            )
        {
            let page = view.page;
            self.request_pdf_page(page, cx);
        }
    }

    #[expect(clippy::too_many_lines, reason = "each kind of preview, in order")]
    pub(super) fn start_preview(
        &mut self,
        path: PathBuf,
        entry: Entry,
        pdf_target: (u32, u32),
        cx: &mut Context<Self>,
    ) {
        let generation = self.previewer.next_generation();
        let show_hidden = self.props.show_hidden;
        let sort = self.props.sort;
        let target = entry.clone();
        if file_kind(&entry) == FileKind::Pdf
            && !entry.is_cloud_placeholder()
            && let Some(render) = self
                .previewer
                .pdf_cache
                .get(&PdfKey::new(&path, &entry, 0, pdf_target))
        {
            self.set_preview(
                Some(Preview {
                    path,
                    entry,
                    body: PreviewBody::Pdf(PdfView {
                        page: 0,
                        render,
                        target: pdf_target,
                        pending: None,
                        pane: super::pdf_pane::PanePages::default(),
                    }),
                }),
                cx,
            );
            return;
        }
        if entry.is_cloud_placeholder() {
            self.set_preview(
                Some(Preview {
                    path,
                    entry,
                    body: PreviewBody::Cloud,
                }),
                cx,
            );
            return;
        }
        self.set_preview(
            Some(Preview {
                path: path.clone(),
                entry,
                body: PreviewBody::Loading(std::time::Instant::now()),
            }),
            cx,
        );
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LOADING_GRACE).await;
            let _ = this.update(cx, |this, cx| {
                if this.previewer.generation == generation
                    && matches!(
                        this.preview.as_ref().map(|p| &p.body),
                        Some(PreviewBody::Loading(_))
                    )
                {
                    cx.notify();
                }
            });
        })
        .detach();
        let fs = Arc::clone(&self.services.fs);
        let shell = Arc::clone(&self.services.shell);
        let tx = self.events_tx.clone();
        let unpacking = Arc::clone(&self.previewer.unpacking);
        let svg = cx.svg_renderer();
        self.previewer.task = Some(cx.spawn(async move |this, cx| {
            if !PREVIEW_DELAY.is_zero() {
                cx.background_executor().timer(PREVIEW_DELAY).await;
            }
            let still = this
                .read_with(cx, |this, _| this.previewer.generation == generation)
                .unwrap_or(false);
            if !still {
                return;
            }
            cx.update(|cx| crate::tags::ask_of(&path, cx));
            spawn_thread("preview", move || {
                if target.created.is_none()
                    && !off_disk(&path)
                    && let Some(created) = fs.stat(&path).ok().and_then(|e| e.created)
                {
                    let _ = tx.send(AppEvent::PreviewCreated {
                        generation,
                        created,
                    });
                }
                let file = match readable(&*fs, &*shell, &path, &target, &unpacking) {
                    Ok(file) => file,
                    Err(refused) => {
                        let data = match refused {
                            Refused::Locked => PreviewData::Locked,
                            Refused::TooLarge => {
                                let reason = t!("preview.office_too_large");
                                PreviewData::Unreadable(reason.into_owned())
                            }
                            Refused::Failed(reason) => PreviewData::Unreadable(reason),
                            Refused::MovedOn => return,
                        };
                        let _ = tx.send(AppEvent::Preview { generation, data });
                        return;
                    }
                };
                if file != path {
                    let copy = file.clone();
                    let _ = tx.send(AppEvent::PreviewUnpacked { generation, copy });
                }
                let data = load(
                    fs.as_ref(),
                    shell.as_ref(),
                    &file,
                    &target,
                    show_hidden,
                    sort,
                    pdf_target,
                    &svg,
                );
                let unseen = matches!(data, PreviewData::Nothing);
                let _ = tx.send(AppEvent::Preview { generation, data });
                if unseen && let Some(details) = unseen_size(fs.as_ref(), &path, &target) {
                    let _ = tx.send(AppEvent::PreviewMedia {
                        generation,
                        details,
                    });
                }
                if arke_core::filetype::can_read_version(&target)
                    && let Some(program) = shell.program_version(&file)
                {
                    let _ = tx.send(AppEvent::PreviewProgram {
                        generation,
                        program,
                    });
                }
                if let Some(details) = media_details_of(shell.as_ref(), &file, &target) {
                    let _ = tx.send(AppEvent::PreviewMedia {
                        generation,
                        details,
                    });
                }
            });
        }));
    }

    pub(super) fn on_disk<'a>(&'a self, path: &'a Path) -> Option<&'a Path> {
        if !off_disk(path) {
            return Some(path);
        }
        let unpacked = self.previewer.unpacked.as_ref();
        unpacked
            .filter(|(of, _)| of == path)
            .map(|(_, copy)| copy.as_path())
    }

    pub(in crate::explorer) fn unpacked(&mut self, generation: u64, copy: PathBuf) {
        if generation == self.previewer.generation
            && let Some(preview) = &self.preview
        {
            self.previewer.unpacked = Some((preview.path.clone(), copy));
        }
    }

    fn release_leaving(&mut self, cx: &mut Context<Self>) {
        if let Some(Preview {
            body: PreviewBody::Image { image, .. },
            ..
        }) = self.previewer.leaving.take()
        {
            crate::media::drop_image_later(image, cx);
        }
    }

    pub(super) fn set_preview(&mut self, preview: Option<Preview>, cx: &mut Context<Self>) {
        self.reset_text_selection();
        self.previewer.stop_folder_total();
        if preview.is_none() {
            self.previewer.stop_unpacking();
        }
        let loading = preview
            .as_ref()
            .is_some_and(|p| matches!(p.body, PreviewBody::Loading(_)));
        let picture_shown = matches!(
            self.preview.as_ref().map(|p| &p.body),
            Some(PreviewBody::Image { .. })
        );
        if !loading || picture_shown {
            self.release_leaving(cx);
        }
        if loading && picture_shown {
            self.previewer.leaving = self.preview.take();
        }
        match self.preview.take() {
            Some(Preview {
                body: PreviewBody::Image { image, .. },
                ..
            }) => crate::media::drop_image_later(image, cx),
            Some(Preview {
                body: PreviewBody::Pdf(view),
                ..
            }) => {
                view.pane.release(cx);
                crate::media::drop_image_later(view.render.image, cx);
            }
            Some(Preview {
                body: PreviewBody::Slides(view),
                ..
            }) => view.drop_thumb(cx),
            Some(Preview {
                body: PreviewBody::Markdown(view),
                ..
            }) => {
                for image in view.take_pictures() {
                    crate::media::drop_image_later(image, cx);
                }
            }
            _ => {}
        }
        if self.preview.as_ref().map(|p| &p.path) != preview.as_ref().map(|p| &p.path) {
            self.previewer.scroll.set_offset(point(px(0.), px(0.)));
            self.previewer.look_scroll.set_offset(point(px(0.), px(0.)));
        }
        self.preview = preview;
    }

    pub(in crate::explorer) fn handle_preview(
        &mut self,
        generation: u64,
        data: PreviewData,
        cx: &mut Context<Self>,
    ) {
        if generation != self.previewer.generation {
            match data {
                PreviewData::Image { image, .. }
                | PreviewData::Slides {
                    thumb: Some(image), ..
                } => crate::media::drop_image_later(image, cx),
                _ => {}
            }
            return;
        }
        if self.handle_pdf_page(&data, cx) {
            return;
        }
        let Some(data) = self.handle_sheet(data, cx) else {
            return;
        };
        self.reset_text_selection();
        self.release_leaving(cx);
        let folder = matches!(data, PreviewData::Folder { .. });
        let reader = Reader {
            fs: Arc::clone(&self.services.fs),
            shell: Arc::clone(&self.services.shell),
            tx: self.events_tx.clone(),
        };
        if let Some(preview) = self.preview.as_mut() {
            preview.body = match data {
                PreviewData::Image {
                    image,
                    width,
                    height,
                    info,
                } => PreviewBody::Image {
                    image,
                    width,
                    height,
                    info,
                },
                PreviewData::Text(head) => PreviewBody::Text {
                    encoding: head.encoding,
                    doc: Rc::new(TextDoc::new(generation, head, Some(reader))),
                    inner: None,
                },
                PreviewData::Gzip { inner, text } => match text {
                    Some((lines, encoding)) => PreviewBody::Text {
                        doc: Rc::new(TextDoc::new(
                            generation,
                            TextHead {
                                lines,
                                encoding,
                                source: None,
                            },
                            None,
                        )),
                        encoding,
                        inner: Some(inner),
                    },
                    None => PreviewBody::Gzip(inner),
                },
                PreviewData::Pdf {
                    page,
                    target,
                    render,
                } => {
                    self.previewer.pdf_cache.put(
                        PdfKey::new(&preview.path, &preview.entry, page, target),
                        render.clone(),
                    );
                    PreviewBody::Pdf(PdfView {
                        page,
                        render,
                        target,
                        pending: None,
                        pane: super::pdf_pane::PanePages::default(),
                    })
                }
                PreviewData::Markdown(head) => PreviewBody::Markdown(Rc::new(MdView::new(
                    generation,
                    &preview.path,
                    head,
                    reader,
                ))),
                PreviewData::Archive(listing) => PreviewBody::Archive(Arc::new(listing)),
                PreviewData::Folder { entries, total } => PreviewBody::Folder {
                    entries: Arc::new(entries),
                    total,
                },
                PreviewData::Document(doc) => PreviewBody::Document(Arc::new(doc)),
                PreviewData::Workbook(book) => PreviewBody::Workbook(WorkbookView::new(book)),
                PreviewData::Slides { deck, thumb } => {
                    PreviewBody::Slides(SlidesView::new(deck, thumb))
                }
                PreviewData::Unreadable(reason) => PreviewBody::Unreadable(reason.into()),
                PreviewData::Locked => PreviewBody::Locked,
                PreviewData::Nothing => PreviewBody::Nothing,
            };
            cx.notify();
        }
        if folder {
            self.start_folder_total(cx);
        }
    }

    fn markdown_shown(&self, generation: u64) -> Option<Rc<MdView>> {
        match &self.preview.as_ref()?.body {
            PreviewBody::Markdown(view) if view.generation == generation => Some(Rc::clone(view)),
            _ => None,
        }
    }

    pub(in crate::explorer) fn handle_preview_picture(
        &self,
        generation: u64,
        src: String,
        picture: MdImage,
        cx: &mut Context<Self>,
    ) {
        let gone = match self.markdown_shown(generation) {
            Some(view) => {
                cx.notify();
                view.add_picture(src, picture)
            }
            None => vec![picture.image],
        };
        for image in gone {
            crate::media::drop_image_later(image, cx);
        }
    }

    pub(in crate::explorer) fn handle_preview_markdown(
        &self,
        generation: u64,
        page: Page,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.markdown_shown(generation) else {
            return;
        };
        let selects = [&self.previewer.pane_select, &self.previewer.look_select];
        let last = selects
            .iter()
            .filter_map(|s| s.selected())
            .map(|(_, to)| to.piece);
        if !view.set_whole(page, last.max()) {
            self.reset_text_selection();
        }
        cx.notify();
    }

    pub(in crate::explorer) fn handle_preview_text(
        &mut self,
        generation: u64,
        update: TextUpdate,
        cx: &mut Context<Self>,
    ) {
        if let Some(Preview {
            body: PreviewBody::Text { doc, .. },
            ..
        }) = &self.preview
            && doc.generation == generation
        {
            doc.apply(update);
            cx.notify();
        }
    }

    #[cfg(test)]
    pub(crate) fn show_loading_for_test(
        &mut self,
        path: PathBuf,
        entry: Entry,
        since: std::time::Instant,
        cx: &mut Context<Self>,
    ) {
        self.previewer.drop_read();
        self.preview = Some(Preview {
            path,
            entry,
            body: PreviewBody::Loading(since),
        });
        cx.notify();
    }

    pub(in crate::explorer) fn handle_preview_media(
        &mut self,
        generation: u64,
        details: arke_core::media_info::MediaDetails,
        cx: &mut Context<Self>,
    ) {
        if generation != self.previewer.generation {
            return;
        }
        self.previewer.media = Some((generation, details));
        cx.notify();
    }

    pub(in crate::explorer) fn handle_preview_program(
        &mut self,
        generation: u64,
        program: crate::shell::ProgramVersion,
        cx: &mut Context<Self>,
    ) {
        if generation == self.previewer.generation {
            self.previewer.program = Some((generation, program));
            cx.notify();
        }
    }

    pub(super) fn program_shown(&self) -> Option<&crate::shell::ProgramVersion> {
        self.previewer
            .program
            .as_ref()
            .filter(|(generation, _)| *generation == self.previewer.generation)
            .map(|(_, program)| program)
    }

    pub(crate) fn media_shown(&self) -> Option<&arke_core::media_info::MediaDetails> {
        self.previewer
            .media
            .as_ref()
            .filter(|(generation, _)| *generation == self.previewer.generation)
            .map(|(_, details)| details)
    }

    pub(in crate::explorer) fn handle_preview_created(
        &mut self,
        generation: u64,
        created: std::time::SystemTime,
        cx: &mut Context<Self>,
    ) {
        if generation != self.previewer.generation {
            return;
        }
        if let Some(preview) = self.preview.as_mut() {
            preview.entry.created = Some(created);
            cx.notify();
        }
    }

    pub(super) fn pdf_target(&self) -> (u32, u32) {
        let scale = self.props.screen.1;
        let area = if self.props.look_open {
            self.look_pdf_box(scale)
        } else {
            let w = self.pane_frame_w();
            gpui::size(w, self.pdf_frame_cap_h(w))
        };
        (device_px(area.width, scale), device_px(area.height, scale))
    }

    pub(super) fn request_pdf_page(&mut self, page: u32, cx: &mut Context<Self>) {
        let target = self.pdf_target();
        let generation = self.previewer.generation;
        let Some(preview) = self.preview.as_mut() else {
            return;
        };
        let PreviewBody::Pdf(view) = &mut preview.body else {
            return;
        };
        if let Some(render) =
            self.previewer
                .pdf_cache
                .get(&PdfKey::new(&preview.path, &preview.entry, page, target))
        {
            let old = std::mem::replace(&mut view.render, render);
            view.page = page;
            view.target = target;
            view.pending = None;
            crate::media::drop_image_later(old.image, cx);
            cx.notify();
            return;
        }
        view.pending = Some((page, target));
        let path = preview.path.clone();
        let shell = Arc::clone(&self.services.shell);
        let tx = self.events_tx.clone();
        spawn_thread("pdf-page", move || {
            let data = load_pdf(shell.as_ref(), &path, page, target);
            let _ = tx.send(AppEvent::Preview { generation, data });
        });
        cx.notify();
    }

    pub(super) fn handle_pdf_page(&mut self, data: &PreviewData, cx: &mut Context<Self>) -> bool {
        let Some(preview) = self.preview.as_mut() else {
            return false;
        };
        let PreviewBody::Pdf(view) = &mut preview.body else {
            return false;
        };
        match data {
            PreviewData::Pdf {
                page,
                target,
                render,
            } => {
                self.previewer.pdf_cache.put(
                    PdfKey::new(&preview.path, &preview.entry, *page, *target),
                    render.clone(),
                );
                if view.pending == Some((*page, *target)) {
                    let old = std::mem::replace(&mut view.render, render.clone());
                    view.page = *page;
                    view.target = *target;
                    view.pending = None;
                    crate::media::drop_image_later(old.image, cx);
                    cx.notify();
                }
            }
            _ => view.pending = None,
        }
        true
    }

    pub(in crate::explorer) fn turn_pdf_page(
        &mut self,
        turn: PageTurn,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.props.look_open {
            return false;
        }
        if let Some(used) = self.turn_slide(turn, cx) {
            return used;
        }
        let Some(PreviewBody::Pdf(view)) = self.preview.as_ref().map(|p| &p.body) else {
            return false;
        };
        if view.render.pages < 2 {
            return false;
        }
        let from = view.pending.map_or(view.page, |(page, _)| page);
        if let Some(page) = turned(from, view.render.pages, turn) {
            self.request_pdf_page(page, cx);
        }
        true
    }
}

#[cfg(test)]
mod pdf_tests {
    use super::*;

    #[test]
    fn sizes_within_ten_percent_are_close_enough() {
        assert!(close_enough((1000, 800), (1000, 800)));
        assert!(close_enough((950, 800), (1000, 820)));
        assert!(!close_enough((500, 400), (1000, 800)));
        assert!(!close_enough((1000, 800), (1000, 1000)));
    }

    #[test]
    fn logical_lengths_become_device_pixels() {
        let px = gpui::px;
        assert_eq!(device_px(px(392.), 1.), 392);
        assert_eq!(device_px(px(392.), 1.5), 588);
        assert_eq!(device_px(px(100.), 1.25), 125);
        assert_eq!(device_px(Pixels::ZERO, 2.), 1, "never an empty box");
    }

    #[test]
    fn the_page_box_follows_the_frame_the_layout_gives() {
        use super::super::pane::frame_cap_h;
        let px = gpui::px;
        let (auto, screen) = (px(570.), px(1000.));
        assert_eq!(frame_cap_h(auto, screen, false, None), auto);
        assert_eq!(frame_cap_h(auto, screen, false, Some(px(700.))), px(700.));
        assert_eq!(frame_cap_h(auto, screen, true, None), screen);
        assert_eq!(frame_cap_h(auto, screen, true, Some(px(700.))), screen);
    }

    #[test]
    fn a_stretched_page_is_rendered_again_but_a_taller_frame_alone_is_not() {
        assert!(!page_serves((588, 570), (404, 570), (588, 832)));
        assert!(page_serves((588, 570), (588, 832), (588, 1000)));
        assert!(!page_serves((392, 555), (392, 555), (588, 832)));
        assert!(page_serves((588, 832), (588, 832), (590, 830)));
    }

    #[test]
    fn cache_keeps_the_most_recent_pages() {
        let mut cache = PdfCache;
        let entry = Entry::new("a.pdf", arke_core::EntryKind::File, 10, None, 0);
        let image = crate::media::to_render_image(arke_core::thumbs::Thumbnail {
            width: 1,
            height: 1,
            rgba: vec![255; 4],
        })
        .unwrap();
        let page = PdfPage {
            image,
            width: 1,
            height: 1,
            pages: 40,
        };
        let key = |n| PdfKey::new(Path::new(r"C:.pdf"), &entry, n, (100, 100));
        for n in 0..30 {
            cache.put(key(n), page.clone());
        }
        assert!(cache.get(&key(0)).is_none(), "oldest pages are dropped");
        assert!(cache.get(&key(19)).is_some());
        let mut other = key(19);
        other.target = (200, 200);
        assert!(cache.get(&other).is_none());
        other.target = (98, 101);
        assert!(cache.get(&other).is_some(), "a nearly equal box is fine");
        other = key(19);
        other.size = 11;
        assert!(cache.get(&other).is_none());
    }

    #[test]
    fn cache_holds_at_most_its_bytes() {
        let page = |side: u32| PdfPage {
            image: crate::media::to_render_image(arke_core::thumbs::Thumbnail {
                width: 1,
                height: 1,
                rgba: vec![255; 4],
            })
            .unwrap(),
            width: side,
            height: side,
            pages: 40,
        };
        let entry = Entry::new("big.pdf", arke_core::EntryKind::File, 10, None, 0);
        let key = |n| PdfKey::new(Path::new(r"C:big.pdf"), &entry, n, (100, 100));
        let (mut one, mut two) = (PdfCache, PdfCache);
        for n in 0..4 {
            one.put(key(n), page(2800));
        }
        assert!(two.get(&key(0)).is_none(), "the oldest went, for every tab");
        assert!(two.get(&key(3)).is_some(), "shared by the tabs");
        one.put(key(9), page(6000));
        assert!(two.get(&key(9)).is_some());
        assert!(two.get(&key(3)).is_none());
    }
}

#[cfg(test)]
mod svg_guard_tests {
    use super::svg_is_self_contained as ok;

    #[test]
    fn external_images_are_refused() {
        assert!(ok(
            b"<svg><rect/><image href=\"data:image/png;base64,AAAA\"/></svg>"
        ));
        assert!(ok(
            b"<svg><image xlink:href='#other'/><a href=\"https://x\"/></svg>"
        ));
        assert!(!ok(b"<svg><image href=\"C:\\Users\\a\\b.png\"/></svg>"));
        assert!(!ok(b"<svg><image xlink:href = 'photo.png'/></svg>"));
        assert!(!ok(b"<svg><feImage href=\"..\\x.png\"/></svg>"));
        assert!(!ok(b"<svg><image id=\">\" href=\"x.png\"/></svg>"));
        assert!(!ok(b"<svg><image href=\"&h;\"/></svg>"));
        assert!(!ok(
            b"<svg xmlns:s=\"http://www.w3.org/2000/svg\"><s:image href=\"x.png\"/></svg>"
        ));
        assert!(!ok(b"<svg><svg:feImage href=\"x.png\"/></svg>"));
        assert!(ok(b"<svg><imageset/><s:images href=\"x\"/></svg>"));
    }

    #[test]
    fn only_odd_decodings_are_noted() {
        use arke_core::text::TextEncoding;
        let path = std::path::Path::new(r"C:\a\b.txt");
        assert!(super::decoding_note(path, b"abc", Some(TextEncoding::Utf8)).is_none());
        let (case, line) =
            super::decoding_note(path, &[b'a', 0xA4, 0xA4], Some(TextEncoding::Legacy)).unwrap();
        assert_eq!(case, "ANSI: fallback: system code page decoder");
        assert!(line.contains("decoded as ANSI"));
        assert!(line.contains(r"C:\a\b.txt"));
        let (case, _) = super::decoding_note(path, &[0, 1, 2], None).unwrap();
        assert_eq!(case, "undecodable");
    }

    #[test]
    fn absurdly_many_tags_are_refused() {
        let many = "<g/>".repeat(super::SVG_MAX_TAGS + 1);
        assert!(!ok(format!("<svg>{many}</svg>").as_bytes()));
        assert!(ok(b"<svg><g/></svg>"));
    }
}
