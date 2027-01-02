// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use std::cell::Cell;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use arke_core::Entry;
use arke_core::file_look::Look;
use arke_core::filetype::{FileKind, file_kind};
use arke_core::format::format_size_column;
use arke_core::path::NameError;
use gpui::{
    AnyElement, App, Div, Entity, MouseButton, ObjectFit, Pixels, RenderImage, SharedString,
    Window, anchored, deferred, div, img, prelude::*, px, svg,
};

use super::super::told_highlight;
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::shell::{KnownFolder, SystemIcon};
use crate::text_input::TextInput;
use crate::{system_look, theme};

fn rename_balloon_w() -> gpui::Pixels {
    crate::theme::scaled_px(440.)
}

pub(crate) fn shown_name(entry: &Entry, show_ext: bool) -> SharedString {
    let name = match arke_core::tree::leaf(&entry.name) {
        "" => &*entry.name,
        leaf => leaf,
    };
    let show_ext = show_ext && !arke_core::filetype::never_shows_extension(entry);
    if show_ext || entry.is_dir_like() {
        return SharedString::from(name.to_owned());
    }
    match name.rfind('.') {
        Some(dot) if dot > 0 => SharedString::from(name[..dot].to_owned()),
        _ => SharedString::from(name.to_owned()),
    }
}

pub(crate) fn shown_file_name(path: &Path, show_ext: bool) -> SharedString {
    let name = path
        .file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned());
    let file = Entry::new(name, arke_core::EntryKind::File, 0, None, 0);
    shown_name(&file, show_ext)
}

pub(crate) fn row_wash(
    ix: usize,
    group: &SharedString,
    is_selected: bool,
    is_cursor: bool,
    focused: bool,
    drop_ok: Option<Rc<Cell<bool>>>,
) -> gpui::Div {
    let inset = theme::row_wash_inset();
    div()
        .debug_selector(move || format!("row-wash-{ix}"))
        .absolute()
        .left_0()
        .right_0()
        .top(inset)
        .bottom(inset)
        .rounded(theme::r_row())
        .border_1()
        .border_color(if is_cursor && focused {
            theme::signal_line()
        } else {
            theme::clear()
        })
        .when(is_selected, |d| d.bg(theme::list_selection(focused)))
        .when(!is_selected, |d| {
            d.group_hover(group.clone(), |s| s.bg(theme::wash()))
        })
        .when_some(drop_ok, |d, drop_ok| {
            told_highlight(d, group.clone(), drop_ok)
        })
}

pub(in crate::explorer) fn copy_flash(serial: u64, tile: bool) -> impl IntoElement {
    use gpui::AnimationExt as _;
    let inset = theme::row_wash_inset();
    div()
        .debug_selector(|| "copy-flash".to_owned())
        .absolute()
        .left_0()
        .right_0()
        .when(tile, |d| d.top_0().bottom_0().rounded(theme::r_8()))
        .when(!tile, |d| {
            d.top(inset).bottom(inset).rounded(theme::r_row())
        })
        .with_animation(
            ("copy-flash", usize::try_from(serial).unwrap_or(0)),
            gpui::Animation::new(crate::motion::FLASH),
            |el, t| el.bg(theme::blend(theme::signal_wash(), theme::clear(), t)),
        )
}

pub(in crate::explorer) fn rename_box_h(row: Pixels) -> Pixels {
    row.min(theme::s_24())
}

fn rename_inset() -> gpui::Pixels {
    crate::theme::scaled_px(4. + 1.)
}

pub(super) fn names_in(entries: &[Entry], range: Range<usize>) -> Vec<Arc<str>> {
    range
        .filter_map(|ix| entries.get(ix).map(|e| Arc::clone(&e.name)))
        .collect()
}

pub(in crate::explorer) type NamePress = Box<dyn Fn(&gpui::MouseDownEvent, &mut Window, &mut App)>;

pub(crate) const RENAME_MAX_LINES: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::explorer) enum RenamePlace {
    Row,
    Tile,
}

