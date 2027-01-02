// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use arke_core::sort::{SortColumn, SortSpec};
use gpui::{App, AppContext, Context, Entity, Global, Subscription, Task};
use serde::{Deserialize, Serialize};

use crate::explorer::groups::Grouping;
use crate::explorer::{IconSize, ViewMode};
use crate::json_store::{self, Step};
use crate::prefs::Col;
use crate::session_state::SessionKeeper;

mod export;
mod favorites;
mod file;
mod groups;
mod migrate;
mod read;

use export::EXPORT_MARK;
pub(crate) use export::{BackupError, Programs, export_json, parse_export};
use file::{LoadedFiles, Written, read_files_at_start, save_change};
pub(crate) use file::{
    default_path, home_opens_arke, load, redirection_guard_by_policy, turn_off_takeover,
};
pub(crate) use groups::FavoriteGroup;
use migrate::{OLD_TAB_SWITCH, OLD_THIS_PC_COLLAPSED, SETTINGS_VERSION};

const SAVE_DELAY: Duration = Duration::from_millis(500);
pub(crate) const RESTORED_WINDOWS_MAX: usize = 20;
pub(crate) const RECENT_MAX: usize = 50;
pub(crate) const FAVORITES_MAX: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PinPlace {
    Tiles,
    List,
    AsList,
    Already,
}

#[derive(PartialEq, Eq)]
pub(crate) struct KnownPins {
    owners: std::collections::BTreeMap<String, String>,
    verbs: std::collections::BTreeMap<String, String>,
    types: std::collections::BTreeMap<String, Vec<String>>,
    seen: std::collections::BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PinSlot {
    Tile(usize),
    List(usize),
    Group { group: usize, at: usize },
}

pub(crate) struct RemovedFavorite {
    path: PathBuf,
    slot: PinSlot,
    group: Option<FavoriteGroup>,
    name: Option<String>,
    icon: Option<PathBuf>,
    file: bool,
    default_tiles: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SidebarSection {
    Home,
    Favorites,
    ThisPc,
    Network,
    Shelf,
    RecycleBin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HomePart {
    Favorites,
    Drives,
    Network,
    Recent,
}

impl HomePart {
    const ALL: [Self; 4] = [Self::Favorites, Self::Drives, Self::Network, Self::Recent];

    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Favorites => "favorites",
            Self::Drives => "drives",
            Self::Network => "network",
            Self::Recent => "recent",
        }
    }
}

fn lenient_field<'de, D, T>(deserializer: D, field: &str) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let raw = serde_json::Value::deserialize(deserializer)?;
    Ok(T::deserialize(&raw).unwrap_or_else(|err| {
        log::warn!(
            "settings: {field} is {raw}, which this version doesn't know; using the default ({err})"
        );
        T::default()
    }))
}

mod lenient {
    macro_rules! fields {
        ($($field:ident),* $(,)?) => {$(
            pub(super) fn $field<'de, D, T>(deserializer: D) -> Result<T, D::Error>
            where
                D: serde::Deserializer<'de>,
                T: serde::de::DeserializeOwned + Default,
            {
                super::lenient_field(deserializer, stringify!($field))
            }
        )*};
    }

    fields!(page, expanded, searches, scope, split);
}

const BACKDROP_KEY: &str = "backdrop";
const BACKDROP_ACRYLIC: &str = "acrylic";

const HANDLED_KEYS: [&str; 6] = [
    BACKDROP_KEY,
    OLD_TAB_SWITCH,
    OLD_THIS_PC_COLLAPSED,
    "use_teracopy",
    "space_quicklook",
    EXPORT_MARK,
];

