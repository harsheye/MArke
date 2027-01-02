// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use arke_core::archive_path::{holding_file, in_archive};
use arke_core::filetype::FileKind;
use gpui::{
    AnimationExt, AnyElement, App, ClickEvent, Context, MouseButton, MouseDownEvent, Pixels,
    SharedString, div, prelude::*, relative, svg,
};

use super::sections::{section_id, section_rule};
use super::tree_run::{Run, RunRows, child_index, pitch};
use super::{FileDropTarget as _, Sidebar, SidebarAction, SidebarEvent, display_name, place_icon};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::components::{IconButton, IconButtonSize};
use crate::explorer::drop_policy::Role;
use crate::explorer::{DropPlace, file_icon, kind_icon, path_icon};
use crate::folder_icon::folder_icon;
use crate::place_names::{remote_label, share_label};
use crate::settings::{SettingsStore, SidebarSection};
use crate::shell::{KnownFolder, Place, PlaceKind};
use crate::theme;
use crate::workspace::sidebar_keys::{Expand, NavRow};
use crate::workspace::{Tooltip, TooltipBelowExt as _, Workspace};

fn tree_indent() -> gpui::Pixels {
    crate::theme::scaled_px(16.)
}
fn usage_bar_h() -> gpui::Pixels {
    crate::theme::scaled_px(2.)
}

fn row_chrome() -> Pixels {
    theme::s_4() * 4. + theme::s_20() + theme::icon() + theme::s_8()
}

fn drive_row_extra() -> gpui::Pixels {
    theme::s_6()
}

pub(super) enum TreeIcon {
    Folder,
    Place(Icon),
    Custom(Arc<gpui::RenderImage>),
}

impl From<Option<Icon>> for TreeIcon {
    fn from(icon: Option<Icon>) -> Self {
        icon.map_or(Self::Folder, Self::Place)
    }
}

pub(super) struct DriveSpace {
    free: String,
    used: f32,
    bytes: (u64, u64),
}

type TreeChildren = Option<Rc<[PathBuf]>>;

#[derive(Default)]
struct Subfolders {
    dirs: Vec<PathBuf>,
    checked: Range<usize>,
    leaves: Vec<PathBuf>,
    local: bool,
}

#[derive(Clone, Default)]
struct FirstLook {
    rows: usize,
    toward: Option<PathBuf>,
}

impl FirstLook {
    fn of(&self, dir: &Path, dirs: &[PathBuf]) -> Range<usize> {
        let toward = self.toward.as_deref();
        let next = toward.and_then(|to| to.ancestors().find(|up| up.parent() == Some(dir)));
        let (start, end) = match next.and_then(|next| child_index(dirs, next)) {
            Some(at) => (at.saturating_sub(self.rows), at + self.rows),
            None => (0, self.rows),
        };
        start..end.min(dirs.len())
    }
}

type Refused = (String, arke_core::net::FailKind);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Hiding {
    show_hidden: bool,
    dot_hidden: bool,
    show_protected: bool,
}

impl Hiding {
    fn of(settings: &crate::settings::Settings) -> Self {
        Self {
            show_hidden: settings.show_hidden,
            dot_hidden: settings.hide_dotfiles,
            show_protected: settings.show_protected,
        }
    }

    fn conceals(self, entry: &arke_core::Entry) -> bool {
        entry.concealed_with(self.show_hidden, self.dot_hidden, self.show_protected)
    }
}

#[derive(Default)]
pub(crate) struct Tree {
    open: HashSet<PathBuf>,
    automatic: HashSet<PathBuf>,
    fav_open: HashSet<PathBuf>,
    cue: (Option<PathBuf>, crate::motion::Cue),
    cue_fav: bool,
    children: HashMap<PathBuf, TreeChildren>,
    leaf: HashSet<PathBuf>,
    local: HashSet<PathBuf>,
    checked: HashSet<PathBuf>,
    to_check: RefCell<Vec<PathBuf>>,
    checking: bool,
    ask_again: Cell<bool>,
    places: RefCell<HashMap<PathBuf, Option<usize>>>,
    hiding: Hiding,
    pins_checked: Option<(Vec<PathBuf>, Hiding)>,
}

impl Tree {
    const fn open_in(&self, favorite: bool) -> &HashSet<PathBuf> {
        if favorite { &self.fav_open } else { &self.open }
    }

    pub(crate) fn is_open(&self, path: &Path, favorite: bool) -> bool {
        self.open_in(favorite).contains(path)
    }

    pub(crate) fn children(&self, path: &Path) -> Option<&TreeChildren> {
        self.children.get(path)
    }

    pub(crate) fn is_leaf(&self, path: &Path) -> bool {
        self.leaf.contains(path)
    }

    fn cue_of(&self, path: &Path, favorite: bool) -> Option<&crate::motion::Cue> {
        (self.cue.0.as_deref() == Some(path) && self.cue_fav == favorite).then_some(&self.cue.1)
    }

    fn toggle(&mut self, path: &Path, favorite: bool) -> bool {
        self.cue.0 = Some(path.to_path_buf());
        self.cue_fav = favorite;
        self.cue.1.fire();
        let open = if favorite {
            &mut self.fav_open
        } else {
            self.automatic.remove(path);
            &mut self.open
        };
        if open.remove(path) {
            return false;
        }
        open.insert(path.to_path_buf());
        self.children.entry(path.to_path_buf()).or_insert(None);
        true
    }

    fn follow_open(&mut self, dir: &Path) {
        if self.open.insert(dir.to_path_buf()) && cfg!(target_os = "macos") {
            self.automatic.insert(dir.to_path_buf());
        }
    }

    fn clear_automatic(&mut self) {
        for path in self.automatic.drain() {
            self.open.remove(&path);
        }
    }

    fn wants_listing(&mut self, dir: &Path, next: &Path) -> bool {
        let listed =
            matches!(self.children.get(dir), Some(Some(list)) if list.iter().any(|d| d == next));
        if !listed {
            self.children.entry(dir.to_path_buf()).or_insert(None);
        }
        !listed
    }

    fn listed(&mut self, dir: PathBuf, listed: Subfolders) {
        let Subfolders {
            dirs,
            checked,
            leaves,
            local,
        } = listed;
        self.checked.retain(|p| p.parent() != Some(&*dir));
        if local {
            self.local.insert(dir.clone());
        } else {
            self.local.remove(&dir);
            self.leaf.retain(|p| p.parent() != Some(&*dir));
        }
        for child in &dirs[checked] {
            self.leaf.remove(child);
            self.checked.insert(child.clone());
        }
        self.leaf.extend(leaves);
        self.children.insert(dir, Some(dirs.into()));
        self.places.get_mut().clear();
    }

    fn ask_leaves(&self, dir: &Path, near: &[PathBuf]) -> bool {
        if !self.local.contains(dir) {
            return false;
        }
        let mut unknown = (near.iter())
            .filter(|p| !self.checked.contains(*p))
            .cloned()
            .peekable();
        if unknown.peek().is_none() {
            return false;
        }
        if self.checking {
            self.ask_again.set(true);
            return false;
        }
        let mut asked = self.to_check.borrow_mut();
        let first = asked.is_empty();
        asked.extend(unknown);
        first
    }

    fn take_asked(&mut self) -> Option<Vec<PathBuf>> {
        if self.checking || self.to_check.get_mut().is_empty() {
            return None;
        }
        let mut asked = std::mem::take(self.to_check.get_mut());
        asked.retain(|p| self.checked.insert(p.clone()));
        self.checking = !asked.is_empty();
        self.checking.then_some(asked)
    }

    fn asked_done(&mut self) -> bool {
        self.checking = false;
        self.ask_again.take()
    }

    fn place_among(&self, list: &[PathBuf], child: &Path) -> Option<usize> {
        if let Some(at) = self.places.borrow().get(child) {
            return *at;
        }
        let at = child_index(list, child);
        self.places.borrow_mut().insert(child.to_path_buf(), at);
        at
    }

    fn unlisted(&mut self, dir: &Path) {
        self.automatic.remove(dir);
        self.open.remove(dir);
        self.fav_open.remove(dir);
        self.children.remove(dir);
        self.places.get_mut().clear();
    }

    fn wants_pin_check(&mut self, pins: &[PathBuf], hiding: Hiding) -> bool {
        let same = self
            .pins_checked
            .as_ref()
            .is_some_and(|(have, rules)| have == pins && *rules == hiding);
        if !same {
            self.pins_checked = Some((pins.to_vec(), hiding));
        }
        !same
    }

    fn leaves_found(&mut self, found: Vec<(PathBuf, bool)>) -> bool {
        let mut news = false;
        for (path, leaf) in found {
            news |= if leaf {
                self.leaf.insert(path)
            } else {
                self.leaf.remove(&path)
            };
        }
        news
    }

    fn rehide(&mut self, now: Hiding) -> Option<Vec<PathBuf>> {
        if self.hiding == now {
            return None;
        }
        self.hiding = now;
        self.leaf.clear();
        self.checked.clear();
        self.to_check.get_mut().clear();
        self.places.get_mut().clear();
        let open: Vec<PathBuf> = self.open.union(&self.fav_open).cloned().collect();
        self.children
            .retain(|path, _| self.open.contains(path) || self.fav_open.contains(path));
        Some(open)
    }