pub(in crate::explorer) fn name_cell(
    entry: &Entry,
    rename: Option<(Entity<TextInput>, Option<NameError>)>,
    shown: impl IntoElement,
    place: RenamePlace,
    on_press: Option<NamePress>,
    box_h: Pixels,
    after: Option<Div>,
) -> AnyElement {
    match rename {
        Some((input, problem)) => {
            let rename_box = div()
                .debug_selector(|| "rename-box".to_owned())
                .key_context("RenameBox")
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                .map(|d| match place {
                    RenamePlace::Row => d.relative().flex_1().ml(-rename_inset()).h(box_h),

                    RenamePlace::Tile => d
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .min_h(box_h)
                        .text_size(theme::fs_12())
                        .block_mouse_except_scroll(),
                })
                .min_w_0()
                .when(box_h < theme::s_24(), |d| {
                    d.line_height(gpui::relative(theme::LH_TIGHT))
                })
                .px(rename_inset() - px(1.))
                .flex()
                .items_center()
                .rounded(theme::r_4())
                .bg(theme::surface())
                .border_1()
                .border_color(if problem.is_some() {
                    theme::danger()
                } else {
                    theme::signal_line()
                })
                .when(crate::a11y::active(), |d| {
                    d.child(crate::a11y::label_scope(t!("menu.rename").into_owned().into()))
                })
                .child(input)
                .when(crate::a11y::active(), |d| {
                    d.child(crate::a11y::end_label_scope())
                })
                .children(problem.map(rename_balloon));
            match place {
                RenamePlace::Row => rename_box.into_any_element(),
                RenamePlace::Tile => div()
                    .relative()
                    .w_full()
                    .flex_none()
                    .h(box_h)
                    .child(OverItems::new(rename_box))
                    .into_any_element(),
            }
        }
        None => div()
            .flex_1()
            .min_w_0()
            .flex()
            .child(
                div()
                    .debug_selector({
                        let name = Arc::clone(&entry.name);
                        move || format!("name:{name}")
                    })
                    .min_w_0()
                    .truncate()
                    .child(shown)
                    .when_some(on_press, |d, press| {
                        d.on_mouse_down(MouseButton::Left, press)
                    }),
            )
            .children(after.map(|after| after.pl(theme::s_6())))
            .into_any_element(),
    }
}

fn rename_balloon(problem: NameError) -> impl IntoElement {
    div().absolute().left_0().bottom_0().child(
        deferred(
            anchored()
                .offset(gpui::point(px(0.), theme::s_4()))
                .snap_to_window_with_margin(theme::s_8())
                .child(
                    div()
                        .id("rename-problem")
                        .a11y_live(gpui::Role::Alert, problem.to_string())
                        .occlude()
                        .max_w(rename_balloon_w())
                        .px(theme::s_8())
                        .py(theme::s_6())
                        .rounded(theme::r_8())
                        .bg(theme::overlay())
                        .shadow(theme::elev_float())
                        .border_1()
                        .border_color(theme::danger())
                        .text_size(theme::fs_12())
                        .text_color(theme::text())
                        .whitespace_normal()
                        .child(problem.to_string()),
                ),
        )
        .with_priority(1),
    )
}

pub(super) struct OverItems {
    child: Option<AnyElement>,
}

impl OverItems {
    fn new(child: impl IntoElement) -> Self {
        Self {
            child: Some(child.into_any_element()),
        }
    }
}

impl gpui::Element for OverItems {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let layout = match self.child.as_mut() {
            Some(child) => child.request_layout(window, cx),
            None => window.request_layout(gpui::Style::default(), [], cx),
        };
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        if let Some(child) = self.child.take() {
            let offset = window.element_offset();
            let clip = window.content_mask();
            window.defer_draw(child, offset, 0, Some(clip));
        }
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}

pub(crate) struct KnownHere {
    dir: PathBuf,
    places: Vec<(String, KnownFolder)>,
}

impl KnownHere {
    pub(crate) fn new(dir: &Path, known: &crate::known_places::KnownMap) -> Self {
        let mut dir_key = None;
        let mut found = Vec::new();
        for (key, kind) in known.folders() {
            if known_glyph(kind).is_none() {
                continue;
            }
            let here: &str = dir_key.get_or_insert_with(|| arke_core::path::key(dir));
            if here.is_empty() || (key != here && arke_core::path::key_within(key, here)) {
                found.push((key.to_owned(), kind));
            }
        }
        Self {
            dir: if found.is_empty() {
                PathBuf::new()
            } else {
                dir.to_path_buf()
            },
            places: found,
        }
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.places.is_empty()
    }

    pub(crate) fn of(&self, entry: &Entry) -> Option<KnownFolder> {
        if self.places.is_empty() || !entry.is_dir_like() {
            return None;
        }
        let key = arke_core::path::key(&self.dir.join(&*entry.name));
        self.places
            .iter()
            .find(|(place, _)| *place == key)
            .map(|&(_, kind)| kind)
    }
}