fn downgrade_material(value: &mut serde_json::Value) {
    let Some(object) = value.as_object_mut() else {
        return;
    };
    if object.get("material").and_then(serde_json::Value::as_str) == Some("acrylic") {
        object.insert("material".into(), "mica".into());
        object.insert(BACKDROP_KEY.into(), BACKDROP_ACRYLIC.into());
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TabLayout {
    #[default]
    Vertical,
    Horizontal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NavPlace {
    #[default]
    SidebarTop,
    PaneBar,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TabStripPlace {
    #[default]
    OwnRow,
    TitleBar,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NewTabAction {
    #[default]
    GoToFolder,
    Home,
    CurrentFolder,
    Folder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PeekAt {
    Off,
    Column,
    Edge,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LastTabAction {
    #[default]
    CloseWindow,
    Home,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WindowSwitcherMode {
    #[default]
    Off,
    Active,
    All,
}

impl WindowSwitcherMode {
    pub(crate) const fn as_raw(self) -> i32 {
        match self {
            Self::Off => 0,
            Self::Active => 1,
            Self::All => 2,
        }
    }

    pub(crate) const fn from_raw(value: i32) -> Self {
        match value {
            1 => Self::Active,
            2 => Self::All,
            _ => Self::Off,
        }
    }

    pub(crate) const fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub(crate) enum Accent {
    #[default]
    Arke,
    Windows,
    Color(u32),
}

impl Accent {
    pub(crate) fn parse_hex(text: &str) -> Option<u32> {
        let digits = text.trim().trim_start_matches('#');
        if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(digits, 16).ok()?;
        match digits.len() {
            6 => Some(value),
            3 => {
                let (r, g, b) = ((value >> 8) & 0xf, (value >> 4) & 0xf, value & 0xf);
                Some(((r * 17) << 16) | ((g * 17) << 8) | (b * 17))
            }
            _ => None,
        }
    }

    pub(crate) fn hex(color: u32) -> String {
        format!("#{:06X}", color & 0x00ff_ffff)
    }
}

impl From<String> for Accent {
    fn from(text: String) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "windows" => Self::Windows,
            other => Self::parse_hex(other).map_or(Self::Arke, Self::Color),
        }
    }
}

impl From<Accent> for String {
    fn from(accent: Accent) -> Self {
        match accent {
            Accent::Arke => "arke".into(),
            Accent::Windows => "windows".into(),
            Accent::Color(color) => Accent::hex(color).to_ascii_lowercase(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub(crate) enum Tint {
    #[default]
    None,
    Accent,
    Paper,
    White,
    Color(u32),
}

impl From<String> for Tint {
    fn from(text: String) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "accent" => Self::Accent,
            "paper" => Self::Paper,
            "white" => Self::White,
            other => Accent::parse_hex(other).map_or(Self::None, Self::Color),
        }
    }
}

impl From<Tint> for String {
    fn from(tint: Tint) -> Self {
        match tint {
            Tint::None => "none".into(),
            Tint::Accent => "accent".into(),
            Tint::Paper => "paper".into(),
            Tint::White => "white".into(),
            Tint::Color(color) => Accent::hex(color).to_ascii_lowercase(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DarkShade {
    #[default]
    Black,
    Gray,
    Pure,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FileIcons {
    #[default]
    Arke,
    System,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CopyPathStyle {
    #[default]
    Quoted,
    Plain,
    Slash,
}

impl CopyPathStyle {
    pub(crate) fn format(self, path: &str) -> String {
        match self {
            Self::Quoted => format!("\"{path}\""),
            Self::Plain => path.to_owned(),
            Self::Slash => path.replace('\\', "/"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Material {
    #[default]
    Mica,
    MicaAlt,
    Acrylic,
    Solid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StartLocation {
    #[default]
    Home,
    LastFolder,
    LastSession,
    HomePage,
    Folder,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct SessionTab {
    pub(crate) panes: Vec<PathBuf>,
    #[serde(default)]
    pub(crate) active_pane: usize,
    #[serde(default = "half")]
    pub(crate) ratio: f32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) name: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) synced: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) home: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient::page"
    )]
    pub(crate) page: Option<SessionPage>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "lenient::expanded"
    )]
    pub(crate) expanded: Vec<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "lenient::searches"
    )]
    pub(crate) searches: Vec<Option<SessionSearch>>,
    #[serde(flatten)]
    pub(crate) other: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SessionSearch {
    pub(crate) text: String,
    #[serde(default, deserialize_with = "lenient::scope")]
    pub(crate) scope: crate::explorer::scope::Scope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) within: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SessionPage {
    Settings,
    Recycle,
    Shelf,
}

const fn half() -> f32 {
    0.5
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Session {
    pub(crate) tabs: Vec<SessionTab>,
    pub(crate) active: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) workspace: Option<SessionWorkspace>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient::split"
    )]
    pub(crate) split: Option<SessionSplit>,
    #[serde(flatten)]
    pub(crate) other: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct SessionSplit {
    pub(crate) right_from: usize,
    pub(crate) shown: [usize; 2],
    #[serde(default = "half")]
    pub(crate) ratio: f32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) synced: bool,
    #[serde(flatten)]
    pub(crate) other: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct SessionWorkspace {
    pub(crate) name: String,
    pub(crate) tabs: Vec<usize>,
    #[serde(flatten)]
    pub(crate) other: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SessionWindow {
    #[serde(flatten)]
    pub(crate) session: Session,
    pub(crate) place: Option<WindowPlace>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) taskbar: Option<u32>,
}

impl SessionTab {
    pub(crate) fn shows_same(&self, other: &Self) -> bool {
        (self.home, self.page) == (other.home, other.page)
            && self.panes.len() == other.panes.len()
            && (self.panes.iter())
                .zip(&other.panes)
                .all(|(a, b)| arke_core::path::same(a, b))
    }

    pub(crate) fn same_pin(&self, other: &Self) -> bool {
        self.shows_same(other) || (self.page.is_some() && self.page == other.page)
    }
}

impl Session {
    pub(crate) fn put_in_front(&mut self, tabs: Vec<SessionTab>) {
        let by = tabs.len();
        if !self.tabs.is_empty() {
            self.active += by;
        }
        if let Some(split) = &mut self.split {
            split.right_from += by;
            split.shown = split.shown.map(|ix| ix + by);
        }
        if let Some(workspace) = &mut self.workspace {
            for ix in &mut workspace.tabs {
                *ix += by;
            }
        }
        self.tabs.splice(0..0, tabs);
    }

    pub(crate) fn shows_two(&self) -> bool {
        let front = self.tabs.get(self.active);
        self.split.is_some() || front.is_some_and(|t| t.panes.len() > 1)
    }
}

impl SessionWindow {
    pub(crate) fn first_folder(&self) -> Option<&PathBuf> {
        self.session.tabs.first().and_then(|t| t.panes.first())
    }

    pub(crate) fn taskbar_order(windows: &[Self]) -> Vec<usize> {
        let mut order: Vec<usize> = (0..windows.len()).collect();
        order.sort_by_key(|&ix| windows[ix].taskbar.unwrap_or(u32::MAX));
        order
    }

    pub(crate) fn first_in_taskbar(windows: &[Self]) -> usize {
        Self::taskbar_order(windows).first().copied().unwrap_or(0)
    }

    pub(crate) fn keep_unknown_keys_of(windows: &mut [Self], saved: &[Self]) {
        let mut taken = vec![false; saved.len()];
        for window in windows {
            let shares_a_tab = |old: &Self| {
                window
                    .session
                    .tabs
                    .iter()
                    .any(|tab| old.session.tabs.iter().any(|t| t.panes == tab.panes))
            };
            let Some(ix) = (0..saved.len()).find(|&ix| !taken[ix] && shares_a_tab(&saved[ix]))
            else {
                continue;
            };
            taken[ix] = true;
            window.session.keep_unknown_keys_of(&saved[ix].session);
            if let Some(place) = &mut window.place {
                place.keep_unknown_keys_of(saved[ix].place.as_ref());
            }
        }
    }
}

impl Session {
    pub(crate) fn keep_unknown_keys_of(&mut self, saved: &Self) {
        keep_unknown_keys(&saved.other, &mut self.other);
        let mut taken = vec![false; saved.tabs.len()];
        for tab in &mut self.tabs {
            let Some(ix) =
                (0..saved.tabs.len()).find(|&ix| !taken[ix] && saved.tabs[ix].panes == tab.panes)
            else {
                continue;
            };
            taken[ix] = true;
            tab.keep_unknown_keys_of(Some(&saved.tabs[ix]));
        }
        if let Some(split) = &mut self.split {
            split.keep_unknown_keys_of(saved.split.as_ref());
        }
        if let Some(workspace) = &mut self.workspace {
            workspace.keep_unknown_keys_of(
                saved
                    .workspace
                    .as_ref()
                    .filter(|w| w.name == workspace.name),
            );
        }
    }
}

pub(crate) trait KeepsUnknownKeys {
    fn unknown_keys(&self) -> &serde_json::Map<String, serde_json::Value>;
    fn unknown_keys_mut(&mut self) -> &mut serde_json::Map<String, serde_json::Value>;

    fn keep_unknown_keys_of(&mut self, saved: Option<&Self>) {
        if let Some(saved) = saved {
            keep_unknown_keys(saved.unknown_keys(), self.unknown_keys_mut());
        }
    }
}

macro_rules! keeps_unknown_keys {
    ($($kind:ty),* $(,)?) => {$(
        impl KeepsUnknownKeys for $kind {
            fn unknown_keys(&self) -> &serde_json::Map<String, serde_json::Value> {
                &self.other
            }
            fn unknown_keys_mut(&mut self) -> &mut serde_json::Map<String, serde_json::Value> {
                &mut self.other
            }
        }
    )*};
}

keeps_unknown_keys!(
    SessionTab,
    SessionWorkspace,
    SessionSplit,
    WindowPlace,
    PropertiesPlace,
    RemotePlace,
    ColumnViewWidths,
    TableTime,
);

fn keep_unknown_keys(
    from: &serde_json::Map<String, serde_json::Value>,
    into: &mut serde_json::Map<String, serde_json::Value>,
) {
    for (key, value) in from {
        if !into.contains_key(key) {
            into.insert(key.clone(), value.clone());
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct PropertiesPlace {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    #[serde(default)]
    pub(crate) height: Option<f32>,
    #[serde(default)]
    pub(crate) scale: Option<f32>,
    #[serde(flatten)]
    pub(crate) other: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct WindowPlace {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
    #[serde(default)]
    pub(crate) maximized: bool,
    #[serde(flatten)]
    pub(crate) other: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NavScope {
    #[default]
    AcrossTabs,
    WithinTab,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct RemotePlace {
    pub(crate) url: PathBuf,
    pub(crate) key_file: Option<PathBuf>,
    #[serde(flatten)]
    pub(crate) other: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ColumnWidths {
    widths: [Option<u16>; Col::COUNT],
    pub(crate) other: serde_json::Map<String, serde_json::Value>,
}

impl ColumnWidths {
    pub(crate) const fn get(&self, col: Col) -> Option<u16> {
        self.widths[col as usize]
    }

    pub(crate) const fn set(&mut self, col: Col, width: Option<u16>) {
        self.widths[col as usize] = width;
    }
}

impl Serialize for ColumnWidths {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap as _;
        let mut map = serializer.serialize_map(None)?;
        for col in Col::ALL {
            let width = self.get(col);
            if width.is_some() || !Col::OF_ZIP.contains(&col) {
                map.serialize_entry(col.key(), &width)?;
            }
        }
        for (key, value) in &self.other {
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for ColumnWidths {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error as _;
        let serde_json::Value::Object(saved) = serde_json::Value::deserialize(deserializer)? else {
            return Err(D::Error::custom("column widths are a map"));
        };
        let mut out = Self::default();
        for (key, value) in saved {
            if let Some(col) = Col::from_key(&key) {
                out.set(col, Option::deserialize(value).map_err(D::Error::custom)?);
            } else {
                out.other.insert(key, value);
            }
        }
        Ok(out)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ColumnViewWidths {
    pub(crate) parent: Option<u16>,
    pub(crate) current: Option<u16>,
    #[serde(flatten)]
    pub(crate) other: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FolderOrder {
    #[cfg_attr(not(target_os = "macos"), default)]
    First,
    AlwaysFirst,
    #[cfg_attr(target_os = "macos", default)]
    Mixed,
}

impl FolderOrder {
    pub(crate) const fn apply(self, mut spec: SortSpec) -> SortSpec {
        spec.mixed = matches!(self, Self::Mixed);
        spec.always_first = matches!(self, Self::AlwaysFirst);
        spec
    }

    pub(crate) const fn of(spec: &SortSpec) -> Self {
        if spec.mixed {
            Self::Mixed
        } else if spec.always_first {
            Self::AlwaysFirst
        } else {
            Self::First
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Language {
    #[default]
    System,
    Is(&'static arke_lang::Lang),
}

impl Language {
    #[cfg(test)]
    pub(crate) fn of(code: &str) -> Option<Self> {
        arke_lang::find(code).map(Self::Is)
    }

    pub(crate) fn locale(self) -> String {
        if std::env::var_os("ARKE_LANG").is_some() {
            return crate::platform::sys::ui_locale();
        }
        match self {
            Self::System => crate::platform::sys::ui_locale(),
            Self::Is(lang) => lang.code.into(),
        }
    }
}

impl Serialize for Language {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::System => serializer.serialize_str("system"),
            Self::Is(lang) => serializer.serialize_str(&lang.setting()),
        }
    }
}

impl<'de> Deserialize<'de> for Language {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        if name == "system" {
            return Ok(Self::System);
        }
        arke_lang::from_setting(&name)
            .map(Self::Is)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown language `{name}`")))
    }
}

pub(crate) use arke_ui::theme::Density;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TableTime {
    pub(crate) ms: u64,
    pub(crate) done: bool,
    #[serde(flatten)]
    pub(crate) other: serde_json::Map<String, serde_json::Value>,
}

impl TableTime {
    pub(crate) fn learn(
        times: &mut std::collections::BTreeMap<String, Self>,
        volume: String,
        new: Self,
    ) {
        let known = times.get(&volume);
        if new.done || known.is_none_or(|k| !k.done && new.ms > k.ms) {
            let mut new = new;
            new.keep_unknown_keys_of(known);
            times.insert(volume, new);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one bool per on/off setting in settings.json"
)]
pub(crate) struct Settings {
    pub(crate) version: u32,
    pub(crate) pinned: Vec<PathBuf>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) favorite_groups: Vec<FavoriteGroup>,
    pub(crate) favorite_files: Vec<PathBuf>,
    pub(crate) favorites: Option<Vec<PathBuf>>,
    pub(crate) quick_access_seen: Option<Vec<PathBuf>>,
    pub(crate) recycle_pinned: bool,
    pub(crate) tab_layout: TabLayout,
    pub(crate) tab_strip_place: TabStripPlace,
    pub(crate) one_tab_per_folder: bool,
    pub(crate) double_click_closes_tab: bool,
    pub(crate) new_tab: NewTabAction,
    pub(crate) new_tab_folder: Option<PathBuf>,
    pub(crate) last_tab: LastTabAction,
    pub(crate) density: Density,
    pub(crate) preview_pane: bool,
    pub(crate) external_preview: String,
    pub(crate) external_preview_switch: String,
    pub(crate) search_default: crate::explorer::scope::Scope,
    pub(crate) global_search: bool,
    pub(crate) search_skip_build_dirs: bool,
    pub(crate) search_history: bool,
    pub(crate) remember_folders: bool,
    pub(crate) remember_commands: bool,
    pub(crate) home_recent_files: bool,
    pub(crate) home_hidden: Vec<String>,
    pub(crate) home_folded: Vec<String>,
    pub(crate) search_network: Vec<PathBuf>,
    pub(crate) search_network_auto: bool,
    pub(crate) search_network_excluded: Vec<PathBuf>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) mac_search_folders: Vec<PathBuf>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) mac_volume_ids: std::collections::BTreeMap<PathBuf, String>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) mac_folder_bookmarks: std::collections::BTreeMap<PathBuf, String>,
    pub(crate) mac_user_files: bool,
    pub(crate) mac_sort_migrated: bool,
    pub(crate) mac_quick_enabled: bool,
    pub(crate) mac_quick_key: String,
    pub(crate) mac_quick_files: bool,
    pub(crate) mac_quick_folders: bool,
    pub(crate) mac_quick_volumes: bool,
    pub(crate) mac_clipboard_enabled: bool,
    pub(crate) mac_clipboard_limit: u32,
    pub(crate) mac_quick_glass_style: u8,
    pub(crate) mac_quick_tiles: bool,
    pub(crate) mac_quick_compact_empty: bool,
    pub(crate) mac_quick_previews: bool,
    pub(crate) mac_win_e_enabled: bool,
    pub(crate) mac_window_switcher: WindowSwitcherMode,
    pub(crate) mac_window_previews: bool,
    pub(crate) mac_shared: bool,
    pub(crate) mac_external: bool,
    pub(crate) search_skipped_drives: Vec<PathBuf>,
    pub(crate) search_excluded: Vec<PathBuf>,
    pub(crate) search_defaults_added_back: Vec<String>,
    pub(crate) net_places_removed: Vec<PathBuf>,
    pub(crate) remote_places: Vec<RemotePlace>,
    pub(crate) insecure_http: Vec<String>,
    pub(crate) dav_redirects: std::collections::BTreeMap<String, Vec<String>>,
    pub(crate) place_names: crate::place_names::Names,
    pub(crate) favorite_names: crate::place_names::Names,
    pub(crate) favorite_icons: std::collections::BTreeMap<String, PathBuf>,
    pub(crate) theme: ThemeMode,
    pub(crate) dark_shade: DarkShade,
    pub(crate) file_icons: FileIcons,
    pub(crate) sidebar_collapsed: bool,
    pub(crate) sidebar_peek: bool,
    pub(crate) sidebar_peek_edge: bool,
    pub(crate) sidebar_follow: bool,
    pub(crate) collapsed_sections: Vec<SidebarSection>,
    pub(crate) hidden_sections: Vec<SidebarSection>,
    pub(crate) hidden_places: Vec<PathBuf>,
    pub(crate) place_order: Vec<PathBuf>,
    pub(crate) sidebar_order: Vec<String>,
    pub(crate) sidebar_foot: Option<Vec<String>>,
    pub(crate) pane_bar_order: Vec<String>,
    pub(crate) pane_bar_hidden: Vec<String>,
    pub(crate) nav_hidden: Vec<String>,
    pub(crate) nav_sidebar_top: Vec<String>,
    pub(crate) nav_pane_bar: Vec<String>,
    pub(crate) layout_tip_seen: bool,
    pub(crate) accent: Accent,
    pub(crate) tint: Tint,
    pub(crate) material: Material,
    pub(crate) font: String,
    pub(crate) font_weight: u16,
    pub(crate) text_size: Option<u32>,
    pub(crate) background_image: Option<PathBuf>,
    pub(crate) background_opacity: u8,
    pub(crate) ui_scale: u32,
    pub(crate) sidebar_width: f32,
    pub(crate) sidebar_split: f32,
    pub(crate) show_hidden: bool,
    pub(crate) start_location: StartLocation,
    pub(crate) start_folder: Option<PathBuf>,
    pub(crate) start_workspace: Option<String>,
    pub(crate) show_extensions: bool,
    pub(crate) show_thumbnails: bool,
    pub(crate) network_thumbnails: bool,
    pub(crate) status_marks: bool,
    pub(crate) tags: Vec<arke_core::tags::Tag>,
    pub(crate) tags_on: bool,
    pub(crate) tag_names: bool,
    pub(crate) sort_by: SortColumn,
    pub(crate) sort_descending: bool,
    pub(crate) folders: FolderOrder,
    pub(crate) default_view: ViewMode,
    pub(crate) default_icon_size: IconSize,
    pub(crate) remember_folder_views: bool,
    pub(crate) keep_running: bool,
    pub(crate) open_folders_in_arke: bool,
    pub(crate) win_e_opens_arke: bool,
    pub(crate) single_window: bool,
    pub(crate) nav_scope: NavScope,
    pub(crate) swipe_nav: bool,
    pub(crate) fast_recycle: bool,
    pub(crate) fast_copy: bool,
    pub(crate) language: Language,
    pub(crate) drag_default: crate::explorer::drop_policy::DragDefault,
    pub(crate) confirm_recycle: bool,
    pub(crate) warn_extension_change: bool,
    pub(crate) queue_same_drive: bool,
    pub(crate) verify_copies: bool,
    pub(crate) external_copy: String,
    pub(crate) double_click_up: bool,
    pub(crate) folder_sizes: bool,
    pub(crate) hide_dotfiles: bool,
    pub(crate) show_protected: bool,
    pub(crate) single_click: bool,
    pub(crate) point_to_select: bool,
    pub(crate) archives_as_folders: bool,
    pub(crate) show_checkboxes: bool,
    pub(crate) status_chip: bool,
    pub(crate) group_rows: bool,
    pub(crate) group_by: Option<SortColumn>,
    pub(crate) group_folders_own: bool,
    pub(crate) details_tree: bool,
    pub(crate) full_dates: bool,
    pub(crate) show_modified: bool,
    pub(crate) show_created: bool,
    pub(crate) column_widths: ColumnWidths,
    pub(crate) preview_width: Option<u16>,
    pub(crate) preview_room: Option<u16>,
    pub(crate) preview_split: Option<u16>,
    pub(crate) preview_info_hidden: bool,
    pub(crate) look_width: Option<u16>,
    pub(crate) look_height: Option<u16>,
    pub(crate) video_volume: u8,
    pub(crate) video_muted: bool,
    pub(crate) column_view_widths: ColumnViewWidths,
    pub(crate) show_type: bool,
    pub(crate) show_size: bool,
    pub(crate) show_extension: bool,
    pub(crate) show_attributes: bool,
    pub(crate) show_link_target: bool,
    pub(crate) show_dimensions: bool,
    pub(crate) show_length: bool,
    pub(crate) show_bitrate: bool,
    pub(crate) column_order: Vec<String>,
    pub(crate) decimal_sizes: bool,
    pub(crate) kb_sizes: bool,
    pub(crate) tray_icon: bool,
    pub(crate) menu_hidden: Vec<String>,
    pub(crate) menu_order: Vec<String>,
    pub(crate) menu_layout: Vec<String>,
    pub(crate) menu_pinned: Vec<String>,
    pub(crate) commands: Vec<crate::custom_commands::CustomCommand>,
    pub(crate) menu_pin_owners: std::collections::BTreeMap<String, String>,
    pub(crate) menu_pin_verbs: std::collections::BTreeMap<String, String>,
    pub(crate) menu_pin_types: std::collections::BTreeMap<String, Vec<String>>,
    pub(crate) menu_pin_seen: std::collections::BTreeMap<String, Vec<String>>,
    pub(crate) pin_hint_seen: bool,
    pub(crate) expand_more_options: bool,
    pub(crate) copy_path_style: CopyPathStyle,
    pub(crate) more_options_rows: std::collections::BTreeMap<String, u32>,
    pub(crate) mft_list: std::collections::BTreeMap<String, TableTime>,
    pub(crate) shortcuts: std::collections::BTreeMap<String, Vec<String>>,
    pub(crate) recent_commands: Vec<String>,
    pub(crate) update_channel_choice: Option<crate::build_info::Channel>,
    pub(crate) update_auto: bool,
    pub(crate) update_checked: Option<u64>,
    pub(crate) update_dismissed: Option<String>,
    pub(crate) update_route: String,
    pub(crate) redirection_guard_by_policy: bool,
    pub(crate) taskbar_pins_id: Option<String>,
    pub(crate) whats_new_auto: bool,
    pub(crate) whats_new_seen: Option<String>,
    pub(crate) whats_new_previewed: Option<String>,
    pub(crate) open_with_extra: Vec<PathBuf>,
    pub(crate) autostart: bool,
    pub(crate) start_menu: bool,
    pub(crate) start_menu_offered: bool,
    pub(crate) onboarding_done: bool,
    pub(crate) onboarding_offered: bool,
    #[serde(flatten)]
    pub(crate) other: serde_json::Map<String, serde_json::Value>,
    #[serde(skip)]
    pub(crate) kept: std::collections::BTreeMap<String, Vec<(usize, serde_json::Value)>>,
}

impl Default for Settings {
    #[expect(clippy::too_many_lines, reason = "one line per setting")]
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            pinned: Vec::new(),
            favorites: None,
            quick_access_seen: None,
            recycle_pinned: !cfg!(target_os = "macos"),
            tab_layout: TabLayout::default(),
            tab_strip_place: TabStripPlace::default(),
            one_tab_per_folder: true,
            double_click_closes_tab: false,
            new_tab: NewTabAction::default(),
            new_tab_folder: None,
            last_tab: LastTabAction::default(),
            density: Density::default(),
            preview_pane: false,
            external_preview: String::new(),
            external_preview_switch: String::new(),
            search_default: crate::explorer::scope::Scope::default(),
            global_search: false,
            search_network: Vec::new(),
            search_network_auto: true,
            search_network_excluded: Vec::new(),
            mac_search_folders: Vec::new(),
            mac_volume_ids: Default::default(),
            mac_folder_bookmarks: Default::default(),
            mac_user_files: false,
            mac_sort_migrated: false,
            mac_quick_enabled: false,
            mac_quick_key: "⌃⌥Space".into(),
            mac_quick_files: true,
            mac_quick_folders: true,
            mac_quick_volumes: true,
            mac_clipboard_enabled: false,
            mac_clipboard_limit: 200,
            mac_quick_glass_style: 0,
            mac_quick_tiles: false,
            mac_quick_compact_empty: true,
            mac_quick_previews: true,
            mac_win_e_enabled: false,
            mac_window_switcher: WindowSwitcherMode::Off,
            mac_window_previews: true,
            mac_shared: true,
            mac_external: true,
            search_skipped_drives: Vec::new(),
            search_excluded: Vec::new(),
            search_defaults_added_back: Vec::new(),
            search_skip_build_dirs: false,
            search_history: true,
            remember_folders: true,
            remember_commands: true,
            home_recent_files: true,
            home_hidden: Vec::new(),
            home_folded: Vec::new(),
            net_places_removed: Vec::new(),
            remote_places: Vec::new(),
            insecure_http: Vec::new(),
            dav_redirects: std::collections::BTreeMap::new(),
            place_names: crate::place_names::Names::new(),
            favorite_names: crate::place_names::Names::new(),
            favorite_icons: std::collections::BTreeMap::new(),
            favorite_files: Vec::new(),
            favorite_groups: Vec::new(),
            theme: ThemeMode::default(),
            accent: Accent::default(),
            tint: Tint::default(),
            material: Material::default(),
            dark_shade: DarkShade::default(),
            file_icons: FileIcons::default(),
            sidebar_collapsed: false,
            sidebar_peek: false,
            sidebar_peek_edge: false,
            sidebar_follow: false,
            collapsed_sections: Vec::new(),
            hidden_sections: Vec::new(),
            hidden_places: Vec::new(),
            place_order: Vec::new(),
            sidebar_order: Vec::new(),
            sidebar_foot: None,
            pane_bar_order: Vec::new(),
            pane_bar_hidden: Vec::new(),
            nav_hidden: Vec::new(),
            nav_sidebar_top: Vec::new(),
            nav_pane_bar: Vec::new(),
            layout_tip_seen: false,
            font: String::new(),
            font_weight: 400,
            text_size: None,
            background_image: None,
            background_opacity: 20,
            ui_scale: 100,
            sidebar_width: 0.,
            sidebar_split: 0.,
            show_hidden: false,
            start_location: StartLocation::default(),
            start_folder: None,
            start_workspace: None,
            show_extensions: true,
            show_thumbnails: true,
            network_thumbnails: true,
            status_marks: true,
            tags: Vec::new(),
            tags_on: true,
            tag_names: false,
            sort_by: SortColumn::default(),
            sort_descending: false,
            folders: FolderOrder::default(),
            default_view: ViewMode::default(),
            default_icon_size: IconSize::default(),
            remember_folder_views: true,
            keep_running: true,
            open_folders_in_arke: false,
            win_e_opens_arke: false,
            single_window: true,
            nav_scope: NavScope::AcrossTabs,
            swipe_nav: true,
            fast_recycle: true,
            fast_copy: true,
            language: Language::default(),
            drag_default: crate::explorer::drop_policy::DragDefault::Explorer,
            confirm_recycle: false,
            warn_extension_change: true,
            queue_same_drive: true,
            verify_copies: false,
            external_copy: String::new(),
            double_click_up: false,
            folder_sizes: true,
            hide_dotfiles: cfg!(unix),
            show_protected: false,
            single_click: false,
            point_to_select: true,
            archives_as_folders: false,
            full_dates: false,
            show_modified: Col::Modified.shown_by_default(),
            show_created: Col::Created.shown_by_default(),
            column_widths: ColumnWidths::default(),
            preview_width: None,
            preview_room: None,
            preview_split: None,
            preview_info_hidden: false,
            look_width: None,
            look_height: None,
            video_volume: 100,
            video_muted: false,
            column_view_widths: ColumnViewWidths::default(),
            show_type: Col::Type.shown_by_default(),
            show_size: Col::Size.shown_by_default(),
            show_extension: Col::Extension.shown_by_default(),
            show_attributes: Col::Attributes.shown_by_default(),
            show_link_target: Col::LinkTarget.shown_by_default(),
            show_dimensions: Col::Dimensions.shown_by_default(),
            show_length: Col::Length.shown_by_default(),
            show_bitrate: Col::Bitrate.shown_by_default(),
            column_order: Vec::new(),
            decimal_sizes: false,
            kb_sizes: false,
            tray_icon: true,
            menu_hidden: Vec::new(),
            menu_order: Vec::new(),
            menu_layout: Vec::new(),
            menu_pinned: Vec::new(),
            commands: Vec::new(),
            menu_pin_owners: std::collections::BTreeMap::new(),
            menu_pin_verbs: std::collections::BTreeMap::new(),
            menu_pin_types: std::collections::BTreeMap::new(),
            menu_pin_seen: std::collections::BTreeMap::new(),
            pin_hint_seen: false,
            expand_more_options: false,
            copy_path_style: CopyPathStyle::default(),
            more_options_rows: std::collections::BTreeMap::new(),
            mft_list: std::collections::BTreeMap::new(),
            shortcuts: std::collections::BTreeMap::new(),
            recent_commands: Vec::new(),
            update_channel_choice: None,
            update_auto: true,
            update_checked: None,
            update_dismissed: None,
            update_route: String::new(),
            redirection_guard_by_policy: false,
            taskbar_pins_id: None,
            whats_new_auto: true,
            whats_new_seen: None,
            whats_new_previewed: None,
            open_with_extra: Vec::new(),
            show_checkboxes: false,
            status_chip: true,
            group_rows: false,
            group_by: None,
            group_folders_own: false,
            details_tree: false,
            autostart: false,
            start_menu: false,
            start_menu_offered: false,
            onboarding_done: false,
            onboarding_offered: false,
            other: serde_json::Map::new(),
            kept: std::collections::BTreeMap::new(),
        }
    }
}

pub(crate) const NET_PLACES_MAX: usize = 6;
const NET_PLACES_REMOVED_MAX: usize = 100;

impl Settings {
    pub(crate) fn default_sort(&self) -> SortSpec {
        SortSpec::by(
            self.sort_by,
            !self.sort_descending,
            self.folders == FolderOrder::Mixed,
        )
        .with_always_first(self.folders == FolderOrder::AlwaysFirst)
    }

    pub(crate) fn default_grouping(&self) -> Grouping {
        Grouping {
            on: self.group_rows,
            by: self.group_rows.then_some(self.group_by).flatten(),
            folders_own: self.group_folders_own,
        }
    }

    pub(crate) fn unforget_share(&mut self, path: &Path) {
        if let Some(share) = arke_core::net::share_root(path) {
            self.net_places_removed
                .retain(|p| !arke_core::path::same(p, &share));
        }
    }

    pub(crate) fn forget_share(&mut self, share: &Path) {
        if !self
            .net_places_removed
            .iter()
            .any(|p| arke_core::path::same(p, share))
        {
            self.net_places_removed.push(share.to_path_buf());
            let extra = self
                .net_places_removed
                .len()
                .saturating_sub(NET_PLACES_REMOVED_MAX);
            self.net_places_removed.drain(..extra);
        }
        self.place_names.remove(&crate::place_names::key(share));
    }

    pub(crate) fn save_remote_place(&mut self, mut place: RemotePlace) {
        let saved = self.remote_places.iter().position(|p| p.url == place.url);
        let saved = saved.map(|ix| self.remote_places.remove(ix));
        place.keep_unknown_keys_of(saved.as_ref());
        self.remote_places.retain(|p| p.url != place.url);
        self.remote_places.insert(0, place);
    }

    pub(crate) fn web_page(&self, typed: &str, current: Option<&Path>) -> Option<String> {
        let typed = arke_core::path::unquote(typed);
        let page = arke_core::remote::web_address(typed)?;
        let same_server = |place: &Path| {
            arke_core::remote::RemoteUrl::from_path(place).is_some_and(|url| {
                url.scheme.is_dav() && url.host == page.host && url.port == page.port
            })
        };
        let known = current.is_some_and(same_server)
            || self.remote_places.iter().any(|p| same_server(&p.url));
        (!known).then(|| typed.to_owned())
    }

    pub(crate) fn forget_remote_place(&mut self, url: &Path) {
        self.remote_places.retain(|p| p.url != url);
        self.place_names.remove(&crate::place_names::key(url));
    }

    pub(crate) fn set_insecure_http(&mut self, origin: &str, allowed: bool) {
        self.insecure_http.retain(|o| o != origin);
        if allowed {
            self.insecure_http.push(origin.to_owned());
        }
    }

    pub(crate) fn set_dav_redirect(&mut self, origin: &str, server: &str, allowed: bool) {
        let servers = self.dav_redirects.entry(origin.to_owned()).or_default();
        servers.retain(|s| s != server);
        if allowed {
            servers.push(server.to_owned());
        }
        if servers.is_empty() {
            self.dav_redirects.remove(origin);
        }
    }

    pub(crate) fn known_pins(&self) -> KnownPins {
        KnownPins {
            owners: self.menu_pin_owners.clone(),
            verbs: self.menu_pin_verbs.clone(),
            types: self.menu_pin_types.clone(),
            seen: self.menu_pin_seen.clone(),
        }
    }

    pub(crate) fn set_known_pins(&mut self, known: KnownPins) {
        self.menu_pin_owners = known.owners;
        self.menu_pin_verbs = known.verbs;
        self.menu_pin_types = known.types;
        self.menu_pin_seen = known.seen;
    }

    pub(crate) fn forget_pin(&mut self, key: &str) {
        self.menu_pin_seen.remove(key);
        self.menu_pin_verbs.remove(key);
        if let Some(owner) = self.menu_pin_owners.remove(key)
            && !self.menu_pin_owners.values().any(|o| *o == owner)
        {
            self.menu_pin_types.remove(&owner);
        }
    }
}

pub(crate) struct SettingsStore {
    pub(crate) settings: Settings,
    pub(crate) state: SessionKeeper,
    pub(crate) loaded: bool,
    pub(crate) last_session_folder: Option<PathBuf>,
    pub(crate) first_run: bool,
    path: Option<PathBuf>,
    again: Option<flume::Sender<()>>,
    pub(crate) unsaved_note: bool,
    save_task: Option<Task<()>>,
    changes: u64,
    written: Arc<parking_lot::Mutex<Written>>,
    _quit: Option<Subscription>,
    _sleep: Option<Subscription>,
}

pub(crate) struct GlobalSettings(pub(crate) Entity<SettingsStore>);

impl Global for GlobalSettings {}

impl SettingsStore {
    pub(crate) fn init(path: Option<PathBuf>, cx: &mut App) -> Entity<Self> {
        let store = Self::unread(path.clone(), cx);
        #[cfg(test)]
        store.update(cx, |s, _| s.settings.pin_hint_seen = true);
        if let Some(path) = path {
            let reading = json_store::read_on_thread("settings-load", move |long| {
                read_files_at_start(&path, long)
            });
            let again = reading.again();
            store.update(cx, |store, _| store.again = Some(again));
            reading.follow(&store, true, Self::reading_went, cx);
        }
        store
    }

    fn reading_went(&mut self, step: Step<LoadedFiles>, cx: &mut Context<Self>) {
        match step {
            Step::Read(files) => self.merge_loaded(files, cx),
            Step::Unreadable => {
                self.unsaved_note = true;
                cx.notify();
            }
        }
    }

    pub(crate) fn read_again(&self) {
        if let Some(again) = &self.again {
            let _ = again.try_send(());
        }
    }

    fn unread(path: Option<PathBuf>, cx: &mut App) -> Entity<Self> {
        let state = SessionKeeper::new(path.as_deref().map(crate::session_state::path_beside));
        if path.is_some() {
            let keeper = state.clone();
            crate::crashlog::on_panic(move || keeper.save_after_panic());
        }
        let store = cx.new(|cx| Self {
            settings: Settings::default(),
            state,
            loaded: false,
            last_session_folder: None,
            first_run: false,
            _quit: path
                .is_some()
                .then(|| cx.on_app_quit(Self::save_before_quit)),
            _sleep: path
                .is_some()
                .then(|| cx.on_system_sleep(crate::session_state::save_soon)),
            path,
            again: None,
            unsaved_note: false,
            save_task: None,
            changes: 0,
            written: Arc::default(),
        });
        cx.set_global(GlobalSettings(store.clone()));
        store
    }

    #[cfg(test)]
    pub(crate) fn reading_slowly(path: PathBuf, cx: &mut App) -> Entity<Self> {
        Self::unread(Some(path), cx)
    }

    #[cfg(test)]
    pub(crate) fn finish_reading(&mut self, path: &Path, cx: &mut Context<Self>) {
        let mut files = read_files_at_start(path, true).unwrap();
        files.first_run = self.first_run;
        self.merge_loaded(files, cx);
    }

    pub(crate) fn global(cx: &mut App) -> Entity<Self> {
        match cx.try_global::<GlobalSettings>() {
            Some(g) => g.0.clone(),
            None => Self::init(None, cx),
        }
    }

    pub(crate) fn try_global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<GlobalSettings>().map(|g| g.0.clone())
    }

    fn merge_loaded(&mut self, files: LoadedFiles, cx: &mut Context<Self>) {
        let LoadedFiles {
            settings: mut loaded,
            first_run,
            uncopied,
            state,
        } = files;
        self.loaded = true;
        self.first_run = first_run;
        self.again = None;
        self.unsaved_note = false;
        self.written.lock().uncopied = uncopied;
        self.last_session_folder = state.state.recent.first().cloned();
        self.state.set_loaded(state, loaded.remember_folders);
        self.state
            .change_if(|st| st.tidy_shares(&loaded.net_places_removed));
        let file = loaded.clone();
        #[cfg(target_os = "macos")]
        if !loaded.mac_sort_migrated {
            if loaded.folders == FolderOrder::First {
                loaded.folders = FolderOrder::Mixed;
            }
            loaded.mac_sort_migrated = true;
        }
        loaded.redirection_guard_by_policy =
            crate::platform::sys::remembered_redirection_policy(loaded.redirection_guard_by_policy);
        let merged = loaded != file;
        self.settings = loaded;
        cx.notify();
        if merged {
            self.schedule_save(cx);
        }
    }

    pub(crate) const fn is_loaded(&self) -> bool {
        self.loaded
    }

    #[cfg(test)]
    pub(crate) fn mark_loaded(&mut self, cx: &mut Context<Self>) {
        self.loaded = true;
        self.state.mark_loaded();
        cx.notify();
    }

    pub(crate) fn update(&mut self, f: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        let before = self.settings.clone();
        f(&mut self.settings);
        if self.settings == before {
            return;
        }
        cx.notify();
        if self.loaded {
            self.schedule_save(cx);
        } else {
            self.read_again();
        }
    }

    pub(crate) fn remember_share(&mut self, path: &Path, cx: &mut Context<Self>) {
        let on = self.settings.remember_folders;
        let removed = &self.settings.net_places_removed;
        if self
            .state
            .change_if(|st| st.remember_share(path, on, removed))
        {
            cx.notify();
        }
    }

    pub(crate) fn forget_share(&mut self, share: &Path, cx: &mut Context<Self>) {
        if self.state.change_if(|st| st.forget_share(share)) {
            cx.notify();
        }
        self.update(|st| st.forget_share(share), cx);
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        self.changes += 1;
        let written = Arc::clone(&self.written);
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            let Ok((snapshot, change)) =
                this.read_with(cx, |store, _| (store.settings.clone(), store.changes))
            else {
                return;
            };
            let _ = std::thread::Builder::new()
                .name("settings-save".into())
                .spawn(move || save_change(&path, &snapshot, change, &written));
        });
        self.save_task = Some(task);
    }

    fn save_before_quit(&mut self, cx: &mut Context<Self>) -> impl Future<Output = ()> + use<> {
        let pending = self
            .path
            .clone()
            .filter(|_| self.loaded && self.save_task.take().is_some())
            .map(|path| (path, self.settings.clone(), self.changes));
        let written = Arc::clone(&self.written);
        let background = cx.background_executor().clone();
        let state = self.state.clone();
        async move {
            let session = background.spawn(async move { state.save_blocking() });
            if let Some((path, settings, change)) = pending {
                background
                    .spawn(async move { save_change(&path, &settings, change, &written) })
                    .await;
            }
            session.await;
        }
    }
}

impl Settings {
    pub(crate) fn is_collapsed(&self, section: SidebarSection) -> bool {
        self.collapsed_sections.contains(&section)
    }

    pub(crate) fn toggle_collapsed(&mut self, section: SidebarSection) {
        if let Some(ix) = self.collapsed_sections.iter().position(|s| *s == section) {
            self.collapsed_sections.remove(ix);
        } else {
            self.collapsed_sections.push(section);
        }
    }

    pub(crate) fn is_hidden(&self, section: SidebarSection) -> bool {
        if section == SidebarSection::RecycleBin {
            return !self.recycle_pinned;
        }
        if section == SidebarSection::Home {
            return !self.home_on();
        }
        self.hidden_sections.contains(&section)
    }

    pub(crate) fn folders_open_in_arke(&self) -> bool {
        self.open_folders_in_arke && self.keep_running
    }

    pub(crate) const fn open_folders(&mut self, on: bool) {
        self.open_folders_in_arke = on;
        self.keep_running |= on;
    }

    pub(crate) fn win_e_opens_arke_now(&self) -> bool {
        self.folders_open_in_arke() && self.win_e_opens_arke
    }

    pub(crate) fn start_path(
        &self,
        start: StartLocation,
        last: Option<&PathBuf>,
    ) -> Option<PathBuf> {
        match start {
            StartLocation::LastFolder => last.cloned(),
            StartLocation::Folder => self.start_folder.clone(),
            StartLocation::Home | StartLocation::HomePage | StartLocation::LastSession => None,
        }
    }

    pub(crate) fn home_on(&self) -> bool {
        !self.hidden_sections.contains(&SidebarSection::Home)
            && HomePart::ALL.iter().any(|&part| self.home_shows(part))
    }

    pub(crate) fn home_own_hidden(&self, part: HomePart) -> bool {
        match part {
            HomePart::Recent => !self.home_recent_files,
            HomePart::Favorites | HomePart::Drives | HomePart::Network => {
                self.home_hidden.iter().any(|k| k == part.key())
            }
        }
    }

    pub(crate) fn set_home_own_hidden(&mut self, part: HomePart, hidden: bool) {
        match part {
            HomePart::Recent => self.home_recent_files = !hidden,
            HomePart::Favorites | HomePart::Drives | HomePart::Network => {
                self.home_hidden.retain(|k| k != part.key());
                if hidden {
                    self.home_hidden.push(part.key().to_owned());
                }
            }
        }
    }

    pub(crate) const fn peek_at(&self) -> PeekAt {
        match (self.sidebar_peek, self.sidebar_peek_edge) {
            (false, _) => PeekAt::Off,
            (true, false) => PeekAt::Column,
            (true, true) => PeekAt::Edge,
        }
    }

    pub(crate) const fn set_peek_at(&mut self, at: PeekAt) {
        self.sidebar_peek = !matches!(at, PeekAt::Off);
        if self.sidebar_peek {
            self.sidebar_peek_edge = matches!(at, PeekAt::Edge);
        }
    }

    pub(crate) fn home_shows(&self, part: HomePart) -> bool {
        let sidebar = match part {
            HomePart::Favorites => Some(SidebarSection::Favorites),
            HomePart::Network => Some(SidebarSection::Network),
            HomePart::Drives | HomePart::Recent => None,
        };
        !self.home_own_hidden(part) && !sidebar.is_some_and(|s| self.is_hidden(s))
    }

    pub(crate) fn set_home_shows(&mut self, part: HomePart, shown: bool) {
        self.set_home_own_hidden(part, !shown);
        if shown {
            match part {
                HomePart::Favorites => self.set_hidden(SidebarSection::Favorites, false),
                HomePart::Network => self.set_hidden(SidebarSection::Network, false),
                HomePart::Drives | HomePart::Recent => {}
            }
        }
    }

    pub(crate) fn home_folded(&self, part: HomePart) -> bool {
        self.home_folded.iter().any(|k| k == part.key())
    }

    pub(crate) fn set_home_folded(&mut self, part: HomePart, folded: bool) {
        self.home_folded.retain(|k| k != part.key());
        if folded {
            self.home_folded.push(part.key().to_owned());
        }
    }

    pub(crate) fn is_place_hidden(&self, path: &Path) -> bool {
        #[cfg(target_os = "macos")]
        if (!self.mac_shared
            && (path == Path::new("/Users/Shared") || path == crate::paths::home().join("Public")))
            || (!self.mac_external && path.starts_with("/Volumes"))
        {
            return true;
        }
        self.hidden_places
            .iter()
            .any(|p| arke_core::path::same(p, path))
    }

    pub(crate) fn set_place_hidden(&mut self, path: &Path, hidden: bool) {
        self.hidden_places
            .retain(|p| !arke_core::path::same(p, path));
        if hidden {
            self.hidden_places.push(path.to_path_buf());
        }
    }

    pub(crate) fn set_hidden(&mut self, section: SidebarSection, hidden: bool) {
        if section == SidebarSection::RecycleBin {
            self.recycle_pinned = !hidden;
            return;
        }
        let at = self.hidden_sections.iter().position(|s| *s == section);
        match (hidden, at) {
            (true, None) => self.hidden_sections.push(section),
            (false, Some(ix)) => {
                self.hidden_sections.remove(ix);
            }
            _ => {}
        }
        if section == SidebarSection::Home && !hidden && !self.home_on() {
            for part in HomePart::ALL {
                self.set_home_own_hidden(part, false);
            }
        }
    }

    pub(crate) fn auto_covers(
        &self,
        path: &Path,
        drives: &[PathBuf],
        shares: &[PathBuf],
        unc: impl Fn(&Path) -> Option<PathBuf>,
    ) -> bool {
        self.search_network_auto
            && (drives.iter().chain(shares).any(|p| p == path))
            && !arke_core::net::is_webdav_location(path, unc)
    }

    pub(crate) fn searched_network(
        &self,
        drives: &[PathBuf],
        shares: &[PathBuf],
        unc: impl Fn(&Path) -> Option<PathBuf>,
    ) -> Vec<PathBuf> {
        let mut out = self.search_network.clone();
        for p in drives.iter().chain(shares) {
            if !out.contains(p) && self.auto_covers(p, drives, shares, &unc) {
                out.push(p.clone());
            }
        }
        out.retain(|p| !self.search_network_excluded.contains(p));
        out
    }

    pub(crate) fn update_channel(&self) -> crate::build_info::Channel {
        self.update_channel_choice
            .or_else(crate::build_info::built_channel)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::file::{parse_noting, parse_settings, save, switch, to_file};
    use super::migrate::MIGRATIONS;
    use super::*;

    #[derive(Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum Material010 {
        Mica,
        MicaAlt,
        Solid,
    }

    #[derive(Deserialize)]
    struct Look010 {
        material: Material010,
    }

    #[test]
    fn the_language_setting_keeps_its_names() {
        let json = |language: Language| serde_json::to_value(language).unwrap();
        assert_eq!(json(Language::System), "system");
        for (code, name) in [
            ("zh-TW", "zh_tw"),
            ("zh-CN", "zh_cn"),
            ("en", "en"),
            ("ja", "ja"),
            ("de", "de"),
            ("es", "es"),
            ("pt-BR", "pt_br"),
            ("ru", "ru"),
            ("fr", "fr"),
            ("ko", "ko"),
            ("th", "th"),
        ] {
            let language = Language::of(code).unwrap();
            assert_eq!(json(language), name, "{code}");
            assert_eq!(
                serde_json::from_value::<Language>(json(language)).unwrap(),
                language
            );
        }
        for lang in arke_lang::LANGS {
            let language = Language::Is(lang);
            let back = serde_json::from_value::<Language>(json(language)).unwrap();
            assert_eq!(back, language, "{}", lang.code);
        }
        assert!(serde_json::from_value::<Language>(serde_json::json!("klingon")).is_err());
    }

    #[test]
    fn searched_network_merges_auto_and_exclusions() {
        let p = PathBuf::from;
        let mut s = Settings {
            search_network: vec![p(r"\\nas\manual")],
            search_network_excluded: vec![p(r"\\nas\recent")],
            ..Settings::default()
        };
        let shares = [p(r"\\nas\recent"), p(r"\\nas\manual")];
        assert_eq!(
            s.searched_network(&[p(r"X:\"), p(r"Y:\")], &shares, |_| None),
            [p(r"\\nas\manual"), p(r"X:\"), p(r"Y:\")]
        );
        s.search_network_auto = false;
        assert_eq!(
            s.searched_network(&[p(r"X:\")], &shares, |_| None),
            [p(r"\\nas\manual")]
        );
    }

    #[test]
    fn auto_mode_skips_webdav_locations() {
        let p = PathBuf::from;
        let dav_drive = p(r"W:\");
        let unc = |path: &Path| {
            (path == Path::new(r"W:\")).then(|| p(r"\\corp.sharepoint.com@SSL\DavWWWRoot\docs"))
        };
        let s = Settings {
            search_network: vec![p(r"\\h@SSL\DavWWWRoot\mine")],
            ..Settings::default()
        };
        let shares = [p(r"\\nas\recent"), p(r"\\h@SSL\DavWWWRoot\recent")];
        let drives = [p(r"X:\"), dav_drive.clone()];
        assert_eq!(
            s.searched_network(&drives, &shares, unc),
            [p(r"\\h@SSL\DavWWWRoot\mine"), p(r"X:\"), p(r"\\nas\recent")]
        );
        assert!(!s.auto_covers(&dav_drive, &drives, &shares, unc));
        assert!(s.auto_covers(Path::new(r"X:\"), &drives, &shares, unc));
        assert!(!s.auto_covers(
            Path::new(r"\\h@SSL\DavWWWRoot\recent"),
            &drives,
            &shares,
            unc
        ));
    }

    #[test]
    fn settings_with_a_byte_order_mark_still_load() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(br#"{"global_search": true, "show_hidden": true}"#);
        let s = parse_settings(&bytes, Path::new("settings.json")).unwrap();
        assert!(s.global_search && s.show_hidden);
    }

    #[test]
    fn folder_order_is_read_and_reaches_the_sort_spec() {
        let path = Path::new("settings.json");
        let load = |json: &[u8]| parse_settings(json, path).unwrap();
        let before = load(br#"{"folders": "first"}"#);
        assert_eq!(before.folders, FolderOrder::First);
        let spec = before.default_sort();
        assert!(!spec.mixed && !spec.always_first);
        assert!(
            !SortSpec {
                ascending: false,
                ..spec
            }
            .folders_lead()
        );
        let always = load(br#"{"folders": "always_first"}"#);
        assert_eq!(always.folders, FolderOrder::AlwaysFirst);
        let spec = always.default_sort();
        assert!(!spec.mixed && spec.always_first);
        assert!(
            SortSpec {
                ascending: false,
                ..spec
            }
            .folders_lead()
        );
        let mixed = load(br#"{"folders": "mixed"}"#);
        assert!(mixed.default_sort().mixed);
        assert_eq!(
            load(b"{}").folders,
            if cfg!(target_os = "macos") {
                FolderOrder::Mixed
            } else {
                FolderOrder::First
            },
            "platform folder order"
        );
    }

    #[test]
    fn changed_shortcuts_survive_a_save() {
        let mut s = Settings::default();
        s.shortcuts
            .insert("go_up".to_owned(), vec!["ctrl-alt-u".to_owned()]);
        s.shortcuts.insert("refresh".to_owned(), Vec::new());
        s.recent_commands = vec!["refresh".to_owned()];
        let bytes = serde_json::to_vec(&s).unwrap();
        let back = parse_settings(&bytes, Path::new("settings.json")).unwrap();
        assert_eq!(back.shortcuts, s.shortcuts);
        assert_eq!(back.recent_commands, s.recent_commands);
        let old = parse_settings(br#"{"show_hidden": true}"#, Path::new("settings.json")).unwrap();
        assert!(old.shortcuts.is_empty() && old.recent_commands.is_empty());
    }

    #[test]
    fn a_cleared_shortcut_is_stored_as_an_empty_list() {
        let mut s = Settings::default();
        crate::commands::clear(&mut s.shortcuts, "refresh");
        assert_eq!(s.shortcuts.get("refresh"), Some(&Vec::new()));
        let bytes = serde_json::to_vec(&s).unwrap();
        let back = parse_settings(&bytes, Path::new("settings.json")).unwrap();
        assert_eq!(back.shortcuts, s.shortcuts);
        let refresh = crate::commands::find("refresh").unwrap();
        assert!(crate::commands::keys_of(refresh, &back.shortcuts).is_empty());
        crate::commands::clear(&mut s.shortcuts, "no_such_command");
        assert_eq!(s.shortcuts.len(), 1);
    }

    #[test]
    fn ownerless_pins_are_learned_again_once() {
        let path = Path::new("settings.json");
        let old = parse_settings(
            br#"{"menu_pin_owners": {"Tools / 01_one": "-", "Edit": "verb:Edit"}}"#,
            path,
        )
        .unwrap();
        assert_eq!(old.menu_pin_owners["Tools / 01_one"], "", "learned again");
        assert_eq!(old.menu_pin_owners["Edit"], "verb:Edit", "kept");
        let saved = serde_json::to_vec(&old).unwrap();
        let mut back = parse_settings(&saved, path).unwrap();
        back.menu_pin_owners
            .insert("Tools / 01_one".into(), "-".into());
        let again = parse_settings(&serde_json::to_vec(&back).unwrap(), path).unwrap();
        assert_eq!(again.menu_pin_owners["Tools / 01_one"], "-", "only once");
    }

    #[test]
    fn each_kind_of_history_has_its_own_switch() {
        let old = parse_settings(b"{}", Path::new("settings.json")).unwrap();
        assert!(old.remember_folders && old.remember_commands && old.home_recent_files);
        assert!(old.search_history);
        let mut s = Settings::default();
        let mut state = crate::session_state::SessionState::default();
        state.remember(Path::new(r"C:\a"), s.remember_folders);
        assert_eq!(state.recent, [PathBuf::from(r"C:\a")]);
        s.remember_folders = false;
        state.remember(Path::new(r"C:\b"), s.remember_folders);
        state.remember_share(
            Path::new(r"\\nas\share\x"),
            s.remember_folders,
            &s.net_places_removed,
        );
        assert_eq!(
            state.recent,
            [PathBuf::from(r"C:\a")],
            "nothing new while off"
        );
        assert!(state.net_places.is_empty());
        let off = parse_settings(
            br#"{"remember_folders": false, "home_recent_files": false}"#,
            Path::new("settings.json"),
        )
        .unwrap();
        assert!(!off.remember_folders && !off.home_recent_files && off.remember_commands);
    }

    #[test]
    fn copy_path_styles_write_paths_as_named() {
        assert_eq!(CopyPathStyle::Quoted.format(r"C:\a b\c"), r#""C:\a b\c""#);
        assert_eq!(CopyPathStyle::Plain.format(r"C:\a b\c"), r"C:\a b\c");
        assert_eq!(CopyPathStyle::Slash.format(r"C:\a b\c"), "C:/a b/c");
        let old = parse_settings(b"{}", Path::new("settings.json")).unwrap();
        assert_eq!(old.copy_path_style, CopyPathStyle::Quoted);
        let slash = parse_settings(
            br#"{"copy_path_style": "slash"}"#,
            Path::new("settings.json"),
        )
        .unwrap();
        assert_eq!(slash.copy_path_style, CopyPathStyle::Slash);
    }

    #[test]
    fn dark_shade_defaults_to_black() {
        let old = parse_settings(br#"{"theme": "dark"}"#, Path::new("settings.json")).unwrap();
        assert_eq!(old.dark_shade, DarkShade::Black);
        for (written, shade) in [("gray", DarkShade::Gray), ("pure", DarkShade::Pure)] {
            let file = format!(r#"{{"dark_shade": "{written}"}}"#);
            let read = parse_settings(file.as_bytes(), Path::new("settings.json")).unwrap();
            assert_eq!(read.dark_shade, shade);
        }
    }

    #[test]
    fn the_session_an_older_version_kept_is_no_part_of_the_settings() {
        let old = br#"{
            "show_hidden": true,
            "recent": ["C:\\a"],
            "net_places": ["\\\\nas\\docs"],
            "net_places_removed": ["\\\\nas\\old"],
            "session": {"tabs": [{"panes": ["C:\\a", "C:\\b"]}, {"panes": ["C:\\c"]}], "active": 1},
            "session_windows": [{"tabs": [{"panes": ["C:\\a"]}], "active": 0, "place": null}],
            "window": {"x": 10, "y": 20, "width": 900, "height": 700},
            "properties_window": {"x": 5, "y": 6, "width": 700},
            "future_switch": true
        }"#;
        let s = parse_settings(old, Path::new("settings.json")).unwrap();
        assert!(s.show_hidden);
        assert_eq!(
            s.net_places_removed,
            [PathBuf::from(r"\\nas\old")],
            "the shares removed stay a setting"
        );
        assert_eq!(
            s.other.keys().collect::<Vec<_>>(),
            ["future_switch"],
            "only the later version's key is kept"
        );
        let text = String::from_utf8(serde_json::to_vec(&s).unwrap()).unwrap();
        for key in crate::session_state::OLD_KEYS {
            assert!(!text.contains(&format!("\"{key}\"")), "{key} in {text}");
        }
    }

    #[test]
    fn a_start_moves_the_session_out_of_an_older_settings_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"show_hidden": true, "recent": ["C:\\a", "C:\\b"],
                "session_windows": [{"tabs": [{"panes": ["C:\\a"]}], "active": 0, "place": null}]}"#,
        )
        .unwrap();
        let files = read_files_at_start(&path, false).unwrap();
        let state = files.state;
        assert!(!files.first_run && files.settings.show_hidden);
        assert!(state.moved_out_of_settings);
        assert_eq!(
            state.state.recent,
            [PathBuf::from(r"C:\a"), PathBuf::from(r"C:\b")]
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("\"recent\"") && !text.contains("session_windows"),
            "{text}"
        );
        assert!(load(&path).unwrap().show_hidden, "the settings stay");
        let session = std::fs::read_to_string(crate::session_state::path_beside(&path)).unwrap();
        assert!(session.contains(r"C:\\b"), "{session}");
        let again = read_files_at_start(&path, false).unwrap().state;
        assert!(!again.moved_out_of_settings);
        assert_eq!(again.state, state.state);
    }

    #[test]
    fn the_old_tab_switch_carries_over_to_single_window() {
        let off = parse_settings(
            br#"{"open_external_in_tab": false}"#,
            Path::new("settings.json"),
        )
        .unwrap();
        assert!(!off.single_window);
        let default = parse_settings(b"{}", Path::new("settings.json")).unwrap();
        assert!(default.single_window);
        let json = serde_json::to_string(&off).unwrap();
        assert!(!json.contains("open_external_in_tab"), "{json}");
    }

    #[test]
    fn collapsed_this_pc_carries_over_to_the_sections() {
        let read = |json: &[u8]| parse_settings(json, Path::new("settings.json")).unwrap();
        let old = read(br#"{"this_pc_collapsed": true, "show_hidden": true}"#);
        assert_eq!(old.collapsed_sections, vec![SidebarSection::ThisPc]);
        assert!(old.show_hidden, "the rest of the file too");
        let json = serde_json::to_string(&old).unwrap();
        assert!(!json.contains("this_pc_collapsed"), "{json}");
        assert!(
            json.contains(r#""collapsed_sections":["this_pc"]"#),
            "{json}"
        );

        assert!(
            read(br#"{"this_pc_collapsed": false}"#)
                .collapsed_sections
                .is_empty()
        );
        let both = read(br#"{"this_pc_collapsed": true, "collapsed_sections": ["network"]}"#);
        assert_eq!(both.collapsed_sections, vec![SidebarSection::Network]);
        assert!(
            read(br#"{"collapsed_sections": ["tabs"]}"#)
                .collapsed_sections
                .is_empty()
        );
        let later = read(br#"{"collapsed_sections": ["network", "someday", "network"]}"#);
        assert_eq!(later.collapsed_sections, vec![SidebarSection::Network]);

        let mut s = Settings::default();
        s.toggle_collapsed(SidebarSection::Favorites);
        assert!(s.is_collapsed(SidebarSection::Favorites));
        assert!(!s.is_collapsed(SidebarSection::ThisPc));
        s.toggle_collapsed(SidebarSection::Favorites);
        assert!(s.collapsed_sections.is_empty());
    }

    #[test]
    fn the_arranged_regions_load_from_old_and_odd_files() {
        let read = |json: &[u8]| parse_settings(json, Path::new("settings.json")).unwrap();
        let old = read(br#"{"show_hidden": true, "hidden_sections": ["network"]}"#);
        assert!(old.show_hidden);
        assert!(old.sidebar_order.is_empty() && old.pane_bar_order.is_empty());
        assert!(old.pane_bar_hidden.is_empty() && old.nav_hidden.is_empty());
        assert_eq!(old.hidden_sections, vec![SidebarSection::Network]);

        let arranged = read(
            br#"{"sidebar_order": ["tabs", "home", "someday"], "pane_bar_order": ["delete"],
                "pane_bar_hidden": ["cut"], "nav_hidden": ["refresh"]}"#,
        );
        assert_eq!(arranged.sidebar_order, ["tabs", "home", "someday"]);
        assert_eq!(arranged.pane_bar_order, ["delete"]);
        assert_eq!(arranged.pane_bar_hidden, ["cut"]);
        assert_eq!(arranged.nav_hidden, ["refresh"]);
        let json = serde_json::to_string(&arranged).unwrap();
        assert!(json.contains(r#""pane_bar_hidden":["cut"]"#), "{json}");

        let odd = read(
            br#"{"show_hidden": true, "sidebar_order": "tabs", "pane_bar_hidden": ["cut", 3, null]}"#,
        );
        assert!(odd.show_hidden, "the rest of the file loads");
        assert!(odd.sidebar_order.is_empty());
        assert_eq!(odd.pane_bar_hidden, ["cut"]);
    }

    #[test]
    fn hidden_sections_are_kept() {
        let read = |json: &[u8]| parse_settings(json, Path::new("settings.json")).unwrap();
        assert!(Settings::default().hidden_sections.is_empty());
        let later =
            read(br#"{"hidden_sections": ["home", "someday", "this_pc", "home", "network"]}"#);
        assert_eq!(
            later.hidden_sections,
            vec![
                SidebarSection::Home,
                SidebarSection::ThisPc,
                SidebarSection::Network
            ]
        );
        let json = serde_json::to_string(&later).unwrap();
        assert!(
            json.contains(r#""hidden_sections":["home","this_pc","network"]"#),
            "{json}"
        );
        let shelf = read(br#"{"hidden_sections": ["shelf", "someday"]}"#);
        assert_eq!(shelf.hidden_sections, vec![SidebarSection::Shelf]);
        let json = serde_json::to_string(&shelf).unwrap();
        assert!(json.contains(r#""hidden_sections":["shelf"]"#), "{json}");

        let mut s = Settings::default();
        s.set_hidden(SidebarSection::Favorites, true);
        s.set_hidden(SidebarSection::Favorites, true);
        assert_eq!(s.hidden_sections, vec![SidebarSection::Favorites]);
        assert!(s.is_hidden(SidebarSection::Favorites));
        assert!(
            !s.is_collapsed(SidebarSection::Favorites),
            "hidden isn't collapsed"
        );
        s.set_hidden(SidebarSection::Favorites, false);
        assert!(s.hidden_sections.is_empty());
    }

    #[test]
    fn home_parts_hide_on_their_own() {
        let read = |json: &[u8]| parse_settings(json, Path::new("settings.json")).unwrap();
        let old = read(br#"{"home_recent_files": false}"#);
        assert!(old.home_hidden.is_empty());
        assert!(
            old.home_own_hidden(HomePart::Recent),
            "the old switch counts"
        );
        assert!(old.home_shows(HomePart::Drives));

        let later = read(br#"{"home_hidden": ["drives", "someday", 3, "network"]}"#);
        assert_eq!(later.home_hidden, ["drives", "someday", "network"]);
        assert!(!later.home_shows(HomePart::Drives));
        assert!(!later.home_shows(HomePart::Network));
        assert!(later.home_shows(HomePart::Favorites));
        let json = serde_json::to_string(&later).unwrap();
        assert!(
            json.contains(r#""home_hidden":["drives","someday","network"]"#),
            "{json}"
        );

        let mut s = Settings::default();
        for part in HomePart::ALL {
            assert!(s.home_shows(part), "{part:?} is shown by default");
        }
        s.set_home_shows(HomePart::Favorites, false);
        s.set_home_shows(HomePart::Favorites, false);
        assert_eq!(s.home_hidden, ["favorites"], "once");
        assert!(
            !s.is_hidden(SidebarSection::Favorites),
            "the sidebar keeps them"
        );
        s.set_home_shows(HomePart::Recent, false);
        assert!(!s.home_recent_files && s.home_hidden == ["favorites"]);
        s.set_home_shows(HomePart::Drives, false);
        s.set_home_shows(HomePart::Network, false);
        assert!(HomePart::ALL.iter().all(|&part| !s.home_shows(part)));
        s.set_home_shows(HomePart::Drives, true);
        assert!(s.home_shows(HomePart::Drives));

        let mut s = Settings::default();
        s.set_hidden(SidebarSection::Network, true);
        assert!(!s.home_shows(HomePart::Network));
        assert!(!s.home_own_hidden(HomePart::Network));
        s.set_home_shows(HomePart::Network, true);
        assert!(s.home_shows(HomePart::Network));
        assert!(!s.is_hidden(SidebarSection::Network));
    }

    #[test]
    fn home_is_off_when_hidden_or_empty() {
        let mut s = Settings::default();
        assert!(s.home_on() && !s.is_hidden(SidebarSection::Home));
        s.set_home_shows(HomePart::Drives, false);
        s.set_hidden(SidebarSection::Home, true);
        assert!(!s.home_on() && s.is_hidden(SidebarSection::Home));
        s.set_hidden(SidebarSection::Home, false);
        assert!(s.home_on());
        assert_eq!(s.home_hidden, ["drives"], "the parts are as they were");

        for part in HomePart::ALL {
            assert!(s.home_on(), "before {part:?}");
            s.set_home_shows(part, false);
        }
        assert!(!s.home_on() && s.is_hidden(SidebarSection::Home));
        s.set_hidden(SidebarSection::Home, false);
        assert!(HomePart::ALL.iter().all(|&part| s.home_shows(part)));

        s.set_hidden(SidebarSection::Network, true);
        for part in HomePart::ALL {
            s.set_home_shows(part, false);
        }
        s.set_hidden(SidebarSection::Home, false);
        assert!(s.home_on() && s.is_hidden(SidebarSection::Network));
    }

    #[test]
    fn both_tab_switches_in_one_file_still_read() {
        let both =
            br#"{"single_window": false, "open_external_in_tab": true, "show_hidden": true}"#;
        let s = parse_settings(both, Path::new("settings.json")).expect("read");
        assert!(!s.single_window);
        assert!(s.show_hidden, "the rest of the file too");
        let both = br#"{"open_external_in_tab": false, "single_window": true}"#;
        assert!(
            parse_settings(both, Path::new("settings.json"))
                .unwrap()
                .single_window
        );
    }

    #[test]
    fn an_older_write_never_replaces_a_newer_one() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let dir = tmp_dir.path().to_path_buf();
        let path = dir.join("settings.json");
        let written = parking_lot::Mutex::new(Written::default());
        let with_pin = |p: &str| Settings {
            pinned: vec![PathBuf::from(p)],
            ..Settings::default()
        };
        save_change(&path, &with_pin(r"C:\new"), 2, &written);
        save_change(&path, &with_pin(r"C:\old"), 1, &written);
        assert_eq!(load(&path).unwrap().pinned, [PathBuf::from(r"C:\new")]);
        save_change(&path, &with_pin(r"C:\again"), 2, &written);
        assert_eq!(load(&path).unwrap().pinned, [PathBuf::from(r"C:\new")]);
        save_change(&path, &with_pin(r"C:\newer"), 3, &written);
        assert_eq!(load(&path).unwrap().pinned, [PathBuf::from(r"C:\newer")]);
        assert_eq!(written.lock().change, 3);
    }

    #[test]
    fn a_file_that_cant_be_read_now_is_not_a_first_run() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let session = crate::session_state::path_beside(&path);
        std::fs::create_dir(&path).unwrap();
        assert!(read_files_at_start(&path, false).is_err());
        assert!(read_files_at_start(&path, true).is_err());
        assert!(!turn_off_takeover(&path));
        std::fs::remove_dir(&path).unwrap();

        std::fs::write(&path, br#"{"show_hidden": true}"#).unwrap();
        std::fs::create_dir(&session).unwrap();
        assert!(read_files_at_start(&path, false).is_err());
        let files = read_files_at_start(&path, true).unwrap();
        assert!(files.settings.show_hidden && !files.first_run);
        let in_folder = std::fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(in_folder, 2, "nothing copied, nothing written");
    }

    #[test]
    fn a_broken_file_is_copied_before_the_first_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let written = parking_lot::Mutex::new(Written {
            change: 0,
            uncopied: true,
        });
        std::fs::create_dir(&path).unwrap();
        save_change(&path, &Settings::default(), 1, &written);
        assert!(path.is_dir() && written.lock().change == 0);
        std::fs::remove_dir(&path).unwrap();
        std::fs::write(&path, b"{ broken").unwrap();
        save_change(&path, &Settings::default(), 1, &written);
        assert!(load(&path).is_some() && written.lock().change == 1);
        let copy = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|p| p.to_string_lossy().contains(".unreadable-"))
            .unwrap();
        assert_eq!(std::fs::read(copy).unwrap(), b"{ broken");
    }

    #[test]
    fn list_entries_that_cant_be_read_are_kept() {
        let file = serde_json::json!({
            "version": SETTINGS_VERSION,
            "pinned": ["D:\\a", {"path": "D:\\b", "color": "red"}, "D:\\c"],
            "favorites": [7, "D:\\tile"],
            "favorite_groups": ["Work"],
            "hidden_sections": ["shelf", "someday"],
            "menu_hidden": [3, "open"],
            "commands": [
                {"id": "1", "name": "One", "run": "a.exe {file}", "icon": "star"},
                {"id": "2", "name": "Two", "run": {"later": "b.exe"}},
            ],
        });
        let (mut settings, unread) =
            parse_noting(file.to_string().as_bytes(), Path::new("settings.json")).unwrap();
        assert!(unread.is_empty(), "{unread:?}");
        assert_eq!(
            settings.pinned,
            [PathBuf::from(r"D:\a"), PathBuf::from(r"D:\c")]
        );
        assert_eq!(settings.menu_hidden, ["open"]);
        assert_eq!(settings.commands.len(), 1);

        let lists = [
            "pinned",
            "favorites",
            "favorite_groups",
            "hidden_sections",
            "menu_hidden",
        ];
        let written = to_file(&settings).unwrap();
        for key in lists {
            assert_eq!(written[key], file[key], "{key}");
        }
        assert_eq!(written["commands"][0]["icon"], "star");
        assert_eq!(written["commands"][1], file["commands"][1]);
        let backup: serde_json::Value =
            serde_json::from_slice(&export_json(&settings).unwrap()).unwrap();
        assert_eq!(backup["pinned"], file["pinned"]);

        settings.pinned.clear();
        settings.favorites = None;
        let written = to_file(&settings).unwrap();
        assert_eq!(
            written["pinned"],
            serde_json::json!([{"path": "D:\\b", "color": "red"}])
        );
        assert!(written["favorites"].is_null());

        let odd = br#"{"pinned": "D:\\a", "commands": {}, "nav_hidden": 3, "show_hidden": true}"#;
        let (odd, unread) = parse_noting(odd, Path::new("settings.json")).unwrap();
        assert!(odd.show_hidden && odd.pinned.is_empty() && odd.commands.is_empty());
        assert_eq!(unread.len(), 3, "{unread:?}");
    }

    #[test]
    fn recycle_bin_respects_platform_defaults_and_overrides() {
        let old = parse_settings(br#"{"pinned": []}"#, Path::new("settings.json")).unwrap();
        assert_eq!(old.recycle_pinned, !cfg!(target_os = "macos"));
        assert!(
            parse_settings(br#"{"recycle_pinned": true}"#, Path::new("settings.json"))
                .unwrap()
                .recycle_pinned
        );
        let unpinned =
            parse_settings(br#"{"recycle_pinned": false}"#, Path::new("settings.json")).unwrap();
        assert!(!unpinned.recycle_pinned);
    }

    #[test]
    fn sidebar_follow_is_off_unless_the_file_says_otherwise() {
        assert!(!Settings::default().sidebar_follow);
        let read = |json: &[u8]| parse_settings(json, Path::new("settings.json")).unwrap();
        assert!(!read(b"{}").sidebar_follow, "no value stored");
        assert!(read(br#"{"sidebar_follow": true}"#).sidebar_follow);
        assert!(!read(br#"{"sidebar_follow": false}"#).sidebar_follow);
        let on = Settings {
            sidebar_follow: true,
            ..Settings::default()
        };
        let bytes = serde_json::to_vec(&on).unwrap();
        assert!(
            read(&bytes).sidebar_follow,
            "written, so stored from then on"
        );
    }

    #[test]
    fn export_and_import_round_trip() {
        let mine = Settings {
            density: Density::Compact,
            show_hidden: true,
            taskbar_pins_id: Some("mine".into()),
            ..Settings::default()
        };
        let bytes = export_json(&mine).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains(EXPORT_MARK));
        for key in crate::session_state::OLD_KEYS {
            assert!(!text.contains(&format!("\"{key}\"")), "{key} in {text}");
        }
        let back = parse_export(&bytes).unwrap();
        assert_eq!(back.density, Density::Compact);
        assert!(back.show_hidden);
        assert_eq!(back.taskbar_pins_id, None, "per machine");
        let old = br#"{"tab_layout": "top", "density": "compact", "recent": ["C:\\work"],
            "session_windows": [{"tabs": [{"panes": ["C:\\tab"]}], "active": 0, "place": null}]}"#;
        let old = parse_export(old).unwrap();
        assert!(old.other.is_empty(), "{:?}", old.other);

        let other = Settings {
            taskbar_pins_id: Some("other".into()),
            ..Settings::default()
        };
        let applied = other.imported(back);
        assert_eq!(applied.density, Density::Compact);
        assert_eq!(applied.taskbar_pins_id.as_deref(), Some("other"));

        assert!(matches!(
            parse_export(b"{\"name\": \"package\"}"),
            Err(BackupError::NotArke)
        ));
        assert!(matches!(
            parse_export(b"not json"),
            Err(BackupError::NotJson(_))
        ));
        assert!(matches!(parse_export(b"[1, 2]"), Err(BackupError::NotArke)));
    }

    #[test]
    fn an_import_offers_what_runs_programs() {
        let theirs = Settings {
            external_copy: "copy.exe {sources}".into(),
            external_preview: "look.exe {file}".into(),
            external_preview_switch: "Go|{file}".into(),
            open_with_extra: vec!["a.exe".into(), "b.exe".into()],
            kept: [("commands".to_owned(), vec![(0, 5.into())])].into(),
            ..Settings::default()
        };
        let mine = Settings {
            external_copy: "copy.exe {sources}".into(),
            open_with_extra: vec!["a.exe".into()],
            ..Settings::default()
        };
        let offered = mine.offered_by(&theirs);
        let expected = Programs {
            external_preview: Some(("look.exe {file}".into(), "Go|{file}".into())),
            open_with: vec!["b.exe".into()],
            ..Programs::default()
        };
        assert_eq!(offered, expected);
        let mut applied = mine.imported(theirs.clone());
        assert_eq!(applied, mine, "nothing of theirs is run");
        applied.take_programs(offered);
        assert_eq!(applied.offered_by(&theirs), Programs::default());
        assert_eq!(applied.before_import(mine.clone()), mine);
        assert_eq!(mine.offered_by(&Settings::default()), Programs::default());
    }

    #[test]
    fn pin_fills_tiles_then_the_list() {
        use crate::shell::{KnownFolder, Place, PlaceKind};
        let places = vec![
            Place {
                label: "User".into(),
                path: PathBuf::from(r"C:\home"),
                kind: PlaceKind::Folder(KnownFolder::Profile),
            },
            Place {
                label: "Desktop".into(),
                path: PathBuf::from(r"C:\home\Desktop"),
                kind: PlaceKind::Folder(KnownFolder::Desktop),
            },
        ];
        let p = |n: usize| PathBuf::from(format!(r"D:\p{n}"));
        let mut s = Settings::default();
        assert!(s.is_pinned(Path::new(r"C:\home\Desktop"), &places));
        assert!(!s.is_pinned(Path::new(r"C:\home"), &places));

        for n in 1..FAVORITES_MAX {
            s.pin(&p(n), &places);
        }
        assert_eq!(s.tiles(&places).len(), FAVORITES_MAX);
        assert!(s.pinned.is_empty());
        s.pin(&p(100), &places);
        s.pin(&p(100), &places);
        s.pin(&p(1), &places);
        assert_eq!(s.pinned, [p(100)]);
        assert_eq!(s.tiles(&places).len(), FAVORITES_MAX);
        assert!(s.is_pinned(&p(100), &places));

        assert!(!s.move_to_tiles(&p(100), &places));
        assert_eq!(s.pinned, [p(100)]);
        s.move_to_list(&p(3), &places);
        assert_eq!(s.pinned, [p(3), p(100)]);
        assert!(s.move_to_tiles(&p(100), &places));
        assert_eq!(s.pinned, [p(3)]);
        assert_eq!(s.tiles(&places).last(), Some(&p(100)));

        s.toggle_pin(&p(3), &places);
        s.toggle_pin(&p(100), &places);
        s.unpin(Path::new(r"C:\home\Desktop"), &places);
        assert!(s.pinned.is_empty());
        assert!(!s.is_pinned(&p(100), &places));
        assert!(!s.is_pinned(Path::new(r"C:\home\Desktop"), &places));
        assert_eq!(s.tiles(&places).len(), FAVORITES_MAX - 2);
    }

    #[test]
    fn favorites_can_all_be_shown_as_a_list() {
        let p = |n: usize| PathBuf::from(format!(r"D:\p{n}"));
        let mut s = Settings {
            favorites: Some(vec![p(1), p(2)]),
            pinned: vec![p(3)],
            ..Settings::default()
        };
        assert!(!s.favorites_in_list());
        s.set_favorites_in_list(true, &[]);
        assert_eq!(s.pinned, [p(1), p(2), p(3)]);
        assert_eq!(s.favorites, Some(Vec::new()));
        assert!(s.favorites_in_list());
        assert_eq!(s.pin(&p(4), &[]), PinPlace::AsList);
        assert_eq!(s.pinned, [p(1), p(2), p(3), p(4)]);
        s.set_favorites_in_list(false, &[]);
        assert_eq!(s.favorites, Some(vec![p(1), p(2), p(3), p(4)]));
        assert!(s.pinned.is_empty());
        assert!(!s.favorites_in_list());
        let s = Settings {
            pinned: vec![p(1)],
            ..Settings::default()
        };
        assert!(!s.favorites_in_list());
    }

    #[test]
    fn a_favorite_file_stays_in_the_list() {
        let p = |n: &str| PathBuf::from(format!(r"D:\{n}"));
        let mut s = Settings {
            favorites: Some(vec![p("a")]),
            ..Settings::default()
        };
        assert_eq!(s.pin_file(&p("notes.txt")), PinPlace::AsList);
        assert_eq!(s.pin_file(&p("notes.txt")), PinPlace::Already);
        assert_eq!(s.pinned, [p("notes.txt")]);
        assert!(s.is_favorite_file(&p("notes.txt")));
        assert!(!s.move_to_tiles(&p("notes.txt"), &[]));
        s.place_pin(&p("notes.txt"), PinSlot::Tile(0), &[]);
        assert_eq!(
            s.insert_pin(&p("notes.txt"), PinSlot::Tile(0), &[]),
            PinSlot::List(0)
        );
        assert_eq!(s.favorites, Some(vec![p("a")]));
        s.set_favorites_in_list(true, &[]);
        s.set_favorites_in_list(false, &[]);
        assert_eq!(s.favorites, Some(vec![p("a")]));
        assert_eq!(s.pinned, [p("notes.txt")]);
        let removed = s.take_favorite(&p("notes.txt"), &[]).unwrap();
        assert!(s.pinned.is_empty() && s.favorite_files.is_empty());
        s.put_back_favorite(&removed, &[]);
        assert_eq!(s.pinned, [p("notes.txt")]);
        assert!(s.is_favorite_file(&p("notes.txt")), "still a file");
    }

    #[test]
    fn dragged_programs_go_in_the_list() {
        let p = |n: &str| PathBuf::from(format!(r"D:\{n}"));
        let mut s = Settings {
            favorites: Some(vec![p("a")]),
            pinned: vec![p("b"), p("c")],
            ..Settings::default()
        };
        let items = [(p("tool.exe"), false), (p("d"), true), (p("e.lnk"), false)];
        s.insert_pins(&items, PinSlot::List(1), &[]);
        assert_eq!(
            s.pinned,
            [p("b"), p("tool.exe"), p("d"), p("e.lnk"), p("c")]
        );
        assert_eq!(s.favorite_files, [p("tool.exe"), p("e.lnk")]);
        let items = [(p("x.exe"), false), (p("f"), true), (p("e.lnk"), false)];
        s.insert_pins(&items, PinSlot::Tile(0), &[]);
        assert_eq!(s.favorites, Some(vec![p("f"), p("a")]));
        assert_eq!(
            s.pinned,
            [
                p("b"),
                p("tool.exe"),
                p("d"),
                p("e.lnk"),
                p("c"),
                p("x.exe")
            ]
        );
        assert_eq!(s.favorite_files, [p("tool.exe"), p("e.lnk"), p("x.exe")]);
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn places_and_the_recycle_bin_hide_on_their_own() {
        let mut s = Settings::default();
        s.set_place_hidden(Path::new(r"D:\"), true);
        s.set_place_hidden(Path::new(r"d:\"), true);
        assert_eq!(s.hidden_places, [PathBuf::from(r"d:\")]);
        assert!(s.is_place_hidden(Path::new(r"D:\")));
        s.set_place_hidden(Path::new(r"D:\"), false);
        assert!(s.hidden_places.is_empty());
        s.set_hidden(SidebarSection::RecycleBin, true);
        assert!(!s.recycle_pinned && s.is_hidden(SidebarSection::RecycleBin));
        assert!(s.hidden_sections.is_empty(), "kept as its pin");
        s.set_hidden(SidebarSection::RecycleBin, false);
        assert!(s.recycle_pinned);
    }

    #[test]
    fn dragging_pins_reorders_and_moves_between_areas() {
        let p = |n: usize| PathBuf::from(format!(r"D:\p{n}"));
        let mut s = Settings {
            favorites: Some(vec![p(0), p(1), p(2)]),
            pinned: vec![p(10), p(11)],
            ..Settings::default()
        };
        s.place_pin(&p(0), PinSlot::Tile(2), &[]);
        assert_eq!(s.favorites, Some(vec![p(1), p(2), p(0)]));
        s.place_pin(&p(11), PinSlot::Tile(0), &[]);
        assert_eq!(s.favorites, Some(vec![p(11), p(1), p(2), p(0)]));
        assert_eq!(s.pinned, [p(10)]);
        s.place_pin(&p(1), PinSlot::List(usize::MAX), &[]);
        assert_eq!(s.favorites, Some(vec![p(11), p(2), p(0)]));
        assert_eq!(s.pinned, [p(10), p(1)]);
        s.place_pin(&p(1), PinSlot::List(0), &[]);
        assert_eq!(s.pinned, [p(1), p(10)]);
        s.place_pin(&p(99), PinSlot::Tile(0), &[]);
        assert!(!s.is_pinned(&p(99), &[]));

        let mut full = Settings {
            favorites: Some((0..FAVORITES_MAX).map(p).collect()),
            pinned: vec![p(50), p(51)],
            ..Settings::default()
        };
        full.place_pin(&p(51), PinSlot::Tile(3), &[]);
        let tiles = full.favorites.clone().unwrap();
        assert_eq!(tiles.len(), FAVORITES_MAX);
        assert_eq!(tiles[3], p(51));
        assert_eq!(full.pinned, [p(50), p(3)]);
    }

    #[test]
    fn inserting_pins_adds_or_moves_them_to_the_insertion_point() {
        let p = |n: usize| PathBuf::from(format!(r"D:\p{n}"));
        let mut s = Settings {
            favorites: Some(vec![p(0), p(1), p(2)]),
            pinned: vec![p(10)],
            ..Settings::default()
        };
        assert_eq!(s.insert_pin(&p(5), PinSlot::Tile(1), &[]), PinSlot::Tile(1));
        assert_eq!(s.favorites, Some(vec![p(0), p(5), p(1), p(2)]));
        assert_eq!(s.insert_pin(&p(0), PinSlot::Tile(3), &[]), PinSlot::Tile(2));
        assert_eq!(s.favorites, Some(vec![p(5), p(1), p(0), p(2)]));
        s.insert_pin(&p(10), PinSlot::Tile(0), &[]);
        assert_eq!(s.favorites, Some(vec![p(10), p(5), p(1), p(0), p(2)]));
        assert!(s.pinned.is_empty());
        s.insert_pin(&p(1), PinSlot::List(usize::MAX), &[]);
        assert_eq!(s.pinned, [p(1)]);

        let mut full = Settings {
            favorites: Some((0..FAVORITES_MAX).map(p).collect()),
            pinned: vec![p(50)],
            ..Settings::default()
        };
        full.insert_pin(&p(99), PinSlot::Tile(usize::MAX), &[]);
        let tiles = full.favorites.clone().unwrap();
        assert_eq!(tiles.len(), FAVORITES_MAX);
        assert_eq!(tiles.last(), Some(&p(99)));
        assert_eq!(full.pinned, [p(FAVORITES_MAX - 1), p(50)]);
    }

    #[test]
    fn acrylic_saves_so_0_10_can_read_the_file() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let path = tmp_dir.path().join("settings.json");
        let acrylic = Settings {
            material: Material::Acrylic,
            ..Settings::default()
        };
        save(&path, &acrylic).unwrap();
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(json["material"], "mica");
        assert_eq!(json["backdrop"], "acrylic");
        assert_eq!(load(&path).unwrap().material, Material::Acrylic);
        for material in [
            Material::Mica,
            Material::MicaAlt,
            Material::Acrylic,
            Material::Solid,
        ] {
            let saved = Settings {
                material,
                ..Settings::default()
            };
            save(&path, &saved).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            let old: Look010 = serde_json::from_slice(&bytes).unwrap();
            let read_as_expected = match material {
                Material::Mica | Material::Acrylic => matches!(old.material, Material010::Mica),
                Material::MicaAlt => matches!(old.material, Material010::MicaAlt),
                Material::Solid => matches!(old.material, Material010::Solid),
            };
            assert!(read_as_expected, "0.10 reads {material:?}");
            let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(
                json.get("backdrop").is_some(),
                material == Material::Acrylic,
                "backdrop only for Acrylic"
            );
            assert_eq!(load(&path).unwrap().material, material);
        }
        std::fs::write(&path, br#"{"material":"acrylic"}"#).unwrap();
        assert_eq!(load(&path).unwrap().material, Material::Acrylic);
        std::fs::write(&path, br#"{"material":"glass","tint":"accent"}"#).unwrap();
        let odd = load(&path).unwrap();
        assert_eq!(
            (odd.material, odd.tint),
            (Material::default(), Tint::Accent)
        );
        std::fs::write(&path, br#"{"material":"solid","backdrop":"vibrant"}"#).unwrap();
        assert_eq!(load(&path).unwrap().material, Material::Solid);
    }

    #[cfg(target_os = "macos")]
    fn read_at_start(path: &Path) -> (Settings, bool) {
        let files = read_files_at_start(path, false).unwrap();
        (files.settings, files.first_run)
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn mac_live_folder_access_survives_restart() {
        use crate::platform::macos::access;
        const RESTORE: &str = "ARKE_TEST_RESTORE_FOLDER_SETTINGS";
        if let Some(file) = std::env::var_os(RESTORE) {
            let (s, first) = read_at_start(Path::new(&file));
            assert!(!first && s.global_search);
            assert_eq!(s.mac_search_folders.len(), 1);
            let root = &s.mac_search_folders[0];
            assert!(access::restore(root, &s.mac_folder_bookmarks[root]));
            assert!(
                std::fs::read_dir(root)
                    .unwrap()
                    .any(|entry| { entry.unwrap().file_name() == "résumés" })
            );
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().canonicalize().unwrap().join("A folder");
        let child = parent.join("résumés");
        std::fs::create_dir_all(&child).unwrap();
        let path = tmp.path().join("settings.json");
        let mut s = Settings::default();
        access::include(
            &mut s,
            access::prepare(vec![child.clone(), parent.clone(), child]),
        );
        assert!(s.global_search);
        assert_eq!(s.mac_search_folders, vec![parent.clone()]);
        assert_eq!(s.mac_folder_bookmarks.len(), 1);
        save(&path, &s).unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "settings::tests::mac_live_folder_access_survives_restart",
            ])
            .env(RESTORE, &path)
            .output()
            .unwrap();
        assert!(
            child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
            "{child:?}"
        );
        let (restored, first) = read_at_start(&path);
        assert!(!first);
        let data = &restored.mac_folder_bookmarks[&parent];
        assert!(access::restore(&parent, data));
        assert!(!access::restore(&parent, "bad data"));
        let moved = parent.with_file_name("Moved");
        std::fs::rename(&parent, &moved).unwrap();
        assert!(!access::restore(&parent, data));
        assert!(access::restore(&moved, data));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_theme_survives_restart() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.json");
        let mut settings = Settings {
            theme: ThemeMode::Dark,
            ..Settings::default()
        };
        settings
            .mac_search_folders
            .push(PathBuf::from("/Users/test/My Documents"));
        settings.toggle_pin(Path::new("/Users/test/My Documents"), &[]);
        save(&path, &settings).unwrap();
        let (restored, first_run) = read_at_start(&path);
        assert!(!first_run);
        assert_eq!(restored.theme, ThemeMode::Dark);
        assert_eq!(restored.mac_search_folders, settings.mac_search_folders);
        assert_eq!(restored.pinned, settings.pinned);
    }
    #[test]
    fn restoring_explorer_flips_only_its_switch() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let path = tmp_dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"pinned":["D:\\x"],"open_folders_in_arke":true}"#,
        )
        .unwrap();
        assert!(turn_off_takeover(&path));
        let off = load(&path).unwrap();
        assert!(!off.open_folders_in_arke);
        assert_eq!(off.pinned, [PathBuf::from(r"D:\x")], "other settings stay");
        std::fs::write(
            &path,
            br#"{"recent":["C:\\kept"],"open_folders_in_arke":true}"#,
        )
        .unwrap();
        assert!(turn_off_takeover(&path));
        let session = crate::session_state::path_beside(&path);
        assert!(
            std::fs::read_to_string(&session)
                .unwrap()
                .contains(r"C:\\kept")
        );
        assert!(!std::fs::read_to_string(&path).unwrap().contains("kept"));
        std::fs::write(&path, b"{ broken").unwrap();
        assert!(
            !turn_off_takeover(&path),
            "an unreadable file is left alone"
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"{ broken");
    }

    #[test]
    fn round_trips_and_tolerates_missing_fields() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let dir = tmp_dir.path().to_path_buf();
        let path = dir.join("settings.json");
        let mut s = Settings::default();
        s.toggle_pin(Path::new(r"C:\a"), &[]);
        s.density = Density::Compact;
        save(&path, &s).unwrap();
        assert_eq!(load(&path), Some(s.clone()));
        std::fs::write(&path, br#"{"pinned":["D:\\x"]}"#).unwrap();
        let old = load(&path).unwrap();
        assert_eq!(old.pinned, [PathBuf::from(r"D:\x")]);
        assert_eq!(old.tab_layout, TabLayout::Vertical);
        assert!(
            old.show_extensions
                && old.show_thumbnails
                && old.keep_running
                && old.fast_recycle
                && old.fast_copy,
            "new switches default to on"
        );
        assert!(
            !old.open_folders_in_arke,
            "taking over Explorer is opt-in, never on by default"
        );
        std::fs::write(&path, br##"{"accent":"#0078D4","density":"compact"}"##).unwrap();
        let blue = load(&path).unwrap();
        assert_eq!(blue.accent, Accent::Color(0x0078d4));
        assert_eq!(blue.density, Density::Compact);
        std::fs::write(&path, br#"{"accent":"sparkly","density":"compact"}"#).unwrap();
        let odd = load(&path).unwrap();
        assert_eq!(odd.accent, Accent::Arke);
        assert_eq!(odd.density, Density::Compact);
        let windows = Settings {
            accent: Accent::Windows,
            ..Settings::default()
        };
        save(&path, &windows).unwrap();
        assert_eq!(load(&path).unwrap().accent, Accent::Windows);
        std::fs::write(&path, br#"{"tint":"accent","material":"mica_alt"}"#).unwrap();
        let look = load(&path).unwrap();
        assert_eq!(
            (look.tint, look.material),
            (Tint::Accent, Material::MicaAlt)
        );
        std::fs::write(&path, br##"{"tint":"#102030"}"##).unwrap();
        assert_eq!(load(&path).unwrap().tint, Tint::Color(0x10_2030));
        std::fs::write(&path, br#"{"tint":"paper"}"#).unwrap();
        assert_eq!(load(&path).unwrap().tint, Tint::Paper);
        save(
            &path,
            &Settings {
                tint: Tint::White,
                ..Settings::default()
            },
        )
        .unwrap();
        assert_eq!(load(&path).unwrap().tint, Tint::White);
        assert_eq!(Accent::parse_hex("#0af"), Some(0x00aaff));
        assert_eq!(Accent::parse_hex("0078d4"), Some(0x0078d4));
        assert_eq!(Accent::parse_hex("#0078d"), None);
        assert_eq!(Accent::parse_hex("zzzzzz"), None);
        std::fs::write(&path, br#"{"drag_default":"copy","density":"compact"}"#).unwrap();
        let copies = load(&path).unwrap();
        assert_eq!(
            copies.drag_default,
            crate::explorer::drop_policy::DragDefault::Copy
        );
        std::fs::write(&path, br#"{"drag_default":"ask","density":"compact"}"#).unwrap();
        let later = load(&path).unwrap();
        assert_eq!(
            later.drag_default,
            crate::explorer::drop_policy::DragDefault::Explorer
        );
        assert_eq!(later.density, Density::Compact);
        std::fs::write(&path, b"{not json").unwrap();
        assert_eq!(load(&path), None);
    }

    #[test]
    fn plain_http_allowances_are_per_origin_and_persist() {
        let mut s = Settings::default();
        assert!(s.insecure_http.is_empty(), "nothing is allowed by default");
        s.set_insecure_http("http://u@nas", true);
        s.set_insecure_http("http://u@nas", true);
        s.set_insecure_http("http://u@other", true);
        assert_eq!(s.insecure_http, ["http://u@nas", "http://u@other"]);
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.insecure_http, s.insecure_http);
        s.set_insecure_http("http://u@nas", false);
        assert_eq!(s.insecure_http, ["http://u@other"]);
    }

    #[test]
    fn redirect_allowances_are_per_location_and_persist() {
        let mut s = Settings::default();
        assert!(s.dav_redirects.is_empty(), "nothing is allowed by default");
        let cdn = "https://cdn.example.net:443";
        s.set_dav_redirect("https://u@nas:443", cdn, true);
        s.set_dav_redirect("https://u@nas:443", cdn, true);
        s.set_dav_redirect("https://u@other:443", cdn, true);
        assert_eq!(s.dav_redirects["https://u@nas:443"], [cdn]);
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.dav_redirects, s.dav_redirects);
        s.set_dav_redirect("https://u@nas:443", cdn, false);
        assert!(!s.dav_redirects.contains_key("https://u@nas:443"));
        assert_eq!(s.dav_redirects.len(), 1);
    }

    #[test]
    fn the_status_chip_is_on_unless_turned_off() {
        assert!(Settings::default().status_chip);
        let old: Settings = serde_json::from_str(r#"{"show_checkboxes": true}"#).unwrap();
        assert!(old.status_chip && old.show_checkboxes);
        let off = Settings {
            status_chip: false,
            ..Settings::default()
        };
        let back: Settings = serde_json::from_str(&serde_json::to_string(&off).unwrap()).unwrap();
        assert!(!back.status_chip);
    }

    #[test]
    fn saved_remote_places_replace_by_url_and_hold_no_password() {
        let mut s = Settings::default();
        let place = |url: &str, key: Option<&str>| RemotePlace {
            url: PathBuf::from(url),
            key_file: key.map(PathBuf::from),
            other: serde_json::Map::new(),
        };
        s.save_remote_place(place("sftp://a@nas", None));
        s.save_remote_place(place("https://dav.example.com/files", None));
        s.save_remote_place(place("sftp://a@nas", Some(r"C:\k\id_ed25519")));
        assert_eq!(s.remote_places.len(), 2, "same URL replaces");
        assert_eq!(
            s.remote_places[0],
            place("sftp://a@nas", Some(r"C:\k\id_ed25519"))
        );
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("remote_places") && !json.contains("password"));
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.remote_places, s.remote_places);
        s.forget_remote_place(Path::new("sftp://a@nas"));
        assert_eq!(
            s.remote_places,
            [place("https://dav.example.com/files", None)]
        );
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "UNC paths")]
    fn a_removed_share_is_kept_once() {
        let mut s = Settings::default();
        s.forget_share(Path::new(r"\\nas\docs"));
        s.forget_share(Path::new(r"\\NAS\Docs\"));
        assert_eq!(
            s.net_places_removed.len(),
            1,
            "removed once, whatever the spelling"
        );
        s.unforget_share(Path::new(r"\\nas\docs\sub"));
        assert!(s.net_places_removed.is_empty(), "typed in the path bar");
    }

    #[test]
    fn the_win_e_switch_is_read_without_loading_the_rest() {
        assert!(switch(
            br#"{"win_e_opens_arke":true,"pinned":[]}"#,
            "win_e_opens_arke"
        ));
        assert!(switch(
            b"\xEF\xBB\xBF{\"win_e_opens_arke\":true}",
            "win_e_opens_arke"
        ));
        assert!(!switch(
            br#"{"win_e_opens_arke":false}"#,
            "win_e_opens_arke"
        ));
        assert!(
            !switch(br#"{"open_folders_in_arke":true}"#, "win_e_opens_arke"),
            "off unless set"
        );
        assert!(!switch(b"{ broken", "win_e_opens_arke"));
    }

    #[test]
    fn the_redirection_guard_policy_is_off_by_default_and_per_machine() {
        let key = "redirection_guard_by_policy";
        assert!(!Settings::default().redirection_guard_by_policy);
        let old = parse_settings(br#"{"pinned":[]}"#, Path::new("settings.json")).unwrap();
        assert!(!old.redirection_guard_by_policy, "missing in older files");
        let on = Settings {
            redirection_guard_by_policy: true,
            ..Settings::default()
        };
        let json = serde_json::to_vec(&on).unwrap();
        assert!(switch(&json, key), "read early without loading the rest");
        assert!(!switch(br#"{"pinned":[]}"#, key));
        let back: Settings = serde_json::from_slice(&json).unwrap();
        assert!(back.redirection_guard_by_policy);
        let exported = export_json(&on).unwrap();
        assert!(!parse_export(&exported).unwrap().redirection_guard_by_policy);
        assert!(on.imported(Settings::default()).redirection_guard_by_policy);
        assert!(!Settings::default().imported(on).redirection_guard_by_policy);
    }

    #[test]
    fn uninstall_keeps_settings_but_turns_takeover_off() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let dir = tmp_dir.path().to_path_buf();
        let path = dir.join("settings.json");
        assert!(turn_off_takeover(&path), "no file, nothing to do");
        let settings = Settings {
            open_folders_in_arke: true,
            show_hidden: true,
            ..Settings::default()
        };
        save(&path, &settings).unwrap();
        assert!(turn_off_takeover(&path));
        let kept = load(&path).unwrap();
        assert!(!kept.open_folders_in_arke);
        assert!(kept.show_hidden, "other settings stay");
    }

    const FUTURE: &str = r##"{
        "version": 99,
        "material": "glass",
        "theme": "sepia",
        "update_channel_choice": "beta",
        "tint": {"gradient": ["#102030", "#405060"]},
        "density": "compact",
        "show_hidden": true,
        "accent": "#0078d4",
        "pinned": ["D:\\work"],
        "hidden_sections": ["shelf", "someday"],
        "column_widths": {"name": 300, "rating": 80},
        "future_switch": true,
        "future_look": {"glow": {"strength": 3, "colors": ["#fff", "#000"]}}
    }"##;

    fn future_keys() -> serde_json::Map<String, serde_json::Value> {
        object(serde_json::json!({
            "future_switch": true,
            "future_look": {"glow": {"strength": 3, "colors": ["#fff", "#000"]}}
        }))
    }

    fn name_width(width: u16) -> ColumnWidths {
        let mut widths = ColumnWidths::default();
        widths.set(Col::Name, Some(width));
        widths
    }

    fn object(value: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_later_versions_file_loads_and_keeps_what_this_version_does_not_know() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let path = tmp_dir.path().join("settings.json");
        std::fs::write(&path, FUTURE).unwrap();
        let loaded = load(&path).expect("a later version's file loads");
        let expected = Settings {
            version: 99,
            density: Density::Compact,
            show_hidden: true,
            accent: Accent::Color(0x0078d4),
            pinned: vec![PathBuf::from(r"D:\work")],
            hidden_sections: vec![SidebarSection::Shelf],
            column_widths: ColumnWidths {
                other: object(serde_json::json!({"rating": 80})),
                ..name_width(300)
            },
            other: future_keys(),
            kept: [("hidden_sections".to_owned(), vec![(1, "someday".into())])].into(),
            ..Settings::default()
        };
        assert_eq!(loaded, expected);

        save(&path, &loaded).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(saved["version"], 99, "a later version's number is kept");
        assert_eq!(saved["future_switch"], true);
        assert_eq!(saved["future_look"], future_keys()["future_look"]);
        assert_eq!(saved["column_widths"]["rating"], 80);
        assert_eq!(saved["show_hidden"], true);
        assert_eq!(saved["density"], "compact");
        assert_eq!(saved["material"], "mica");
        assert!(saved.get("backdrop").is_none());
        assert!(
            serde_json::from_slice::<Look010>(&bytes).is_ok(),
            "0.10 reads it"
        );
        assert_eq!(load(&path), Some(loaded), "and it reads back the same");
    }

    const FUTURE_NESTED: &str = r#"{
        "show_hidden": true,
        "remote_places": [{"url": "sftp://a@nas", "port_knock": [1, 2, 3]}],
        "column_widths": {"name": 300, "rating": 80},
        "column_view_widths": {"parent": 200, "preview": 400},
        "mft_list": {"C:\\": {"ms": 900, "done": true, "method": "usn"}}
    }"#;

    const FUTURE_NESTED_KEYS: [&str; 4] = [
        "/remote_places/0/port_knock",
        "/column_widths/rating",
        "/column_view_widths/preview",
        "/mft_list/C:\\/method",
    ];

    #[test]
    fn a_later_versions_keys_inside_nested_settings_are_kept() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let path = tmp_dir.path().join("settings.json");
        std::fs::write(&path, FUTURE_NESTED).unwrap();
        let mut loaded = load(&path).expect("a later version's file loads");
        let keys = |map: &serde_json::Map<String, serde_json::Value>| {
            map.keys().cloned().collect::<Vec<_>>()
        };
        assert_eq!(keys(&loaded.remote_places[0].other), ["port_knock"]);
        assert_eq!(keys(&loaded.column_widths.other), ["rating"]);
        assert_eq!(loaded.column_widths.get(Col::Name), Some(300));
        assert_eq!(keys(&loaded.column_view_widths.other), ["preview"]);
        assert_eq!(keys(&loaded.mft_list[r"C:\"].other), ["method"]);
        assert!(loaded.other.is_empty(), "none of them at the top level");

        loaded.show_hidden = false;
        save(&path, &loaded).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let future: serde_json::Value = serde_json::from_str(FUTURE_NESTED).unwrap();
        for pointer in FUTURE_NESTED_KEYS {
            assert!(saved.pointer(pointer).is_some(), "{pointer} is lost");
            assert_eq!(saved.pointer(pointer), future.pointer(pointer), "{pointer}");
        }
        assert_eq!(saved["show_hidden"], false);
        assert!(
            serde_json::from_slice::<Look010>(&bytes).is_ok(),
            "0.10 reads it"
        );
        assert_eq!(load(&path), Some(loaded), "and it reads back the same");
    }

    #[test]
    fn a_current_file_saves_byte_for_byte_as_it_was() {
        let settings = Settings {
            show_hidden: true,
            remote_places: vec![RemotePlace {
                url: PathBuf::from("sftp://a@nas"),
                key_file: Some(PathBuf::from(r"C:\k\id_ed25519")),
                other: serde_json::Map::new(),
            }],
            column_widths: name_width(300),
            column_view_widths: ColumnViewWidths {
                parent: Some(200),
                ..ColumnViewWidths::default()
            },
            mft_list: [(
                r"C:\".to_owned(),
                TableTime {
                    ms: 900,
                    done: true,
                    other: serde_json::Map::new(),
                },
            )]
            .into(),
            ..Settings::default()
        };
        let tmp_dir = tempfile::tempdir().unwrap();
        let path = tmp_dir.path().join("settings.json");
        save(&path, &settings).unwrap();
        let first = std::fs::read(&path).unwrap();

        let value: serde_json::Value = serde_json::from_slice(&first).unwrap();
        let keys = |pointer: &str| -> Vec<String> {
            let mut keys: Vec<String> = value
                .pointer(pointer)
                .and_then(serde_json::Value::as_object)
                .unwrap()
                .keys()
                .cloned()
                .collect();
            keys.sort();
            keys
        };
        assert_eq!(keys("/remote_places/0"), ["key_file", "url"]);
        assert_eq!(
            keys("/column_widths"),
            [
                "attributes",
                "bitrate",
                "created",
                "dimensions",
                "extension",
                "length",
                "link_target",
                "location",
                "modified",
                "name",
                "size",
                "type"
            ]
        );
        assert_eq!(keys("/column_view_widths"), ["current", "parent"]);
        assert_eq!(keys("/mft_list/C:\\"), ["done", "ms"]);

        let loaded = load(&path).unwrap();
        assert_eq!(loaded, settings);
        save(&path, &loaded).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), first, "byte for byte");
    }

    #[test]
    fn the_bitrate_column_is_read_and_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"show_length": true}"#).unwrap();
        let mut settings = load(&path).expect("an older file reads");
        assert!(!settings.show_bitrate);
        assert_eq!(settings.column_widths.get(Col::Bitrate), None);

        settings.show_bitrate = true;
        settings.sort_by = SortColumn::Bitrate;
        settings.column_widths.set(Col::Bitrate, Some(120));
        save(&path, &settings).unwrap();
        assert_eq!(load(&path).expect("what was written reads"), settings);
    }

    #[derive(Deserialize)]
    struct GroupSwitch {
        group_rows: bool,
    }

    #[test]
    fn an_old_group_switch_reads_as_the_default_grouping() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for on in [true, false] {
            std::fs::write(&path, format!(r#"{{"group_rows": {on}}}"#)).unwrap();
            let loaded = load(&path).expect("an older file reads");
            assert_eq!(loaded.group_rows, on);
            assert_eq!(loaded.group_by, None);
            assert!(!loaded.group_folders_own);
            assert_eq!(
                loaded.default_grouping(),
                Grouping {
                    on,
                    by: None,
                    folders_own: false
                }
            );
        }
        std::fs::write(&path, "{}").unwrap();
        assert!(!load(&path).unwrap().default_grouping().on);
    }

    #[test]
    fn the_default_grouping_is_readable_by_an_older_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let settings = Settings {
            group_rows: true,
            group_by: Some(SortColumn::Created),
            group_folders_own: true,
            ..Settings::default()
        };
        save(&path, &settings).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["group_rows"], true);
        assert_eq!(value["group_by"], "created");
        assert_eq!(value["group_folders_own"], true);
        assert!(
            serde_json::from_slice::<GroupSwitch>(&bytes)
                .unwrap()
                .group_rows,
            "an older version sees the switch on"
        );
        let loaded = load(&path).unwrap();
        assert_eq!(loaded, settings);
        assert_eq!(
            loaded.default_grouping(),
            Grouping {
                on: true,
                by: Some(SortColumn::Created),
                folders_own: true
            }
        );
        save(&path, &loaded).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "byte for byte");

        let off = Settings {
            group_rows: false,
            group_by: Some(SortColumn::Created),
            ..Settings::default()
        };
        save(&path, &off).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(
            !serde_json::from_slice::<GroupSwitch>(&bytes)
                .unwrap()
                .group_rows
        );
        assert!(!load(&path).unwrap().default_grouping().on);

        std::fs::write(
            &path,
            r#"{"group_rows": true, "group_by": "hologram", "show_hidden": true}"#,
        )
        .unwrap();
        let later = load(&path).expect("a later version's column doesn't fail the file");
        assert!(later.show_hidden);
        assert_eq!(
            later.default_grouping(),
            Grouping {
                on: true,
                by: None,
                folders_own: false
            }
        );
    }

    #[test]
    fn a_zip_s_column_widths_are_written_once_sized() {
        let mut widths = ColumnWidths::default();
        let written = |widths: &ColumnWidths| serde_json::to_value(widths).unwrap();
        for col in Col::OF_ZIP {
            assert!(written(&widths).get(col.key()).is_none());
            widths.set(col, Some(90));
            let value = written(&widths);
            assert_eq!(value[col.key()], 90);
            assert_eq!(
                serde_json::from_value::<ColumnWidths>(value).unwrap(),
                widths
            );
            widths.set(col, None);
            assert!(written(&widths).get(col.key()).is_none());
        }
    }

    #[test]
    fn handled_keys_are_not_kept_or_written_twice() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let path = tmp_dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{
                "material": "mica", "backdrop": "acrylic",
                "open_external_in_tab": false, "this_pc_collapsed": true,
                "use_teracopy": false, "space_quicklook": false,
                "arke_settings_export": 1, "future_switch": true
            }"#,
        )
        .unwrap();
        let mut s = load(&path).unwrap();
        assert_eq!(s.material, Material::Acrylic);
        assert!(!s.single_window);
        assert_eq!(s.collapsed_sections, vec![SidebarSection::ThisPc]);
        assert_eq!(
            s.other.keys().collect::<Vec<_>>(),
            ["future_switch"],
            "only the key nothing reads"
        );

        save(&path, &s).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("\"backdrop\"").count(), 1, "{text}");
        for old in HANDLED_KEYS.iter().filter(|k| **k != BACKDROP_KEY) {
            assert!(!text.contains(old), "{old} in {text}");
        }
        assert_eq!(load(&path).unwrap().material, Material::Acrylic);

        s.material = Material::Mica;
        save(&path, &s).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("backdrop"), "{text}");
        assert_eq!(
            load(&path).unwrap().material,
            Material::Mica,
            "not brought back"
        );
    }

    #[test]
    fn an_unreadable_file_is_copied_aside_before_anything_is_written() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let path = tmp_dir.path().join("settings.json");
        let copies = || -> Vec<PathBuf> {
            std::fs::read_dir(tmp_dir.path())
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|p| {
                    p.file_name().is_some_and(|n| {
                        n.to_string_lossy().starts_with("settings.json.unreadable-")
                    })
                })
                .collect()
        };
        let read_at_start = |path: &Path| {
            let files = read_files_at_start(path, false).unwrap();
            (files.settings, files.first_run)
        };
        let rest = Settings {
            pinned: vec![PathBuf::from(r"D:\x")],
            show_extensions: false,
            ..Settings::default()
        };
        let some = br#"{"version": 4, "show_hidden": "yes", "pinned": ["D:\\x"], "show_extensions": false}"#;
        let broken: [(&[u8], &Settings); 4] = [
            (b"{ broken", &Settings::default()),
            (b"[1, 2]", &Settings::default()),
            (b"null", &Settings::default()),
            (some, &rest),
        ];
        for (bytes, expected) in broken {
            std::fs::write(&path, bytes).unwrap();
            let (settings, first_run) = read_at_start(&path);
            assert!(!first_run, "a broken file is not a first run");
            assert_eq!(settings, *expected);
            let copies = copies();
            assert_eq!(copies.len(), 1, "one copy");
            assert_eq!(std::fs::read(&copies[0]).unwrap(), bytes);
            assert_eq!(
                std::fs::read(&path).unwrap(),
                bytes,
                "the file is left as it was"
            );
            save(&path, &settings).unwrap();
            assert_eq!(std::fs::read(&copies[0]).unwrap(), bytes);
            std::fs::remove_file(&copies[0]).unwrap();
        }

        std::fs::remove_file(&path).unwrap();
        let (settings, first_run) = read_at_start(&path);
        assert!(first_run, "no file: a first run");
        assert_eq!(settings, Settings::default());
        std::fs::write(&path, br#"{"show_hidden": true, "material": "glass"}"#).unwrap();
        let (settings, first_run) = read_at_start(&path);
        assert!(settings.show_hidden && !first_run);
        assert!(
            copies().is_empty(),
            "nothing copied for a missing or readable file"
        );
    }

    fn as_0_11_0_wrote(settings: &Settings) -> serde_json::Value {
        assert!(settings.other.is_empty());
        let mut value = serde_json::to_value(settings).unwrap();
        downgrade_material(&mut value);
        value.as_object_mut().unwrap().remove("version");
        serde_json::from_slice(&serde_json::to_vec_pretty(&value).unwrap()).unwrap()
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "UNC paths")]
    fn files_of_0_10_and_0_11_load_and_save_as_before() {
        let p = PathBuf::from;
        let v0_11 = Settings {
            material: Material::Acrylic,
            tint: Tint::Paper,
            accent: Accent::Color(0x0078d4),
            theme: ThemeMode::Dark,
            dark_shade: DarkShade::Gray,
            density: Density::Comfortable,
            tab_layout: TabLayout::Horizontal,
            new_tab: NewTabAction::Home,
            last_tab: LastTabAction::Home,
            hidden_sections: vec![SidebarSection::Shelf],
            collapsed_sections: vec![SidebarSection::ThisPc],
            search_default: crate::explorer::scope::Scope::Subfolders,
            status_chip: false,
            start_location: StartLocation::LastSession,
            sort_by: SortColumn::Modified,
            folders: FolderOrder::AlwaysFirst,
            default_view: ViewMode::Columns,
            nav_scope: NavScope::WithinTab,
            language: Language::of("ja").unwrap(),
            update_channel_choice: Some(crate::build_info::Channel::Rc),
            pinned: vec![p(r"D:\projects")],
            favorites: Some(vec![p(r"C:\Users\u\Desktop")]),
            net_places_removed: vec![p(r"\\nas\old")],
            column_widths: name_width(320),
            menu_pin_owners: [("Edit".to_owned(), "verb:Edit".to_owned())].into(),
            ..Settings::default()
        };
        let v0_10 = Settings {
            material: Material::MicaAlt,
            hidden_sections: vec![SidebarSection::Network],
            search_default: crate::explorer::scope::Scope::default(),
            status_chip: true,
            taskbar_pins_id: None,
            ..v0_11.clone()
        };
        let mut file_0_10 = as_0_11_0_wrote(&v0_10);
        for added in ["search_default", "status_chip", "taskbar_pins_id"] {
            file_0_10.as_object_mut().unwrap().remove(added);
        }
        let file_0_11 = as_0_11_0_wrote(&v0_11);
        assert_eq!(file_0_11["material"], "mica");
        assert_eq!(file_0_11["backdrop"], "acrylic");

        let tmp_dir = tempfile::tempdir().unwrap();
        let path = tmp_dir.path().join("settings.json");
        for (file, expected) in [(file_0_10, v0_10), (file_0_11, v0_11)] {
            std::fs::write(&path, serde_json::to_vec_pretty(&file).unwrap()).unwrap();
            let loaded = load(&path).unwrap();
            assert_eq!(loaded, expected);
            assert_eq!(loaded.version, SETTINGS_VERSION);
            save(&path, &loaded).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            assert!(
                serde_json::from_slice::<Look010>(&bytes).is_ok(),
                "0.10 reads it"
            );
            let mut saved: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let version = saved.as_object_mut().unwrap().remove("version");
            assert_eq!(version, Some(SETTINGS_VERSION.into()));
            assert_eq!(saved, as_0_11_0_wrote(&expected));
            assert_eq!(load(&path), Some(loaded));
        }
    }

    #[test]
    fn migrations_run_only_for_older_files() {
        let read = |json: &[u8]| parse_settings(json, Path::new("settings.json")).unwrap();
        let old = read(br#"{"open_external_in_tab": false, "menu_pin_owners": {"x": "-"}}"#);
        assert!(!old.single_window);
        assert_eq!(old.menu_pin_owners["x"], "");
        assert_eq!(old.version, SETTINGS_VERSION, "migrated to this version");
        let current = read(
            br#"{"version": 2, "open_external_in_tab": false, "menu_pin_owners": {"x": "-"}}"#,
        );
        assert!(current.single_window);
        assert_eq!(current.menu_pin_owners["x"], "-");
        assert!(current.other.is_empty(), "the old key is still dropped");
        assert_eq!(read(br#"{"version": 7}"#).version, 7);
        assert_eq!(
            Settings::default().version,
            SETTINGS_VERSION,
            "new settings"
        );
        assert_eq!(MIGRATIONS.len(), SETTINGS_VERSION as usize);
    }

    #[test]
    fn the_old_menu_order_becomes_the_layout() {
        let read = |json: &[u8]| parse_settings(json, Path::new("settings.json")).unwrap();
        let old = read(br#"{"version": 2, "menu_order": ["properties", "open"]}"#);
        assert_eq!(old.menu_order, ["properties", "open"]);
        assert_eq!(
            old.menu_layout,
            crate::menu_layout::from_old_order(&old.menu_order)
        );
        assert!(old.menu_layout.iter().any(|t| t == "properties"));
        assert!(
            read(br#"{"version": 2}"#).menu_layout.is_empty(),
            "the menus as built"
        );
        let new = read(br#"{"version": 3, "menu_order": ["properties"], "menu_layout": ["open"]}"#);
        assert_eq!(new.menu_layout, ["open"]);
        let old = read(br#"{"version": 2, "menu_hidden": ["archive"]}"#);
        assert_eq!(old.menu_hidden, ["archive", "extract"]);
        let new = read(br#"{"version": 3, "menu_hidden": ["archive"]}"#);
        assert_eq!(new.menu_hidden, ["archive"]);
    }

    #[test]
    fn network_thumbnails_are_switched_on_once() {
        let read =
            |json: &str| parse_settings(json.as_bytes(), Path::new("settings.json")).unwrap();
        assert!(Settings::default().network_thumbnails);
        for old in [
            r#"{"network_thumbnails": false}"#,
            r#"{"version": 1, "network_thumbnails": false}"#,
            r#"{"version": 2, "network_thumbnails": false}"#,
            r#"{"version": 3, "network_thumbnails": false}"#,
        ] {
            let loaded = read(old);
            assert!(loaded.network_thumbnails, "{old}");
            assert_eq!(loaded.version, SETTINGS_VERSION, "{old}");
        }
        assert!(
            !read(r#"{"version": 4, "network_thumbnails": false}"#).network_thumbnails,
            "turned off since: stays off"
        );
        assert!(
            !read(r#"{"version": 9, "network_thumbnails": false}"#).network_thumbnails,
            "a later version's file is read as it is"
        );

        let tmp_dir = tempfile::tempdir().unwrap();
        let path = tmp_dir.path().join("settings.json");
        std::fs::write(&path, br#"{"version": 2, "network_thumbnails": false}"#).unwrap();
        let mut settings = load(&path).unwrap();
        assert!(settings.network_thumbnails);
        settings.network_thumbnails = false;
        save(&path, &settings).unwrap();
        let again = load(&path).unwrap();
        assert!(!again.network_thumbnails);
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["network_thumbnails"], false);
        assert!(saved["version"].as_u64().unwrap() >= 4);
    }

    #[test]
    fn folders_still_open_in_arke_after_an_update() {
        let read =
            |json: &str| parse_settings(json.as_bytes(), Path::new("settings.json")).unwrap();
        let old = read(
            r#"{"version": 4, "recent": [], "open_folders_in_arke": true, "keep_running": false}"#,
        );
        assert!(old.keep_running && old.folders_open_in_arke());
        let since = read(r#"{"version": 4, "open_folders_in_arke": true, "keep_running": false}"#);
        assert!(!since.keep_running && since.open_folders_in_arke);
        let unused = read(r#"{"version": 4, "recent": [], "keep_running": false}"#);
        assert!(!unused.keep_running, "nothing needs it");
    }

    #[cfg(windows)]
    #[test]
    fn path_keyed_maps_are_keyed_again() {
        let read =
            |json: &str| parse_settings(json.as_bytes(), Path::new("settings.json")).unwrap();
        let old = read(
            r#"{
                "version": 1,
                "place_names": {
                    "z:": "Media",
                    "\\\\?\\z:": "Media (verbatim)",
                    "\\\\?\\c:\\users\\me\\nas": "Verbatim",
                    "\\\\?\\unc\\nas\\docs": "Docs (verbatim)",
                    "\\\\nas\\docs": "Docs",
                    "sftp://nas/Home": "Home"
                },
                "favorite_names": {"C:\\Work": "Work"},
                "pinned": ["D:", "C:\\Work"],
                "search_excluded": ["e:"]
            }"#,
        );
        assert_eq!(old.version, SETTINGS_VERSION);
        assert_eq!(old.place_name(Path::new(r"Z:\")), Some("Media"));
        assert_eq!(
            old.place_names["z:"], "Media",
            "a renamed drive keeps the key older versions look up"
        );
        assert!(!old.place_names.contains_key(r"z:\"));
        assert_eq!(
            old.place_name(Path::new(r"C:\Users\Me\NAS")),
            Some("Verbatim")
        );
        assert_eq!(
            old.place_name(Path::new(r"\\NAS\Docs\")),
            Some("Docs"),
            "the key a lookup found before wins"
        );
        assert_eq!(old.place_name(Path::new("sftp://nas/Home")), Some("Home"));
        assert_eq!(old.place_name(Path::new("sftp://nas/home")), None);
        assert_eq!(old.place_names.len(), 4);
        assert_eq!(old.favorite_name(Path::new(r"c:\work\")), Some("Work"));
        assert_eq!(
            old.pinned,
            [PathBuf::from(r"D:\"), PathBuf::from(r"C:\Work")]
        );
        assert_eq!(old.search_excluded, [PathBuf::from(r"e:\")]);

        let current = read(
            r#"{"version": 2, "place_names": {"z:": "Media", "Y:/": "Mixed"}, "pinned": ["D:"]}"#,
        );
        assert_eq!(
            current.place_names["z:"], "Media",
            "a version 2 file keeps a drive root under `z:`, the old key"
        );
        assert_eq!(current.place_name(Path::new(r"Z:\")), Some("Media"));
        assert_eq!(current.place_names["Y:/"], "Mixed", "not migrated again");
        assert_eq!(current.pinned, [PathBuf::from("D:")]);

        let mut renamed = Settings::default();
        renamed.rename_place(Path::new(r"X:\"), "Backup", "");
        assert_eq!(renamed.place_names["x:"], "Backup");
    }

    #[test]
    fn a_backup_of_a_later_versions_settings_keeps_its_unknown_keys() {
        let future = parse_settings(FUTURE.as_bytes(), Path::new("settings.json")).unwrap();
        let bytes = export_json(&future).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["future_switch"], true);
        assert_eq!(value["future_look"], future_keys()["future_look"]);
        assert_eq!(value["version"], 99);
        assert!(value.get(EXPORT_MARK).is_some());

        let back = parse_export(&bytes).unwrap();
        assert_eq!(back.other, future_keys(), "without the export marker");
        assert_eq!(back.version, 99);
        assert!(back.show_hidden && back.density == Density::Compact);
        let applied = Settings::default().imported(back);
        assert_eq!(applied.other, future_keys());
        assert_eq!(applied.version, 99);

        let acrylic = Settings {
            material: Material::Acrylic,
            ..Settings::default()
        };
        let back = parse_export(&export_json(&acrylic).unwrap()).unwrap();
        assert_eq!(back.material, Material::Acrylic);
        assert!(back.other.is_empty());
    }

    fn from<T: serde::de::DeserializeOwned>(json: serde_json::Value) -> T {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn a_rebuilt_session_keeps_the_saved_unknown_keys() {
        let saved: Session = from(serde_json::json!({
            "tabs": [
                {"panes": ["C:\\a"], "color": "red"},
                {"panes": ["C:\\b"], "group": 2},
            ],
            "active": 0,
            "workspace": {"name": "Work", "tabs": [0], "icon": "star"},
            "layout": "grid",
        }));
        let mut rebuilt: Session = from(serde_json::json!({
            "tabs": [
                {"panes": ["C:\\b"]},
                {"panes": ["C:\\c"]},
                {"panes": ["C:\\a"], "color": "blue"},
            ],
            "active": 1,
            "workspace": {"name": "Work", "tabs": [2]},
        }));
        rebuilt.keep_unknown_keys_of(&saved);
        assert_eq!(rebuilt.other["layout"], "grid");
        assert_eq!(rebuilt.tabs[0].other["group"], 2);
        assert!(rebuilt.tabs[1].other.is_empty());
        assert_eq!(rebuilt.tabs[2].other["color"], "blue");
        assert_eq!(rebuilt.workspace.unwrap().other["icon"], "star");
    }

    #[test]
    fn saved_keys_go_to_one_tab_each_and_not_to_another_workspace() {
        let saved: Session = from(serde_json::json!({
            "tabs": [{"panes": ["C:\\a"], "n": 1}, {"panes": ["C:\\a"], "n": 2}],
            "active": 0,
            "workspace": {"name": "Old", "tabs": [0], "icon": "star"},
        }));
        let mut rebuilt: Session = from(serde_json::json!({
            "tabs": [{"panes": ["C:\\a"]}, {"panes": ["C:\\a"]}, {"panes": ["C:\\a"]}],
            "active": 0,
            "workspace": {"name": "New", "tabs": [0]},
        }));
        rebuilt.keep_unknown_keys_of(&saved);
        assert_eq!(rebuilt.tabs[0].other["n"], 1);
        assert_eq!(rebuilt.tabs[1].other["n"], 2);
        assert!(rebuilt.tabs[2].other.is_empty());
        assert!(rebuilt.workspace.unwrap().other.is_empty());
    }

    #[test]
    fn open_windows_keep_the_keys_of_the_saved_window_they_share_a_tab_with() {
        let saved: Vec<SessionWindow> = from(serde_json::json!([
            {
                "tabs": [{"panes": ["C:\\a"]}], "active": 0, "monitor": "left",
                "place": {"x": 0.0, "y": 0.0, "width": 800.0, "height": 600.0, "snapped": true},
            },
            {
                "tabs": [{"panes": ["C:\\b"], "color": "red"}], "active": 0, "monitor": "right",
                "place": {"x": 900.0, "y": 0.0, "width": 800.0, "height": 600.0, "snapped": false},
            },
        ]));
        let mut open: Vec<SessionWindow> = from(serde_json::json!([
            {
                "tabs": [{"panes": ["C:\\c"]}, {"panes": ["C:\\b"]}], "active": 0,
                "place": {"x": 10.0, "y": 0.0, "width": 800.0, "height": 600.0},
            },
            {"tabs": [{"panes": ["C:\\d"]}], "active": 0},
        ]));
        SessionWindow::keep_unknown_keys_of(&mut open, &saved);
        assert_eq!(open[0].session.other["monitor"], "right");
        assert_eq!(open[0].session.tabs[1].other["color"], "red");
        let place = open[0].place.as_ref().unwrap();
        assert_eq!(
            (place.x, &place.other["snapped"]),
            (10.0, &serde_json::json!(false))
        );
        assert!(open[1].session.other.is_empty());
    }

    #[test]
    fn a_learned_table_time_keeps_the_saved_unknown_keys() {
        let mut times = std::collections::BTreeMap::from([(
            "C:\\".to_owned(),
            from::<TableTime>(serde_json::json!({"ms": 50, "done": false, "disk": "ssd"})),
        )]);
        let took: TableTime = from(serde_json::json!({"ms": 40, "done": true}));
        TableTime::learn(&mut times, "C:\\".to_owned(), took);
        assert_eq!(times["C:\\"].ms, 40);
        assert_eq!(times["C:\\"].other["disk"], "ssd");
    }

    #[test]
    fn a_remote_place_saved_again_keeps_its_unknown_keys() {
        let mut settings = Settings {
            remote_places: vec![
                from(serde_json::json!({"url": "sftp://me@a/", "label": "A"})),
                from(serde_json::json!({"url": "sftp://me@b/", "port_knock": [1, 2]})),
            ],
            ..Settings::default()
        };
        settings.save_remote_place(from(serde_json::json!({"url": "sftp://me@b/"})));
        let urls: Vec<_> = settings
            .remote_places
            .iter()
            .map(|p| p.url.clone())
            .collect();
        assert_eq!(
            urls,
            [PathBuf::from("sftp://me@b/"), PathBuf::from("sftp://me@a/")]
        );
        assert_eq!(
            settings.remote_places[0].other["port_knock"],
            serde_json::json!([1, 2])
        );
        assert_eq!(settings.remote_places[1].other["label"], "A");
    }
}