    fn renamed(&mut self, from: &Path, to: &Path) {
        let now = |path: &Path| {
            let rest = path.strip_prefix(from).ok()?;
            Some(if rest.as_os_str().is_empty() {
                to.to_path_buf()
            } else {
                arke_core::site::canonical(to.join(rest))
            })
        };
        for paths in [
            &mut self.open,
            &mut self.automatic,
            &mut self.fav_open,
            &mut self.leaf,
            &mut self.local,
            &mut self.checked,
        ] {
            let moved: Vec<PathBuf> = paths.iter().filter_map(|p| now(p)).collect();
            paths.extend(moved);
        }
        let moved: Vec<(PathBuf, TreeChildren)> = self
            .children
            .iter()
            .filter_map(|(dir, listed)| {
                let listed = listed
                    .as_ref()
                    .map(|dirs| dirs.iter().map(|d| now(d).unwrap_or_default()).collect());
                Some((now(dir)?, listed))
            })
            .collect();
        self.children.extend(moved);
        self.places.get_mut().clear();
    }

    #[cfg(test)]
    fn forget(&mut self, path: &Path) -> bool {
        self.forget_all(&HashSet::from([path]))
    }

    fn forget_all(&mut self, gone: &HashSet<&Path>) -> bool {
        if gone.is_empty() {
            return false;
        }
        let under = |p: &Path| p.ancestors().any(|up| gone.contains(up));
        let mut changed = false;
        for list in self.children.values_mut().flatten() {
            if list.iter().any(|d| gone.contains(d.as_path())) {
                *list = list
                    .iter()
                    .filter(|d| !gone.contains(d.as_path()))
                    .cloned()
                    .collect();
                changed = true;
            }
        }
        let before = self.open.len() + self.fav_open.len() + self.children.len() + self.leaf.len();
        self.automatic.retain(|p| !under(p));
        self.open.retain(|p| !under(p));
        self.fav_open.retain(|p| !under(p));
        self.children.retain(|p, _| !under(p));
        self.leaf.retain(|p| !under(p));
        self.local.retain(|p| !under(p));
        self.checked.retain(|p| !under(p));
        self.places.get_mut().clear();
        if self.cue.0.as_deref().is_some_and(under) {
            self.cue.0 = None;
        }
        changed
            || before
                != self.open.len() + self.fav_open.len() + self.children.len() + self.leaf.len()
    }

    fn appeared(&mut self, dir: &Path, new: Vec<PathBuf>) -> bool {
        let mut changed = self.leaf.remove(dir);
        let Some(Some(list)) = self.children.get_mut(dir) else {
            return changed;
        };
        let known: HashSet<&Path> = list.iter().map(PathBuf::as_path).collect();
        let mut new: Vec<(usize, String, PathBuf)> = new
            .into_iter()
            .filter(|path| !known.contains(path.as_path()))
            .map(|path| {
                let name = child_name(&path);
                let at = list
                    .partition_point(|d| arke_core::sort::text_cmp(&child_name(d), &name).is_le());
                (at, name, path)
            })
            .collect();
        new.sort_by(|a, b| (a.0.cmp(&b.0)).then_with(|| arke_core::sort::text_cmp(&a.1, &b.1)));
        new.dedup_by(|a, b| a.2 == b.2);
        if !new.is_empty() {
            let mut next = Vec::with_capacity(list.len() + new.len());
            let mut from = 0;
            for (at, _, path) in new {
                next.extend_from_slice(&list[from..at]);
                next.push(path);
                from = at;
            }
            next.extend_from_slice(&list[from..]);
            *list = next.into();
            self.places.get_mut().clear();
            changed = true;
        }
        changed
    }
}

impl Sidebar {
    fn cut_off_tip(&self, label: &str, indent: Pixels, cx: &App) -> Option<SharedString> {
        let frame = if self.keys.nest.get() > 0 {
            super::groups::frame_inset() * 2.
        } else {
            Pixels::ZERO
        };
        let room = self.places_width() - frame - indent - row_chrome();
        cut_off(label, gpui::FontWeight::NORMAL, room, cx)
    }

    fn tree_folder_icon(&self, path: Rc<Path>, cx: &App) -> AnyElement {
        match &self.props.view {
            Some(view) => folder_icon(&view.read(cx).media, path, theme::icon()).into_any_element(),
            None => kind_icon(FileKind::Folder, theme::icon()),
        }
    }

    pub(super) fn toggle_folder(&mut self, path: &Path, favorite: bool) -> bool {
        self.tree.toggle(path, favorite)
    }

    pub(crate) fn folders_changed(&mut self, gone: &[PathBuf], new: &[PathBuf]) -> bool {
        let gone: HashSet<&Path> = gone.iter().map(PathBuf::as_path).collect();
        let mut changed = false;
        if self.tree.forget_all(&gone) {
            changed = true;
        }
        self.cursor_leaves(&gone);
        let mut added: HashMap<&Path, Vec<PathBuf>> = HashMap::new();
        for path in new {
            if let Some(parent) = path.parent() {
                added.entry(parent).or_default().push(path.clone());
            }
        }
        for (parent, new) in added {
            changed |= self.tree.appeared(parent, new);
        }
        changed
    }

    fn cursor_leaves(&self, gone: &HashSet<&Path>) {
        let mut cursor = self.keys.cursor.borrow_mut();
        let Some((favorite, depth, at)) = cursor.as_deref().and_then(parse_tree_key) else {
            return;
        };
        let Some(gone) = at.ancestors().filter(|up| gone.contains(up)).last() else {
            return;
        };
        let below = at.components().count() - gone.components().count();
        *cursor = depth
            .checked_sub(below + 1)
            .zip(gone.parent())
            .map(|(depth, parent)| tree_key(favorite, depth, parent));
    }