pub(super) const fn known_glyph(kind: KnownFolder) -> Option<Icon> {
    match kind {
        KnownFolder::Profile | KnownFolder::Shared => None,
        KnownFolder::Desktop => Some(Icon::KfDesktop),
        KnownFolder::Downloads => Some(Icon::KfDownload),
        KnownFolder::Documents => Some(Icon::KfDocuments),
        KnownFolder::Pictures => Some(Icon::KfPictures),
        KnownFolder::Music => Some(Icon::KfMusic),
        KnownFolder::Videos => Some(Icon::KfVideos),
    }
}

pub(crate) fn known_folder_icon(kind: KnownFolder, size: Pixels) -> Option<gpui::Div> {
    let place = known_glyph(kind)?;
    let glyph = place.folder_glyph()?;
    let color = theme::folder_glyph_color(place)?;
    let layer = |icon: Icon, color: gpui::Rgba| {
        svg()
            .absolute()
            .top_0()
            .left_0()
            .size(size)
            .path(icon.path())
            .text_color(color)
    };
    let base = div().relative().size(size).flex_none();
    let (back, front) = theme::folder_colors();
    let folder = if is_small(size) {
        base.child(layer(Icon::FolderBack, back))
            .child(layer(Icon::FolderFront, front))
    } else {
        let (deep, paper, lip) = theme::folder_depth_colors();
        base.child(layer(Icon::FolderLgBack, deep))
            .child(layer(Icon::FolderLgPaper, paper))
            .child(layer(Icon::FolderLgFront, front))
            .child(layer(Icon::FolderLgLip, lip))
    };
    Some(folder.child(layer(glyph, color)))
}

pub(super) fn video_badge(
    frame: &RenderImage,
    side: Pixels,
    icon: Pixels,
    scale: f32,
) -> Option<AnyElement> {
    let frame_size = frame.size(0);
    let (w, h) = (frame_size.width.0 as f32, frame_size.height.0 as f32);
    if is_system_icon_image(frame_size.width.0, frame_size.height.0, icon, scale)
        || h <= 0.
        || side < theme::scaled_px(72.)
    {
        return None;
    }
    let side_px = f32::from(side);
    let (band_x, band_y) = if w >= h {
        (0., (side_px - side_px * h / w) / 2.)
    } else {
        ((side_px - side_px * w / h) / 2., 0.)
    };
    let mark = (side * 0.14).max(theme::s_16()).min(theme::s_24());
    let inset = theme::s_4();
    Some(
        div()
            .debug_selector(|| "video-badge".to_owned())
            .absolute()
            .right(px(band_x) + inset)
            .bottom(px(band_y) + inset)
            .size(mark)
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme::R_FULL)
            .bg(theme::overlay())
            .shadow(theme::elev_tooltip())
            .child(
                svg()
                    .path(Icon::PlayBadge.path())
                    .size(mark * 0.6)
                    .text_color(theme::text()),
            )
            .into_any_element(),
    )
}

const APP_BADGE_SHARE: f32 = 0.42;
const APP_BADGE_MIN_ICON: f32 = 32.;
const APP_BADGE_LARGE_MAX: f32 = 32.;

pub(crate) fn app_badge_side(icon: Pixels) -> Option<Pixels> {
    (icon >= theme::scaled_px(APP_BADGE_MIN_ICON)).then(|| {
        let side = icon * APP_BADGE_SHARE;
        if icon <= theme::scaled_px(f32::from(theme::TILE_LARGE.icon)) {
            side.min(theme::scaled_px(APP_BADGE_LARGE_MAX))
        } else {
            side
        }
    })
}

pub(crate) fn with_app_badge(
    visual: AnyElement,
    badge: Option<Arc<RenderImage>>,
    icon: Pixels,
) -> AnyElement {
    let (Some(badge), Some(side)) = (badge, app_badge_side(icon)) else {
        return visual;
    };
    div()
        .relative()
        .size(icon)
        .flex_none()
        .child(visual)
        .child(
            div()
                .debug_selector(|| "app-badge".to_owned())
                .absolute()
                .right_0()
                .bottom_0()
                .size(side)
                .child(img(badge).size(side).object_fit(ObjectFit::Contain)),
        )
        .into_any_element()
}

pub(crate) fn lists_shares(dir: Option<&Path>) -> bool {
    dir.and_then(arke_core::net::share_server).is_some()
}

pub(super) fn is_system_icon_image(width: i32, height: i32, icon_size: Pixels, scale: f32) -> bool {
    let limit = crate::media::icon_source_px(f32::from(icon_size), scale);
    match (u32::try_from(width), u32::try_from(height)) {
        (Ok(w), Ok(h)) => w.max(h) <= limit,
        _ => false,
    }
}

pub(crate) fn file_icon(icon: Arc<RenderImage>, size: Pixels) -> AnyElement {
    img(icon)
        .debug_selector(|| "file-icon".to_owned())
        .size(size)
        .flex_none()
        .object_fit(ObjectFit::Contain)
        .into_any_element()
}

pub(super) fn own_visual(
    image: Arc<RenderImage>,
    image_size: Pixels,
    icon_size: Pixels,
    scale: f32,
) -> AnyElement {
    let frame = image.size(0);
    let size = if is_system_icon_image(frame.width.0, frame.height.0, icon_size, scale)
        && !crate::media::is_preview(&image)
    {
        icon_size
    } else {
        image_size
    };
    img(image)
        .size(size)
        .flex_none()
        .rounded(theme::r_4())
        .object_fit(ObjectFit::Contain)
        .into_any_element()
}

pub(crate) fn folder_with_pictures(pictures: Arc<RenderImage>, size: Pixels) -> AnyElement {
    let layer = |icon: Icon, color: gpui::Rgba| {
        svg()
            .absolute()
            .top_0()
            .left_0()
            .size(size)
            .path(icon.path())
            .text_color(color)
    };
    let (deep, _, lip) = theme::folder_depth_colors();
    let (_, front) = theme::folder_colors();
    div()
        .debug_selector(|| "folder-pictures".to_owned())
        .relative()
        .size(size)
        .flex_none()
        .child(layer(Icon::FolderLgBack, deep))
        .child(
            img(pictures)
                .absolute()
                .top_0()
                .left_0()
                .size(size)
                .object_fit(ObjectFit::Contain),
        )
        .child(layer(Icon::FolderLgFront, front))
        .child(layer(Icon::FolderLgLip, lip))
        .into_any_element()
}

pub(crate) fn kind_icon(kind: FileKind, size: Pixels) -> AnyElement {
    if kind == FileKind::Folder {
        return system_look::icon(
            || SystemIcon::Folder,
            size,
            move || own_kind_icon(kind, size),
        );
    }
    own_kind_icon(kind, size)
}

fn own_kind_icon(kind: FileKind, size: Pixels) -> AnyElement {
    let layer = |icon: Icon, color: gpui::Rgba| {
        svg()
            .absolute()
            .top_0()
            .left_0()
            .size(size)
            .path(icon.path())
            .text_color(color)
    };
    if kind == FileKind::Folder {
        let base = div().relative().size(size).flex_none();
        let (back, front) = theme::folder_colors();
        if is_small(size) {
            return base
                .child(layer(Icon::FolderBack, back))
                .child(layer(Icon::FolderFront, front))
                .into_any_element();
        }
        let (deep, paper, lip) = theme::folder_depth_colors();
        return base
            .child(layer(Icon::FolderLgBack, deep))
            .child(layer(Icon::FolderLgPaper, paper))
            .child(layer(Icon::FolderLgFront, front))
            .child(layer(Icon::FolderLgLip, lip))
            .into_any_element();
    }
    crate::file_icons::icon(Look::of(kind, ""), size)
}

pub(crate) fn typed_icon(kind: FileKind, ext: &str, size: Pixels) -> AnyElement {
    if kind == FileKind::Folder {
        return kind_icon(kind, size);
    }
    let look = Look::of(kind, ext);
    system_look::icon(
        || SystemIcon::Type(ext.to_owned()),
        size,
        move || crate::file_icons::icon(look, size),
    )
}

pub(crate) fn arke_icon(kind: FileKind, ext: &str, size: Pixels) -> AnyElement {
    if kind == FileKind::Folder {
        own_kind_icon(kind, size)
    } else {
        crate::file_icons::icon(Look::of(kind, ext), size)
    }
}

pub(crate) fn system_icon(kind: FileKind, ext: &'static str, size: Pixels) -> AnyElement {
    let of = if kind == FileKind::Folder {
        SystemIcon::Folder
    } else {
        SystemIcon::Type(ext.to_owned())
    };
    system_look::sample(of, size, move || arke_icon(kind, ext, size))
}

pub(crate) fn entry_icon(entry: &Entry, size: Pixels) -> AnyElement {
    typed_icon(file_kind(entry), entry.extension(), size)
}

pub(crate) fn path_icon(path: &Path, size: Pixels) -> AnyElement {
    let ext = path
        .extension()
        .map_or_default(|e| e.to_string_lossy().to_lowercase());
    typed_icon(arke_core::filetype::kind_for_extension(&ext), &ext, size)
}

fn small_icon() -> gpui::Pixels {
    crate::theme::scaled_px(20.)
}