    pub(super) fn follow(
        &mut self,
        here: PathBuf,
        places: &[Place],
        off: bool,
    ) -> Option<Vec<PathBuf>> {
        let key = (here.clone(), this_pc_count(places));
        if off || self.followed.as_ref() == Some(&key) {
            return None;
        }
        self.followed = Some(key);
        if let Some(cancel) = self.follow_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        let chain = follow_chain(places, &here);
        let mut to_list = Vec::new();
        for (ix, dir) in chain.iter().enumerate() {
            self.tree.follow_open(dir);
            let next = chain.get(ix + 1).unwrap_or(&here);
            if self.tree.wants_listing(dir, next) {
                to_list.push(dir.clone());
            }
        }
        self.reveal.set(to_list.is_empty());
        Some(to_list)
    }

    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "a tree row needs its place, depth and state, and draws its children"
    )]
    pub(super) fn render_tree(
        &self,
        path: &Path,
        label: String,
        space: Option<DriveSpace>,
        icon: TreeIcon,
        depth: usize,
        parent: Option<&SharedString>,
        current: Option<&Path>,
        favorite: bool,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let expanded = self.tree.is_open(path, favorite);
        let cue = self
            .tree
            .cue_of(path, favorite)
            .filter(|cue| cue.live_at(std::time::Instant::now()))
            .map(crate::motion::Cue::serial);
        let here = current == Some(path) && (favorite || !self.fav_here.get());
        if here && !favorite {
            self.here_row.set(Some((self.keys.part(), out.len())));
        }
        let children = self.tree.children(path).cloned();
        let leaf =
            matches!(&children, Some(Some(list)) if list.is_empty()) || self.tree.is_leaf(path);
        let shared: Rc<Path> = Rc::from(path);
        let open = Rc::clone(&shared);
        let tab_path = Rc::clone(&shared);
        let menu_path = Rc::clone(&shared);
        let renaming = if favorite && depth == 0 {
            self.favorite_rename_box(path)
        } else {
            self.place_rename_box(path)
        };
        let space_tip = space.as_ref().map(|s| s.bytes);
        let indent = tree_indent() * depth as f32;
        let state = match icon {
            TreeIcon::Place(_) => crate::drive_looks::state_text(path),
            TreeIcon::Folder | TreeIcon::Custom(_) => None,
        };
        let unconnected = state.is_some();
        let spoken = || crate::a11y::item_label(&label, state.as_slice());
        let cut_tip = if space.is_some() || renaming.is_some() {
            None
        } else if unconnected {
            Some(SharedString::from(spoken()))
        } else {
            self.cut_off_tip(&label, indent, cx)
        };
        let key = tree_key(favorite, depth, path);
        if !here
            && let Some(current) = current
            && current.starts_with(path)
        {
            self.keys.note_ancestor(path.components().count(), &key);
        }
        let level = depth + self.keys.nest.get();
        let row = div()
                .id(key.clone())
                .a11y_lazy(gpui::Role::TreeItem, spoken)
                .debug_selector(|| format!("sidebar {label}"))
                .aria_level(level)
                .a11y_tree_row(expanded.then_some(&key), parent)
                .when(here, |d| d.aria_selected(true))
                .when(!leaf, |d| d.aria_expanded(expanded))
                .relative()
                .h(if space.is_some() {
                    theme::h_row_side() + drive_row_extra()
                } else {
                    theme::h_row_side()
                })
                .flex()
                .flex_none()
                .items_center()
                .gap(theme::s_4())
                .pl(indent + theme::s_4())
                .pr(theme::s_8())
                .rounded(theme::r_8())
                .cursor_pointer()
                .when(unconnected, |d| d.text_color(theme::text_subtle()))
                .when(here, |d| {
                    let glide = &self.places_glide;
                    d.when(!glide.moving(), |d| d.bg(theme::selection()))
                        .child(glide.mark(row_look()))
                })
                .when(!here, |d| d.hover(|s| s.bg(theme::wash())))
                .child(Self::tree_chevron(
                    Rc::clone(&shared),
                    depth,
                    favorite,
                    expanded,
                    leaf,
                    cue,
                    cx,
                ))
                .child(match icon {
                    TreeIcon::Place(icon) => {
                        crate::assets::place_visual(path, icon, theme::icon(), theme::text_muted())
                    }
                    TreeIcon::Folder => self.tree_folder_icon(Rc::clone(&shared), cx),
                    TreeIcon::Custom(image) => file_icon(image, theme::icon()),
                })
                .child(match renaming {
                    Some(input) => crate::place_names::rename_box(input),
                    None => tree_label(label, space).into_any_element(),
                })
                .when(!(favorite && depth == 0), |d| {
                    let place = DropPlace::folder(
                        Rc::clone(&shared),
                        Role::Tree { children: !leaf },
                        crate::spring::Target::Workspace(self.workspace.clone()),
                    )
                    .key(key.clone())
                    .favorites_tree(favorite);
                    d.with_file_drop(place, cx)
                })
                .on_click(cx.listener(move |_, e: &ClickEvent, _, cx| {
                    match e.click_count() {
                        0 | 1 => cx.emit(SidebarEvent::Open {
                            path: open.to_path_buf(),
                            modifiers: e.modifiers(),
                        }),
                        2 if !leaf && !e.modifiers().control
                            && (!cfg!(target_os = "macos")
                                || SettingsStore::global(cx).read(cx).settings.sidebar_follow) => {
                            cx.emit(SidebarEvent::ToggleFolder {
                                path: open.to_path_buf(),
                                favorite,
                            });
                        }
                        _ => {}
                    }
                }))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |_, e: &MouseDownEvent, _, cx| {
                        cx.emit(SidebarEvent::OpenMiddle {
                            path: tab_path.to_path_buf(),
                            modifiers: e.modifiers,
                        });
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |_, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        cx.emit(SidebarEvent::FolderMenu {
                            path: menu_path.to_path_buf(),
                            depth,
                            favorite,
                            position: e.position,
                        });
                    }),
                )
                .when_some(space_tip, |d, (free, total)| {
                    d.tooltip(move |window, cx| {
                        let text = t!(
                            "home.space",
                            free = arke_core::format::format_size(free),
                            total = arke_core::format::format_size(total)
                        );
                        Tooltip::view(text.into_owned(), window, cx)
                    })
                })
                .when_some(cut_tip, |d, tip| d.tooltip(crate::workspace::tooltip(tip)));
        let at = shared;
        let row = self.nav_row(
            row,
            key.clone(),
            here,
            move || {
                let expands = (!leaf).then_some(expanded);
                tree_nav(at, (depth, level), favorite, expands)
            },
            self.workspace.clone(),
        );
        out.push(row.into_any_element());
        if !expanded {
            return;
        }
        let start = out.len();
        match children {
            Some(Some(list)) => {
                self.render_children(path, &list, depth + 1, &key, current, favorite, out, cx);
            }
            _ => out.push(loading_row(indent + tree_indent() + theme::s_32())),
        }
        if let Some(cue) = self.tree.cue_of(path, favorite)
            && let Some(t) = self.cue_progress(cue)
        {
            let rows: Vec<AnyElement> = out.drain(start..).collect();
            out.extend(crate::motion::drop_in(rows, t));
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the rows need the place of the folder they are in"
    )]
    fn render_children(
        &self,
        dir: &Path,
        list: &Rc<[PathBuf]>,
        depth: usize,
        parent: &SharedString,
        current: Option<&Path>,
        favorite: bool,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let pinned = self.pinned_children(dir, list, depth, current, favorite);
        let mut from = 0;
        for at in pinned.into_iter().chain([list.len()]) {
            if at - from > 1 {
                out.push(self.render_run(list, from..at, depth, parent, favorite, cx));
                from = at;
            }
            for child in &list[from..(at + 1).min(list.len())] {
                self.ask_leaves(dir, std::slice::from_ref(child), cx);
                self.render_tree(
                    child,
                    child_name(child),
                    None,
                    TreeIcon::Folder,
                    depth,
                    Some(parent),
                    current,
                    favorite,
                    out,
                    cx,
                );
            }
            from = at + 1;
        }
    }

    fn pinned_children(
        &self,
        dir: &Path,
        list: &[PathBuf],
        depth: usize,
        current: Option<&Path>,
        favorite: bool,
    ) -> Vec<usize> {
        let open = self.tree.open_in(favorite);
        let cursor = self.keys.focused.get().then(|| {
            let (fav, at, path) = parse_tree_key(self.keys.cursor.borrow().as_deref()?)?;
            ((fav, at) == (favorite, depth)).then_some(path)
        });
        let cursor = cursor.flatten();
        let renamed = self.place_rename.as_ref().map(|r| r.path.as_path());
        if list.len() <= open.len() || arke_core::net::share_server(dir).is_some() {
            return (list.iter().enumerate())
                .filter(|(_, child)| {
                    open.contains(*child)
                        || current.is_some_and(|c| c.starts_with(child))
                        || cursor.as_ref() == Some(*child)
                        || renamed == Some(child.as_path())
                })
                .map(|(ix, _)| ix)
                .collect();
        }
        let current = current
            .filter(|c| c.starts_with(dir))
            .and_then(|c| c.ancestors().find(|up| up.parent() == Some(dir)));
        let mut pinned: Vec<usize> = (open.iter().map(PathBuf::as_path))
            .chain(cursor.as_deref())
            .chain(renamed)
            .filter(|path| path.parent() == Some(dir))
            .chain(current)
            .filter_map(|path| self.tree.place_among(list, path))
            .collect();
        pinned.sort_unstable();
        pinned.dedup();
        pinned
    }

    fn render_run(
        &self,
        list: &Rc<[PathBuf]>,
        range: Range<usize>,
        depth: usize,
        parent: &SharedString,
        favorite: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let nest = self.keys.nest.get();
        let run = Rc::new(Run {
            list: Rc::clone(list),
            range,
            depth,
            level: depth + nest,
            favorite,
            part: self.keys.part(),
            at: Cell::new(None),
        });
        self.keys.add_run(&run);
        let parent = parent.clone();
        let drawn = Rc::clone(&run);
        let make = cx.processor(move |this, rows: Range<usize>, _, cx| {
            this.run_rows(&drawn, &rows, nest, &parent, cx)
        });
        RunRows::new(run, nest == 0, make).into_any_element()
    }

    fn run_rows(
        &self,
        run: &Run,
        rows: &Range<usize>,
        nest: usize,
        parent: &SharedString,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let children = &run.list[run.range.clone()];
        let around = rows.len();
        let near = rows.start.saturating_sub(around)..(rows.end + around).min(children.len());
        if let Some(dir) = children.first().and_then(|child| child.parent()) {
            self.ask_leaves(dir, &children[near], cx);
        }
        let part = self.keys.enter(run.part);
        let nested = self.keys.nest.replace(nest);
        let mut out = Vec::with_capacity(rows.len());
        for child in &children[rows.clone()] {
            self.render_tree(
                child,
                child_name(child),
                None,
                TreeIcon::Folder,
                run.depth,
                Some(parent),
                None,
                run.favorite,
                &mut out,
                cx,
            );
        }
        self.keys.nest.set(nested);
        self.keys.enter(part);
        out
    }

    pub(super) fn run_row(&self, key: &str) -> Option<NavRow> {
        let (run, ix) = self.keys.in_run(key)?;
        let path: Rc<Path> = Rc::from(run.list[ix].as_path());
        let expands = (!self.tree.is_leaf(&path)).then_some(false);
        Some(tree_nav(
            path,
            (run.depth, run.level),
            run.favorite,
            expands,
        ))
    }

    fn ask_leaves(&self, dir: &Path, near: &[PathBuf], cx: &mut Context<Self>) {
        if !self.tree.ask_leaves(dir, near) {
            return;
        }
        let workspace = self.workspace.clone();
        cx.defer(move |cx| {
            let _ = workspace.update(cx, Workspace::check_leaves);
        });
    }

    fn first_look(&self, toward: Option<PathBuf>) -> FirstLook {
        let rows = (self.window_height.get() / pitch()).ceil().max(0.);
        FirstLook {
            rows: rows as usize,
            toward,
        }
    }

    pub(super) fn render_favorite_file(
        &self,
        path: &Path,
        label: String,
        own: Option<Arc<gpui::RenderImage>>,
        parent: Option<&SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let level = self.keys.nest.get();
        let key = tree_key(true, 0, path);
        let renaming = self.favorite_rename_box(path);
        let shared: Rc<Path> = Rc::from(path);
        let (open, middle, menu_path) =
            (Rc::clone(&shared), Rc::clone(&shared), Rc::clone(&shared));
        let cut_tip = if renaming.is_none() {
            self.cut_off_tip(&label, Pixels::ZERO, cx)
        } else {
            None
        };
        let row = div()
            .id(key.clone())
            .a11y_lazy(gpui::Role::TreeItem, || label.clone())
            .debug_selector(|| format!("sidebar {label}"))
            .aria_level(level)
            .a11y_tree_row(None, parent)
            .relative()
            .h(theme::h_row_side())
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::s_4())
            .pl(theme::s_4())
            .pr(theme::s_8())
            .rounded(theme::r_8())
            .cursor_pointer()
            .hover(|s| s.bg(theme::wash()))
            .child(div().size(theme::s_20()).flex_none())
            .child(own.map_or_else(
                || path_icon(path, theme::icon()),
                |icon| file_icon(icon, theme::icon()),
            ))
            .child(match renaming {
                Some(input) => crate::place_names::rename_box(input),
                None => tree_label(label, None).into_any_element(),
            })
            .on_click(cx.listener(move |_, e: &ClickEvent, _, cx| {
                if e.click_count() <= 1 {
                    cx.emit(SidebarEvent::Open {
                        path: open.to_path_buf(),
                        modifiers: e.modifiers(),
                    });
                }
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |_, e: &MouseDownEvent, _, cx| {
                    cx.emit(SidebarEvent::OpenMiddle {
                        path: middle.to_path_buf(),
                        modifiers: e.modifiers,
                    });
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |_, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    cx.emit(SidebarEvent::FolderMenu {
                        path: menu_path.to_path_buf(),
                        depth: 0,
                        favorite: true,
                        position: e.position,
                    });
                }),
            )
            .when_some(cut_tip, |d, tip| d.tooltip(crate::workspace::tooltip(tip)));
        let at = shared;
        self.nav_row(
            row,
            key,
            false,
            move || {
                let open = Rc::clone(&at);
                let menu = Rc::clone(&at);
                NavRow {
                    depth: level + 1,
                    expanded: None,
                    open: Rc::new(move |this, _, cx| {
                        this.open_favorite_file(&open, cx);
                    }),
                    expand: None,
                    menu: Some(Rc::new(move |this, cx| this.favorite_menu(&menu, cx))),
                    pin: None,
                    section: None,
                }
            },
            self.workspace.clone(),
        )
        .into_any_element()
    }

    fn tree_chevron(
        path: Rc<Path>,
        depth: usize,
        favorite: bool,
        expanded: bool,
        leaf: bool,
        cue: Option<u64>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let turn = move |t: f32| {
            gpui::Transformation::rotate(gpui::percentage(if expanded {
                0.25 * t
            } else {
                0.25 * (1. - t)
            }))
        };
        let glyph = svg()
            .path(Icon::ChevronRight.path())
            .size(theme::icon_sm())
            .text_color(theme::text_subtle());
        let glyph = match cue {
            Some(serial) => glyph
                .with_animation(
                    ("chev-turn", serial),
                    crate::motion::fast(),
                    move |s, t| s.with_transformation(turn(t)),
                )
                .into_any_element(),
            None => glyph.with_transformation(turn(1.)).into_any_element(),
        };
        let id = format!(
            "{}chev-{depth}-{}",
            if favorite { "f" } else { "" },
            path.display()
        );
        div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id)
            .size(theme::s_20())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(theme::r_4())
            .when(!leaf, |d| {
                d.hover(|s| s.bg(theme::wash_strong()))
                    .child(glyph)
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        cx.emit(SidebarEvent::ToggleFolder {
                            path: path.to_path_buf(),
                            favorite,
                        });
                    }))
            })
    }

    pub(super) fn render_this_pc(
        &self,
        places: &[Place],
        current: Option<&Path>,
        mapped: bool,
        items: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let marked = current.map(marked_in_tree);
        let current = marked.as_deref();
        self.render_places(places, |kind| in_this_pc(kind, mapped), current, items, cx);
    }

    fn render_places(
        &self,
        places: &[Place],
        belongs: impl Fn(PlaceKind) -> bool,
        current: Option<&Path>,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        use crate::layout::marks::{self, Mark};
        let editing = marks::on();
        let shown: Vec<(&Place, bool)> = {
            let settings = &SettingsStore::global(cx).read(cx).settings;
            crate::layout::places::arranged(places, settings)
                .into_iter()
                .filter(|p| belongs(p.kind))
                .map(|p| (p, settings.is_place_hidden(&p.path)))
                .filter(|(_, hidden)| editing || !hidden)
                .collect()
        };
        for (place, hidden) in shown {
            let row = out.len();
            self.render_device(place, current, out, cx);
            if !editing || row >= out.len() {
                continue;
            }
            let key = marks::place_key(&place.path);
            self.place_starts.borrow_mut().push((row, key));
            let el = std::mem::replace(&mut out[row], gpui::Empty.into_any_element());
            out[row] = marks::mark(gpui::div(), Mark::Place(key))
                .flex_none()
                .when(hidden, |d| d.opacity(0.4))
                .child(el)
                .into_any_element();
        }
    }

    pub(super) fn render_network(
        &self,
        places: &[Place],
        current: Option<&Path>,
        collapsed: bool,
        rule: bool,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        if rule {
            out.push(section_rule(section_id(SidebarSection::Network).0));
        }
        out.push(
            self.section_header(
                SidebarSection::Network,
                collapsed,
                vec![map_drive_button(cx).into_any_element()],
                cx,
            )
            .into_any_element(),
        );
        if collapsed {
            return;
        }
        let start = out.len();
        self.render_places(places, in_network_section, current, out, cx);
        let locations =
            crate::place_names::network_locations(SettingsStore::global(cx).read(cx), places);
        for (path, label) in locations {
            self.render_tree(
                &path,
                label,
                None,
                TreeIcon::Place(Icon::NetDrive),
                0,
                None,
                current,
                false,
                out,
                cx,
            );
        }
        self.drop_in(SidebarSection::Network, out, start);
    }

    fn render_device(
        &self,
        place: &Place,
        current: Option<&Path>,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let icon = place_icon(place.kind);
        let space = match place.kind {
            PlaceKind::Drive { space, .. } => crate::drive_looks::shown_space(&place.path, space)
                .filter(|&(free, total)| {
                    total > 0 && !(free == 0 && crate::drive_looks::kind(&place.path).is_disc())
                }),
            _ => None,
        };
        let space = space.map(|(free, total)| {
            let used = 1. - free as f32 / total as f32;
            DriveSpace {
                free: arke_core::format::format_size(free),
                used: used.clamp(0., 1.),
                bytes: (free, total),
            }
        });
        let label = crate::place_names::place_label(
            &SettingsStore::global(cx).read(cx).settings.place_names,
            place,
        );
        self.render_tree(
            &place.path,
            label,
            space,
            TreeIcon::Place(icon),
            0,
            None,
            current,
            false,
            out,
            cx,
        );
    }
}