fn is_small(size: gpui::Pixels) -> bool {
    size < small_icon() + crate::theme::scaled_px(1.)
}

pub(crate) fn location_box(width: Pixels) -> gpui::Div {
    div()
        .w(width)
        .flex_none()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis_middle()
        .text_size(theme::fs_12())
        .text_color(theme::text_muted())
}

pub(in crate::explorer) fn hit_location(base: Option<&Path>, hit: &arke_core::SearchHit) -> String {
    let parent = Path::new(&*hit.rel)
        .parent()
        .filter(|p| !p.as_os_str().is_empty());
    match (base, parent) {
        (Some(base), Some(parent)) => arke_core::path::shown_text(&base.join(parent)),
        (Some(base), None) => arke_core::path::shown_text(base),
        (None, Some(parent)) => parent.display().to_string(),
        (None, None) => t!("list.here").into_owned(),
    }
}

pub(crate) fn size_box(width: Pixels) -> gpui::Div {
    div()
        .w(width)
        .flex_none()
        .flex()
        .justify_end()
        .text_size(theme::fs_12())
        .text_color(theme::text_muted())
}

pub(in crate::explorer) fn size_cell(
    entry: &Entry,
    folder: super::super::sizes::FolderSize,
    width: gpui::Pixels,
) -> impl IntoElement {
    let (text, subtle) = size_text(entry, folder);
    size_box(width)
        .debug_selector(|| format!("size:{}:{text}", entry.name))
        .when(subtle, |d| d.text_color(theme::text_subtle()))
        .child(text)
}

pub(in crate::explorer) fn size_text(
    entry: &Entry,
    folder: super::super::sizes::FolderSize,
) -> (String, bool) {
    use super::super::sizes::FolderSize;
    if entry.is_dir_like() {
        match folder {
            FolderSize::Known { bytes, fresh: false } if cfg!(target_os = "macos") => {
                (format!("{}…", format_size_column(bytes)), true)
            }
            FolderSize::Known { bytes, fresh } => (format_size_column(bytes), !fresh),
            FolderSize::Computing => ("…".to_owned(), true),
            FolderSize::Unknown => (String::new(), false),
        }
    } else {
        (format_size_column(entry.size), false)
    }
}

pub(crate) fn date_cell(text: SharedString, width: Pixels) -> gpui::Div {
    div()
        .w(width)
        .flex_none()
        .truncate()
        .text_size(theme::fs_12())
        .text_color(theme::text_muted())
        .child(text)
}

#[cfg(test)]
mod whole_pc_hit_tests {
    use std::path::{Path, PathBuf};

    use arke_core::{Entry, EntryKind};

    use super::{KnownHere, shown_name};
    use crate::shell::{KnownFolder, Place, PlaceKind};

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn hits_named_by_their_whole_path_are_told_too() {
        let hit = |path: &str| Entry::new(path, EntryKind::Dir, 0, None, 0);
        let places = [Place {
            label: "Downloads".into(),
            path: PathBuf::from(r"D:\My files\Downloads"),
            kind: PlaceKind::Folder(KnownFolder::Downloads),
        }];
        let here = KnownHere::new(Path::new(""), &crate::known_places::KnownMap::of(&places));
        assert_eq!(
            here.of(&hit(r"D:\My files\Downloads")),
            Some(KnownFolder::Downloads)
        );
        assert_eq!(here.of(&hit(r"D:\Other\Downloads")), None);
        assert_eq!(shown_name(&hit(r"D:\My files"), true).as_ref(), "My files");
        assert_eq!(shown_name(&hit(r"D:\"), true).as_ref(), r"D:\");
    }
}

#[cfg(test)]
mod icon_image_tests {
    use super::is_system_icon_image;
    use gpui::px;

    #[test]
    fn system_icons_are_told_from_thumbnails_by_the_size_they_were_asked_at() {
        assert!(is_system_icon_image(96, 96, px(64.), 1.5));
        assert!(!is_system_icon_image(192, 192, px(64.), 1.5));
        assert!(is_system_icon_image(64, 64, px(64.), 1.));
        assert!(!is_system_icon_image(96, 96, px(64.), 1.));
        assert!(is_system_icon_image(256, 256, px(160.), 2.));
        assert!(!is_system_icon_image(-1, -1, px(64.), 1.));
    }

    #[test]
    fn a_portrait_thumbnail_is_no_system_icon() {
        assert!(!is_system_icon_image(63, 128, px(64.), 1.25));
        assert!(!is_system_icon_image(128, 63, px(64.), 1.25));
        assert!(is_system_icon_image(80, 80, px(64.), 1.25));
    }
}