fn tree_nav(
    path: Rc<Path>,
    (depth, level): (usize, usize),
    favorite: bool,
    expands: Option<bool>,
) -> NavRow {
    let (open, menu) = (Rc::clone(&path), Rc::clone(&path));
    NavRow {
        depth: level + 1,
        expanded: expands,
        open: Rc::new(move |this, window, cx| {
            this.open_clicked(open.to_path_buf(), gpui::Modifiers::default(), window, cx);
        }),
        expand: expands.is_some().then(|| -> Expand {
            Rc::new(move |this, want, cx| {
                if this.sidebar.read(cx).tree.is_open(&path, favorite) != want {
                    this.toggle_expand(path.to_path_buf(), favorite, cx);
                }
            })
        }),
        menu: Some(Rc::new(move |this, cx| {
            if favorite && depth == 0 {
                this.favorite_menu(&menu, cx)
            } else {
                this.tree_menu(&menu, depth, cx)
            }
        })),
        pin: None,
        section: None,
    }
}

pub(super) fn tree_key(favorite: bool, depth: usize, path: &Path) -> SharedString {
    let side = if favorite { "f" } else { "" };
    SharedString::from(format!("{side}tree-{depth}-{}", path.display()))
}

pub(super) fn parse_tree_key(key: &str) -> Option<(bool, usize, PathBuf)> {
    let (favorite, rest) = match key.strip_prefix("ftree-") {
        Some(rest) => (true, rest),
        None => (false, key.strip_prefix("tree-")?),
    };
    let (depth, path) = rest.split_once('-')?;
    Some((favorite, depth.parse().ok()?, PathBuf::from(path)))
}

fn marked_in_tree(here: &Path) -> Cow<'_, Path> {
    if !in_archive(here) {
        return Cow::Borrowed(here);
    }
    holding_file(here).parent().map_or_else(
        || Cow::Borrowed(here),
        |folder| Cow::Owned(folder.to_path_buf()),
    )
}

fn has_subfolder(fs: &dyn arke_core::Fs, dir: &Path, hiding: Hiding) -> bool {
    fs.read_dir(dir).is_ok_and(|iter| {
        iter.filter_map(Result::ok)
            .any(|e| e.is_dir_like() && !hiding.conceals(&e))
    })
}

pub(super) fn child_name(path: &Path) -> String {
    let name = display_name(path);
    match name.strip_prefix(r"\\").map(|s| s.trim_end_matches('\\')) {
        Some(share) => share.rsplit('\\').next().unwrap_or(share).to_owned(),
        None => name,
    }
}

fn list_subfolders(
    fs: &dyn arke_core::Fs,
    probe: Option<&dyn arke_core::net::NetProbe>,
    dir: &Path,
    local: bool,
    hiding: Hiding,
    look: &FirstLook,
) -> Result<Subfolders, Refused> {
    if let Some(Err(err)) = probe.and_then(|probe| probe.reconnect(dir)) {
        return Err(arke_core::net::describe(&err, true));
    }
    let entries: Vec<arke_core::Entry> =
        if let Some((probe, server)) = probe.zip(arke_core::net::share_server(dir)) {
            probe
                .shares(server)
                .map_or_default(|shares| arke_core::net::share_entries(&shares))
        } else {
            fs.read_dir(dir)
                .map_or_default(|iter| iter.filter_map(Result::ok).collect())
        };
    let mut folders: Vec<arke_core::Entry> = entries
        .into_iter()
        .filter(|e| e.is_dir_like() && !hiding.conceals(e))
        .collect();
    folders.sort_by(arke_core::sort::name_cmp);
    let dirs: Vec<PathBuf> = folders
        .iter()
        .map(|e| arke_core::site::canonical(dir.join(&*e.name)))
        .collect();
    let checked = if local { look.of(dir, &dirs) } else { 0..0 };
    let leaves = dirs[checked.clone()]
        .iter()
        .filter(|d| !has_subfolder(fs, d, hiding))
        .cloned()
        .collect();
    Ok(Subfolders {
        dirs,
        checked,
        leaves,
        local,
    })
}

pub(in crate::workspace) const fn in_this_pc(kind: PlaceKind, mapped: bool) -> bool {
    match kind {
        PlaceKind::Drive { remote: true, .. } => mapped,
        _ => matches!(
            kind,
            PlaceKind::Folder(KnownFolder::Profile | KnownFolder::Shared)
                | PlaceKind::Cloud
                | PlaceKind::Drive { remote: false, .. }
                | PlaceKind::Wsl
                | PlaceKind::Phone
        ),
    }
}

pub(in crate::workspace) const fn in_network_section(kind: PlaceKind) -> bool {
    matches!(kind, PlaceKind::Drive { remote: true, .. })
}

fn this_pc_count(places: &[Place]) -> usize {
    places.iter().filter(|p| can_follow_into(p)).count()
}

fn can_follow_into(place: &Place) -> bool {
    let mapped = matches!(place.kind, PlaceKind::Drive { remote: true, .. });
    in_this_pc(place.kind, true) && !(mapped && crate::drive_looks::is_unconnected(&place.path))
}

fn in_network(places: &[Place], here: &Path, mapped: bool) -> bool {
    !mapped
        && places.iter().any(|p| {
            matches!(p.kind, PlaceKind::Drive { remote: true, .. }) && here.starts_with(&p.path)
        })
}

fn follow_chain(places: &[Place], here: &Path) -> Vec<PathBuf> {
    let Some(root) = places
        .iter()
        .filter(|p| here.starts_with(&p.path) && can_follow_into(p))
        .map(|p| p.path.as_path())
        .max_by_key(|root| root.components().count())
    else {
        return Vec::new();
    };
    let mut chain: Vec<PathBuf> = here
        .ancestors()
        .skip(1)
        .take_while(|dir| dir.starts_with(root))
        .map(Path::to_path_buf)
        .collect();
    chain.reverse();
    chain
}

pub(in crate::workspace) fn place_default_name(
    settings: &crate::settings::Settings,
    shares: &[PathBuf],
    places: &[Place],
    path: &Path,
) -> Option<String> {
    use crate::place_names::{drive_default_name, key};
    let same = |other: &Path| key(other) == key(path);
    if let Some(drive) = places
        .iter()
        .find(|p| matches!(p.kind, PlaceKind::Drive { remote: true, .. }) && same(&p.path))
    {
        return Some(drive_default_name(drive));
    }
    if shares.iter().any(|p| same(p)) {
        return Some(share_label(path));
    }
    settings
        .remote_places
        .iter()
        .any(|p| same(&p.url))
        .then(|| remote_label(path))
}

fn map_drive_button(cx: &mut Context<Sidebar>) -> impl IntoElement + use<> {
    IconButton::new(
        "map-network-drive",
        Icon::Plus,
        t!("sidebar.add_location").into_owned(),
    )
    .size(IconButtonSize::Compact)
    .icon_color(theme::text_subtle())
    .into_div()
    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
        cx.emit(SidebarEvent::Action(SidebarAction::MapDrive));
    }))
    .tooltip_below(t!("sidebar.add_location"))
}

pub(super) fn cut_off(
    label: &str,
    weight: gpui::FontWeight,
    room: Pixels,
    cx: &App,
) -> Option<SharedString> {
    cx.text_system()
        .line_wrapper(theme::ui_font_at(weight), theme::fs_14())
        .should_truncate_line(label, room, "", gpui::TruncateFrom::End)
        .map(|_| SharedString::from(label.to_owned()))
}

fn loading_row(indent: Pixels) -> AnyElement {
    div()
        .flex_none()
        .h(theme::h_row_side())
        .flex()
        .items_center()
        .pl(indent)
        .text_size(theme::fs_12())
        .text_color(theme::text_subtle())
        .child(t!("info.loading").to_string())
        .into_any_element()
}

impl Workspace {
    fn sidebar_here(&self, cx: &App) -> Option<PathBuf> {
        if self.page_shown() {
            return None;
        }
        self.active_view()
            .read(cx)
            .display_path()
            .map(Path::to_path_buf)
    }

    pub(crate) fn spring_expand(
        &mut self,
        path: &Path,
        favorite: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.sidebar.read(cx).tree.is_open(path, favorite) {
            return false;
        }
        self.toggle_expand(path.to_path_buf(), favorite, cx);
        true
    }

    pub(crate) fn spring_collapse(&mut self, path: &Path, favorite: bool, cx: &mut Context<Self>) {
        if self.sidebar.read(cx).tree.is_open(path, favorite) {
            self.toggle_expand(path.to_path_buf(), favorite, cx);
        }
    }

    pub(super) fn toggle_expand(&mut self, path: PathBuf, favorite: bool, cx: &mut Context<Self>) {
        if !self
            .sidebar
            .update(cx, |s, _| s.toggle_folder(&path, favorite))
        {
            cx.notify();
            return;
        }
        self.list_tree_node(path, true, cx);
    }

    pub(crate) fn relist_gone_folders(&mut self, gone: &[PathBuf], cx: &mut Context<Self>) {
        let views: Vec<_> = self
            .tabs
            .iter()
            .flat_map(|t| t.panes.iter().map(|p| p.view.clone()))
            .collect();
        for view in views {
            view.update(cx, |v, cx| v.relist_if_gone(gone, cx));
        }
    }

    pub(crate) fn tree_folders_changed(
        &mut self,
        gone: &[PathBuf],
        new: &[PathBuf],
        cx: &mut Context<Self>,
    ) {
        if self.sidebar.update(cx, |s, _| s.folders_changed(gone, new)) {
            cx.notify();
        }
    }

    pub(crate) fn tree_folder_renamed(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        let listed = from.parent().is_some_and(|dir| {
            let tree = &self.sidebar.read(cx).tree;
            matches!(tree.children(dir), Some(Some(list)) if list.iter().any(|p| p == from))
        });
        if listed {
            self.sidebar.update(cx, |s, _| s.tree.renamed(from, to));
            self.tree_folders_changed(&[from.to_path_buf()], &[to.to_path_buf()], cx);
        }
    }

    pub(crate) fn tree_names_changed(
        &mut self,
        dir: &Path,
        gone: &[Arc<str>],
        new: &[Arc<str>],
        cx: &mut Context<Self>,
    ) {
        let tree = &self.sidebar.read(cx).tree;
        let list = match tree.children(dir) {
            Some(Some(list)) => Some(Rc::clone(list)),
            _ if tree.is_leaf(dir) => None,
            _ => return,
        };
        let names: HashSet<&str> = gone.iter().map(|n| &**n).collect();
        let gone: Vec<PathBuf> = list
            .iter()
            .flat_map(|list| list.iter())
            .filter(|p| {
                p.file_name()
                    .and_then(std::ffi::OsStr::to_str)
                    .is_some_and(|n| names.contains(n))
            })
            .cloned()
            .collect();
        let new: Vec<PathBuf> = new
            .iter()
            .map(|n| arke_core::site::canonical(dir.join(&**n)))
            .collect();
        self.tree_folders_changed(&gone, &new, cx);
    }

    pub(crate) fn tree_folder_rescanned(&mut self, dir: &Path, cx: &mut Context<Self>) {
        let known_empty = self.sidebar.update(cx, |s, _| s.tree.leaf.remove(dir));
        if known_empty || matches!(self.sidebar.read(cx).tree.children(dir), Some(Some(_))) {
            self.list_tree_node(dir.to_path_buf(), false, cx);
        }
    }

    fn list_tree_node(&mut self, path: PathBuf, asked: bool, cx: &mut Context<Self>) {
        let fs = Arc::clone(&self.services.fs);
        let shell = Arc::clone(&self.services.shell);
        let hiding = Hiding::of(&SettingsStore::global(cx).read(cx).settings);
        let look = self.sidebar.read(cx).first_look(None);
        let (tx, rx) = flume::bounded::<Result<Subfolders, Refused>>(1);
        let dir = path.clone();
        let spawned = std::thread::Builder::new()
            .name("tree".into())
            .spawn(move || {
                let root = dir.ancestors().last().unwrap_or(&dir);
                if !asked && shell.is_drive_unconnected(root) {
                    let _ = tx.send(Err((String::new(), arke_core::net::FailKind::Offline)));
                    return;
                }
                let local = shell.is_local_disk(&dir);
                let probe = shell.net_probe();
                let _ = tx.send(list_subfolders(
                    fs.as_ref(),
                    probe.as_deref(),
                    &dir,
                    local,
                    hiding,
                    &look,
                ));
            });
        if spawned.is_err() {
            return;
        }
        cx.spawn(async move |this, cx| {
            if let Ok(listed) = rx.recv_async().await {
                let _ = this.update(cx, |this, cx| {
                    if let Some((error, kind)) = this.tree_listed(&path, listed, hiding, cx)
                        && asked
                    {
                        let view = this.active_view().clone();
                        view.update(cx, |v, cx| v.expand_failed(&path, error, kind, cx));
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn tree_listed(
        &mut self,
        dir: &Path,
        listed: Result<Subfolders, Refused>,
        hiding: Hiding,
        cx: &mut Context<Self>,
    ) -> Option<Refused> {
        cx.notify();
        let listed = match listed {
            Ok(listed) => listed,
            Err(refused) => {
                self.sidebar.update(cx, |s, _| s.tree.unlisted(dir));
                return Some(refused);
            }
        };
        if Hiding::of(&SettingsStore::global(cx).read(cx).settings) == hiding {
            self.sidebar
                .update(cx, |s, _| s.tree.listed(dir.to_path_buf(), listed));
        }
        None
    }

    pub(in crate::workspace) fn tree_rehide(&mut self, cx: &mut Context<Self>) {
        let hiding = Hiding::of(&SettingsStore::global(cx).read(cx).settings);
        let Some(open) = self.sidebar.update(cx, |s, _| s.tree.rehide(hiding)) else {
            return;
        };
        for dir in open {
            self.list_tree_node(dir, false, cx);
        }
        cx.notify();
    }

    fn follow_tree(&mut self, here: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(here) = here else {
            return;
        };
        let here = marked_in_tree(&here).into_owned();
        let places = Arc::clone(&self.active_view().read(cx).places);
        let settings = &SettingsStore::global(cx).read(cx).settings;
        let mapped = settings.is_hidden(SidebarSection::Network);
        let section = if in_network(&places, &here, mapped) {
            SidebarSection::Network
        } else {
            SidebarSection::ThisPc
        };
        let off = settings.is_collapsed(section)
            || settings.is_hidden(section)
            || !settings.sidebar_follow;
        let look = self.sidebar.read(cx).first_look(Some(here.clone()));
        let Some(to_list) = self.sidebar.update(cx, |s, _| s.follow(here, &places, off)) else {
            return;
        };
        cx.notify();
        if to_list.is_empty() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.sidebar
            .update(cx, |s, _| s.follow_cancel = Some(Arc::clone(&cancel)));
        let fs = Arc::clone(&self.services.fs);
        let shell = Arc::clone(&self.services.shell);
        let hiding = Hiding::of(&SettingsStore::global(cx).read(cx).settings);
        let stopped = Arc::clone(&cancel);
        let (tx, rx) = flume::unbounded::<(PathBuf, Result<Subfolders, Refused>)>();
        let spawned = std::thread::Builder::new()
            .name("tree-follow".into())
            .spawn(move || {
                let probe = shell.net_probe();
                for dir in to_list {
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let local = shell.is_local_disk(&dir);
                    let listed =
                        list_subfolders(fs.as_ref(), probe.as_deref(), &dir, local, hiding, &look);
                    let refused = listed.is_err();
                    if tx.send((dir, listed)).is_err() || refused {
                        return;
                    }
                }
            });
        if spawned.is_err() {
            return;
        }
        cx.spawn(async move |this, cx| {
            while let Ok((dir, listed)) = rx.recv_async().await {
                if this
                    .update(cx, |this, cx| {
                        this.tree_listed(&dir, listed, hiding, cx);
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                if stopped.load(Ordering::Relaxed)
                    || !SettingsStore::global(cx).read(cx).settings.sidebar_follow
                {
                    return;
                }
                this.sidebar.read(cx).reveal.set(true);
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::workspace) fn check_pinned_leaves(&mut self, cx: &mut Context<Self>) {
        let (pins, hiding) = {
            let settings = &SettingsStore::global(cx).read(cx).settings;
            let pins: Vec<PathBuf> = settings
                .pinned
                .iter()
                .filter(|p| !settings.is_favorite_file(p))
                .cloned()
                .collect();
            (pins, Hiding::of(settings))
        };
        if pins.is_empty()
            || !self
                .sidebar
                .update(cx, |s, _| s.tree.wants_pin_check(&pins, hiding))
        {
            return;
        }
        let fs = Arc::clone(&self.services.fs);
        let shell = Arc::clone(&self.services.shell);
        let (tx, rx) = flume::bounded::<Vec<(PathBuf, bool)>>(1);
        let spawned = std::thread::Builder::new()
            .name("tree-pins".into())
            .spawn(move || {
                let found = pins
                    .into_iter()
                    .map(|dir| {
                        let leaf =
                            shell.is_local_disk(&dir) && !has_subfolder(fs.as_ref(), &dir, hiding);
                        (dir, leaf)
                    })
                    .collect();
                let _ = tx.send(found);
            });
        if spawned.is_err() {
            return;
        }
        cx.spawn(async move |this, cx| {
            if let Ok(found) = rx.recv_async().await {
                let _ = this.update(cx, |this, cx| this.pins_found(found, hiding, cx));
            }
        })
        .detach();
    }

    fn pins_found(&mut self, found: Vec<(PathBuf, bool)>, hiding: Hiding, cx: &mut Context<Self>) {
        if Hiding::of(&SettingsStore::global(cx).read(cx).settings) == hiding {
            self.sidebar.update(cx, |s, _| s.tree.leaves_found(found));
            cx.notify();
        }
    }

    fn check_leaves(&mut self, cx: &mut Context<Self>) {
        let Some(asked) = self.sidebar.update(cx, |s, _| s.tree.take_asked()) else {
            return;
        };
        let hiding = Hiding::of(&SettingsStore::global(cx).read(cx).settings);
        let fs = Arc::clone(&self.services.fs);
        let looked = crate::ask::on_thread("tree-leaves", move || {
            let look = |dir: PathBuf| {
                let leaf = !has_subfolder(fs.as_ref(), &dir, hiding);
                (dir, leaf)
            };
            asked.into_iter().map(look).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let found = looked.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                let now = Hiding::of(&SettingsStore::global(cx).read(cx).settings);
                let redraw = this.sidebar.update(cx, |s, _| {
                    let again = s.tree.asked_done();
                    now != hiding || s.tree.leaves_found(found) || again
                });
                if redraw {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn set_follow(&mut self, on: bool, cx: &mut Context<Self>) {
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(|st| st.sidebar_follow = on, cx);
        });
        if on {
            self.sidebar.update(cx, |s, _| s.followed = None);
            let here = self.sidebar_here(cx);
            self.follow_tree(here, cx);
        }
        cx.notify();
    }
}

impl Sidebar {
    pub(super) fn sync_follow_setting(&mut self, cx: &mut App) {
        if cfg!(target_os = "macos") && !SettingsStore::global(cx).read(cx).settings.sidebar_follow {
            if let Some(cancel) = self.follow_cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
            self.followed = None;
            self.reveal.set(false);
            self.tree.clear_automatic();
        }
    }

    pub(super) fn schedule_follow(
        &self,
        current: Option<&PathBuf>,
        places: &[Place],
        cx: &mut Context<Self>,
    ) {
        if !SettingsStore::global(cx).read(cx).settings.sidebar_follow {
            if let Some(cancel) = &self.follow_cancel {
                cancel.store(true, Ordering::Relaxed);
            }
            self.reveal.set(false);
            return;
        }
        let Some(here) = current else {
            return;
        };
        let count = this_pc_count(places);
        let followed = self
            .followed
            .as_ref()
            .is_some_and(|(path, n)| path == here && *n == count);
        if followed || self.follow_pending.replace(true) {
            return;
        }
        let workspace = self.workspace.clone();
        cx.defer(move |cx| {
            let _ = workspace.update(cx, |this, cx| {
                this.sidebar.read(cx).follow_pending.set(false);
                let here = this.sidebar_here(cx);
                this.follow_tree(here, cx);
            });
        });
    }
}

fn tree_label(label: String, space: Option<DriveSpace>) -> impl IntoElement {
    let Some(space) = space else {
        if crate::place_names::letter_suffix(&label).is_none() {
            return div()
                .flex_1()
                .min_w_0()
                .truncate()
                .pl(theme::s_4())
                .child(label);
        }
        return div()
            .flex_1()
            .min_w_0()
            .pl(theme::s_4())
            .flex()
            .child(crate::place_names::drive_name(label));
    };
    div()
        .flex_1()
        .min_w_0()
        .pl(theme::s_4())
        .relative()
        .line_height(gpui::relative(theme::LH_TIGHT))
        .flex()
        .items_center()
        .gap(theme::s_8())
        .child(crate::place_names::drive_name(label).flex_1())
        .child(
            div()
                .flex_none()
                .text_size(theme::fs_12())
                .text_color(theme::text_subtle())
                .child(space.free),
        )
        .child(
            div()
                .debug_selector(|| "drive usage bar".to_owned())
                .absolute()
                .left(theme::s_4())
                .right_0()
                .bottom(-(theme::s_2() + usage_bar_h()))
                .h(usage_bar_h())
                .rounded(theme::R_FULL)
                .bg(theme::line())
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(space.used))
                        .rounded(theme::R_FULL)
                        .bg(theme::usage_fill(space.used)),
                ),
        )
}

pub(super) fn row_look() -> crate::motion::Look {
    crate::motion::Look {
        fill: theme::selection(),
        line: None,
        radius: theme::r_8(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn disabling_follow_keeps_manual_branches() {
        let mut tree = Tree::default();
        let root = Path::new("/");
        let users = Path::new("/Users");
        let child = Path::new("/Users/example");
        tree.toggle(root, false);
        tree.follow_open(root);
        tree.follow_open(users);
        tree.follow_open(child);
        tree.toggle(users, false);
        tree.toggle(users, false);
        tree.clear_automatic();
        assert!(tree.is_open(root, false) && tree.is_open(users, false));
        assert!(!tree.is_open(child, false));
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn the_tree_marks_the_folder_an_archive_is_in() {
        let marked = |here: &str| marked_in_tree(Path::new(here)).into_owned();
        assert_eq!(marked(r"C:\t\docs"), Path::new(r"C:\t\docs"));
        assert_eq!(marked("archive://C:/t/pack.zip!"), Path::new(r"C:\t"));
        assert_eq!(marked("archive://C:/t/pack.zip!/a/b"), Path::new(r"C:\t"));
    }

    fn place(path: &str, kind: PlaceKind) -> Place {
        Place {
            label: path.to_owned(),
            path: PathBuf::from(path),
            kind,
        }
    }

    fn drive(path: &str, remote: bool) -> Place {
        place(
            path,
            PlaceKind::Drive {
                remote,
                space: None,
            },
        )
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "UNC paths")]
    fn a_server_opens_to_its_shares() {
        use arke_core::net::{NetProbe, Share};
        struct Nas;
        impl NetProbe for Nas {
            fn unc(&self, _: &Path) -> Option<PathBuf> {
                None
            }
            fn reach(&self, _: &str) -> arke_core::net::Reach {
                arke_core::net::Reach::Up
            }
            fn shares(&self, server: &str) -> std::io::Result<Vec<Share>> {
                assert_eq!(server, "nas");
                let share = |name: &str, kind| Share {
                    name: name.to_owned(),
                    kind,
                };
                Ok(vec![
                    share("video", 0),
                    share("docs", 0),
                    share("C$", 0),
                    share("printer", 1),
                ])
            }
        }
        let fs = arke_core::fake::FakeFs::new();
        let list = |dir: &str| {
            list_subfolders(
                fs.as_ref(),
                Some(&Nas),
                Path::new(dir),
                false,
                Hiding::default(),
                &FirstLook::default(),
            )
            .unwrap()
            .dirs
        };
        assert_eq!(
            list(r"\\nas"),
            [PathBuf::from(r"\\nas\docs"), PathBuf::from(r"\\nas\video")]
        );
        assert!(list(r"C:\gone").is_empty());
        let names = [r"\\nas\docs", r"\\nas\docs\2026", r"C:\a"].map(|p| child_name(Path::new(p)));
        assert_eq!(names, ["docs", "2026", "a"]);
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "Windows drive letters")]
    fn a_drive_that_isnt_connected_is_connected_before_it_is_listed() {
        use arke_core::net::{FailKind, NetProbe};
        use arke_core::{Entry, EntryKind};
        struct Mapped(Option<i32>);
        impl NetProbe for Mapped {
            fn unc(&self, _: &Path) -> Option<PathBuf> {
                None
            }
            fn reach(&self, _: &str) -> arke_core::net::Reach {
                arke_core::net::Reach::Up
            }
            fn reconnect(&self, _: &Path) -> Option<std::io::Result<()>> {
                Some(match self.0 {
                    Some(code) => Err(std::io::Error::from_raw_os_error(code)),
                    None => Ok(()),
                })
            }
        }
        const BAD_NETPATH: i32 = 53;
        let z = Path::new(r"Z:\");
        let fs = arke_core::fake::FakeFs::new();
        fs.insert_dir(z, vec![Entry::new("films", EntryKind::Dir, 0, None, 0)]);
        let list = |failing: Option<i32>| {
            list_subfolders(
                fs.as_ref(),
                Some(&Mapped(failing)),
                z,
                false,
                Hiding::default(),
                &FirstLook::default(),
            )
            .map(|listed| listed.dirs)
        };
        assert_eq!(list(None).unwrap(), [PathBuf::from(r"Z:\films")]);
        let read = fs.read_dir_calls();
        let (reason, kind) = list(Some(BAD_NETPATH)).unwrap_err();
        assert!(!reason.is_empty() && kind == FailKind::Offline);
        assert_eq!(fs.read_dir_calls(), read, "nothing is read from it");

        let mut tree = Tree::default();
        assert!(tree.toggle(z, false));
        tree.unlisted(z);
        assert!(!tree.is_open(z, false) && !tree.is_leaf(z));
        assert!(tree.children(z).is_none(), "listed anew the next time");
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn a_renamed_folder_stays_as_it_was() {
        let p = |path: &str| PathBuf::from(path);
        let mut tree = Tree::default();
        let both = vec![p(r"C:\w\a"), p(r"C:\w\b")];
        tree.listed(p(r"C:\w"), looked_into(both, Vec::new()));
        let inside = vec![p(r"C:\w\a\in")];
        tree.listed(p(r"C:\w\a"), looked_into(inside.clone(), inside));
        tree.open.insert(p(r"C:\w\a"));

        let (from, to) = (p(r"C:\w\a"), p(r"C:\w\z"));
        tree.renamed(&from, &to);
        tree.forget(&from);
        tree.appeared(Path::new(r"C:\w"), vec![to.clone()]);

        let listed = |tree: &Tree, dir: &str| {
            let dirs = tree.children(Path::new(dir)).cloned().flatten();
            dirs.map(|dirs| dirs.to_vec())
        };
        assert_eq!(listed(&tree, r"C:\w"), Some(vec![p(r"C:\w\b"), to.clone()]));
        assert_eq!(listed(&tree, r"C:\w\z"), Some(vec![p(r"C:\w\z\in")]));
        assert!(tree.is_open(&to, false), "still open");
        assert!(tree.is_leaf(Path::new(r"C:\w\z\in")), "still no arrow");
        assert_eq!(listed(&tree, r"C:\w\a"), None);
        assert!(!tree.is_open(&from, false));
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn the_tree_lists_the_folders_the_file_list_shows() {
        use arke_core::{Entry, EntryKind};
        let fs = arke_core::fake::FakeFs::new();
        let folder =
            |name: &str, attributes: u32| Entry::new(name, EntryKind::Dir, 0, None, attributes);
        fs.insert_dir(
            r"C:\w",
            vec![folder("a", 0), folder(".git", 0), folder("h", 0x2)],
        );
        let list = |hiding: Hiding| {
            let (w, look) = (Path::new(r"C:\w"), FirstLook::default());
            let listed = list_subfolders(fs.as_ref(), None, w, false, hiding, &look);
            listed.unwrap().dirs
        };
        let dots = Hiding {
            dot_hidden: true,
            ..Hiding::default()
        };
        assert_eq!(list(dots), [PathBuf::from(r"C:\w\a")]);
        let shown = Hiding {
            show_hidden: true,
            ..dots
        };
        let mut every = list(shown);
        every.sort();
        assert_eq!(
            every,
            [r"C:\w\.git", r"C:\w\a", r"C:\w\h"].map(PathBuf::from)
        );
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "Windows' sort keys")]
    fn the_tree_sorts_as_the_file_list_does() {
        use arke_core::{Entry, EntryKind};
        let fs = arke_core::fake::FakeFs::new();
        let folder = |name: &str| Entry::new(name, EntryKind::Dir, 0, None, 0);
        let w = Path::new(r"C:\w");
        fs.insert_dir(w, ["zoo", "École", "b10", "b2"].map(folder).to_vec());
        let listed = list_local(&fs, w, &FirstLook::default());
        let named = |names: &[&str]| names.iter().map(|n| w.join(n)).collect::<Vec<_>>();
        assert_eq!(listed.dirs, named(&["b2", "b10", "École", "zoo"]));

        let mut tree = Tree::default();
        tree.listed(w.to_path_buf(), listed);
        assert!(tree.appeared(w, named(&["été", "b1", "zoo", "échec"])));
        let listed = tree.children(w).cloned().flatten().expect("listed");
        let all = ["b1", "b2", "b10", "échec", "École", "été", "zoo"];
        assert_eq!(listed[..], named(&all));
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "Windows drive letters")]
    fn a_folder_with_very_many_subfolders_lists_them_all() {
        use arke_core::{Entry, EntryKind};
        const FOLDERS: usize = 20_000;
        let fs = arke_core::fake::FakeFs::new();
        let name = |n: usize| format!("f{n:05}");
        let folder = |name: String| Entry::new(name, EntryKind::Dir, 0, None, 0);
        let w = Path::new(r"C:\w");
        fs.insert_dir(w, (0..FOLDERS).rev().map(|n| folder(name(n))).collect());
        for n in 0..FOLDERS {
            let inside = (n % 2 == 0).then(|| folder("in".to_owned()));
            fs.insert_dir(w.join(name(n)), inside.into_iter().collect());
        }
        let mut look = FirstLook {
            rows: 4,
            toward: None,
        };
        let read = fs.read_dir_calls();
        let listed = list_local(&fs, w, &look);
        let all: Vec<PathBuf> = (0..FOLDERS).map(|n| w.join(name(n))).collect();
        assert_eq!(listed.dirs, all);
        assert_eq!(listed.checked, 0..4);
        assert_eq!(listed.leaves, [1, 3].map(|n| w.join(name(n))));
        assert_eq!(fs.read_dir_calls() - read, 5, "the folder and four in it");

        look.toward = Some(w.join(name(15_000)).join("in"));
        assert_eq!(list_local(&fs, w, &look).checked, 14_996..15_004);
        look.toward = Some(w.join(name(FOLDERS - 1)));
        assert_eq!(list_local(&fs, w, &look).checked, FOLDERS - 5..FOLDERS);

        let mut tree = Tree::default();
        tree.listed(w.to_path_buf(), listed);
        let new = (0..FOLDERS).map(|n| w.join(format!("f{n:05} (2)")));
        let started = std::time::Instant::now();
        assert!(tree.appeared(w, new.collect()));
        let took = started.elapsed();
        let listed = tree.children(w).cloned().flatten().expect("listed");
        assert_eq!(listed.len(), FOLDERS * 2);
        assert_eq!(listed[..2], [w.join("f00000"), w.join("f00000 (2)")]);
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "Windows drive letters")]
    fn subfolders_are_looked_into_as_they_come_near() {
        let w = Path::new(r"C:\w");
        let dirs: Vec<PathBuf> = (0..9).map(|n| w.join(n.to_string())).collect();
        let listed = || Subfolders {
            dirs: dirs.clone(),
            checked: 0..2,
            leaves: vec![dirs[1].clone()],
            local: true,
        };
        let mut tree = Tree::default();
        tree.listed(w.to_path_buf(), listed());
        assert!(!tree.ask_leaves(w, &dirs[..2]), "known");
        assert!(tree.ask_leaves(w, &dirs[..4]));
        assert!(!tree.ask_leaves(w, &dirs[3..5]), "someone sees to it");
        assert_eq!(tree.take_asked().as_deref(), Some(&dirs[2..5]));
        assert!(!tree.ask_leaves(w, &dirs[..5]));
        assert!(!tree.ask_leaves(w, &dirs[5..6]), "not now");
        assert!(tree.take_asked().is_none());
        assert!(tree.leaves_found(vec![(dirs[2].clone(), false), (dirs[3].clone(), true)]));
        assert!(tree.is_leaf(&dirs[1]) && !tree.is_leaf(&dirs[2]) && tree.is_leaf(&dirs[3]));
        assert!(tree.asked_done(), "the sixth is to ask again");
        assert!(tree.ask_leaves(w, &dirs[5..6]));
        assert!(tree.take_asked().is_some());
        assert!(!tree.asked_done());

        tree.listed(w.to_path_buf(), listed());
        assert!(tree.is_leaf(&dirs[3]), "until it is looked into again");
        assert!(tree.ask_leaves(w, &dirs[3..4]));
        let slow = Subfolders {
            checked: 0..0,
            leaves: Vec::new(),
            local: false,
            ..listed()
        };
        tree.listed(w.to_path_buf(), slow);
        assert!(!tree.ask_leaves(w, &dirs) && !tree.is_leaf(&dirs[3]));
    }

    fn looked_into(dirs: Vec<PathBuf>, leaves: Vec<PathBuf>) -> Subfolders {
        Subfolders {
            checked: 0..dirs.len(),
            dirs,
            leaves,
            local: true,
        }
    }

    fn list_local(fs: &arke_core::fake::FakeFs, dir: &Path, look: &FirstLook) -> Subfolders {
        list_subfolders(fs, None, dir, true, Hiding::default(), look).unwrap()
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "Windows drive letters")]
    fn the_tree_opens_from_the_innermost_root_down_to_the_parent() {
        let places = [
            drive(r"C:\", false),
            place(r"C:\Users\me", PlaceKind::Folder(KnownFolder::Profile)),
            place(
                r"C:\Users\me\Desktop",
                PlaceKind::Folder(KnownFolder::Desktop),
            ),
            drive(r"Z:\", true),
        ];
        let paths = |chain: Vec<PathBuf>| -> Vec<String> {
            chain.iter().map(|p| p.display().to_string()).collect()
        };
        assert_eq!(
            paths(follow_chain(&places, Path::new(r"C:\work\reports\2026"))),
            [r"C:\", r"C:\work", r"C:\work\reports"]
        );
        assert_eq!(
            paths(follow_chain(&places, Path::new(r"C:\Users\me\Desktop\a"))),
            [r"C:\Users\me", r"C:\Users\me\Desktop"]
        );
        assert!(
            follow_chain(&places, Path::new(r"C:\")).is_empty(),
            "a root"
        );
        assert_eq!(
            paths(follow_chain(&places, Path::new(r"Z:\docs\a"))),
            [r"Z:\", r"Z:\docs"]
        );
        assert!(follow_chain(&places, Path::new(r"\nas\docs\a")).is_empty());
        assert!(in_network(&places, Path::new(r"Z:\docs"), false));
        assert!(!in_network(&places, Path::new(r"Z:\docs"), true));
        assert!(!in_network(&places, Path::new(r"C:\work"), false));
    }

    fn listed_tree() -> Tree {
        let mut tree = Tree::default();
        let p = PathBuf::from;
        let both = vec![p(r"C:\w\a"), p(r"C:\w\r")];
        tree.listed(p(r"C:\w"), looked_into(both, vec![p(r"C:\w\a")]));
        tree.listed(p(r"C:\w\r"), looked_into(vec![p(r"C:\w\r\y")], Vec::new()));
        tree.open.insert(p(r"C:\w\r"));
        tree.fav_open.insert(p(r"C:\w\r\y"));
        tree
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn a_forgotten_folder_leaves_its_parent_and_takes_what_was_under_it() {
        let mut tree = listed_tree();
        assert!(tree.forget(Path::new(r"C:\w\r")));
        let listed = tree.children(Path::new(r"C:\w")).cloned().flatten();
        assert_eq!(listed.as_deref(), Some(&[PathBuf::from(r"C:\w\a")][..]));
        assert!(tree.children(Path::new(r"C:\w\r")).is_none());
        assert!(!tree.is_open(Path::new(r"C:\w\r"), false));
        assert!(!tree.is_open(Path::new(r"C:\w\r\y"), true));
        assert!(!tree.forget(Path::new(r"C:\w\r")), "nothing left to forget");
        assert!(!tree.forget(Path::new(r"C:\w\a.txt")), "a file isn't in it");
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn forgetting_many_at_once_is_forgetting_each() {
        let files: Vec<PathBuf> = (0..20_000)
            .map(|i| PathBuf::from(format!(r"C:\w\note {i:05}.txt")))
            .collect();
        let mut gone: HashSet<&Path> = files.iter().map(PathBuf::as_path).collect();
        let started = std::time::Instant::now();
        assert!(
            !listed_tree().forget_all(&gone),
            "files alone change nothing"
        );
        gone.insert(Path::new(r"C:\w\r"));
        let mut tree = listed_tree();
        assert!(tree.forget_all(&gone));
        let took = started.elapsed();
        let mut one = listed_tree();
        assert!(one.forget(Path::new(r"C:\w\r")));
        for (all, each) in [(&tree.open, &one.open), (&tree.fav_open, &one.fav_open)] {
            assert_eq!(all, each);
        }
        assert_eq!(tree.leaf, one.leaf);
        assert_eq!(tree.children, one.children);
        assert!(
            took < std::time::Duration::from_secs(1),
            "20,000 paths took {took:?}"
        );
    }

    #[test]
    fn a_new_folder_joins_the_listed_ones_in_order() {
        let mut tree = listed_tree();
        let new = |path: &str| vec![PathBuf::from(path)];
        assert!(tree.appeared(Path::new(r"C:\w"), new(r"C:\w\B")));
        let listed = tree
            .children(Path::new(r"C:\w"))
            .cloned()
            .flatten()
            .unwrap();
        assert_eq!(
            *listed,
            [r"C:\w\a", r"C:\w\B", r"C:\w\r"].map(PathBuf::from)
        );
        assert!(!tree.appeared(Path::new(r"C:\w"), new(r"C:\w\B")));
        assert!(tree.is_leaf(Path::new(r"C:\w\a")));
        assert!(tree.appeared(Path::new(r"C:\w\a"), new(r"C:\w\a\n")));
        assert!(!tree.is_leaf(Path::new(r"C:\w\a")));
    }

    #[test]
    fn tree_keys_read_back() {
        for (favorite, depth, path) in [(false, 2, r"C:\a-b\c"), (true, 0, r"C:\x")] {
            let key = tree_key(favorite, depth, Path::new(path));
            assert_eq!(
                parse_tree_key(&key),
                Some((favorite, depth, PathBuf::from(path)))
            );
        }
        assert_eq!(parse_tree_key("sidebar-home"), None);
    }
}
