//! Mac browsing support. Enumerate locations on Arke's places worker.
use crate::shell::{KnownFolder, Place, PlaceKind, ShellError};
use objc2_foundation::{
    NSFileManager, NSSearchPathDirectory as Dir, NSSearchPathDomainMask as Domain,
};
use std::path::{Path, PathBuf};
pub(crate) mod open;

pub(crate) mod access;
pub(crate) mod clipboard;
pub(crate) mod operations;
pub(crate) mod quicklook;
#[cfg(marke_intents)]
pub(crate) mod intents;
pub(crate) mod spotlight;
pub(crate) mod volumes;
pub(crate) mod trash;

pub(crate) fn places() -> Vec<Place> {
    let fm = NSFileManager::defaultManager();
    let home = super::paths::home();
    let mut places = vec![Place {
        label: home
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        path: home,
        kind: PlaceKind::Folder(KnownFolder::Profile),
    }];
    for (directory, known) in [
        (Dir::DesktopDirectory, KnownFolder::Desktop),
        (Dir::DownloadsDirectory, KnownFolder::Downloads),
        (Dir::DocumentDirectory, KnownFolder::Documents),
        (Dir::PicturesDirectory, KnownFolder::Pictures),
        (Dir::MoviesDirectory, KnownFolder::Videos),
        (Dir::MusicDirectory, KnownFolder::Music),
    ] {
        let urls = fm.URLsForDirectory_inDomains(directory, Domain::UserDomainMask);
        if let Some(name) = urls.firstObject().and_then(|url| url.path()) {
            places.push(Place {
                path: PathBuf::from(name.to_string()),
                label: fm.displayNameAtPath(&name).to_string(),
                kind: PlaceKind::Folder(known),
            });
        }
    }
    places.push(Place {
        label: "Shared".into(),
        path: PathBuf::from("/Users/Shared"),
        kind: PlaceKind::Folder(KnownFolder::Shared),
    });
    if let Some(path) = fm
        .URLsForDirectory_inDomains(Dir::SharedPublicDirectory, Domain::UserDomainMask)
        .firstObject()
        .and_then(|url| url.path())
    {
        places.push(Place {
            label: fm.displayNameAtPath(&path).to_string(),
            path: PathBuf::from(path.to_string()),
            kind: PlaceKind::Folder(KnownFolder::Shared),
        });
    }
    places.extend(volumes::snapshot().iter().map(volumes::Volume::place));
    places
}

pub(crate) fn open(path: &Path, select: bool) -> Result<(), ShellError> {
    open::dispatch(path, None, select, false)
}

pub(crate) fn expand(input: &str) -> String {
    if input == "~" || input.starts_with("~/") {
        format!("{}{}", super::paths::home().display(), &input[1..])
    } else {
        input.to_owned()
    }
}

gpui::actions!(macos, [QuitArke, SetupTour, FullDiskAccess, SpotlightOptions, QuickSearch, WindowSwitcher]);

pub(crate) fn menus(cx: &mut gpui::App) {
    use crate::{explorer, update_quiet, workspace};
    use gpui::{Menu, MenuItem};
    cx.on_action(|_: &QuitArke, cx| update_quiet::quit(update_quiet::QuitReason::User, cx));
    cx.on_action(|_: &FullDiskAccess, _| access::open_settings());
    #[cfg(marke_intents)]
    cx.on_action(|_: &SetupTour, cx| intents::setup_tour(cx));
    #[cfg(marke_intents)]
    cx.on_action(|_: &SpotlightOptions, _| intents::options());
    #[cfg(marke_intents)]
    cx.on_action(|_: &QuickSearch, cx| {
        let store = crate::settings::SettingsStore::global(cx);
        let s = &store.read(cx).settings;
        if s.mac_quick_enabled && s.global_search {
            intents::quick_search();
        } else {
            intents::setup_tour(cx);
        }
    });
    #[cfg(marke_intents)]
    cx.on_action(|_: &WindowSwitcher, _| intents::window_switcher());
    cx.set_menus([
        Menu::new("Marke").items([
            #[cfg(marke_intents)]
            MenuItem::action("Setup Tour…", SetupTour),
            #[cfg(marke_intents)]
            MenuItem::action("Quick Search", QuickSearch),
            #[cfg(marke_intents)]
            MenuItem::action("Window Switcher…", WindowSwitcher),
            MenuItem::action("Settings…", workspace::OpenSettings),
            #[cfg(marke_intents)]
            MenuItem::action("Spotlight…", SpotlightOptions),
            MenuItem::action("Full Disk Access…", FullDiskAccess),
            MenuItem::separator(),
            MenuItem::action("Quit Marke", QuitArke),
        ]),
        Menu::new("File").items([
            MenuItem::action("New Window", workspace::NewWindow),
            MenuItem::action("New Tab", workspace::OpenPalette),
            MenuItem::action("Close Tab", workspace::CloseTab),
            MenuItem::separator(),
            MenuItem::action("New Folder", explorer::ops::NewFolder),
            MenuItem::action("Rename", explorer::ops::RenameFile),
            MenuItem::action("Move to Trash", explorer::ops::DeleteFiles),
            MenuItem::action("Move Item Here", explorer::ops::MoveHere),
        ]),
        Menu::new("Go").items([
            MenuItem::action("Back", explorer::GoBack),
            MenuItem::action("Forward", explorer::GoForward),
            MenuItem::action("Enclosing Folder", explorer::GoUp),
            MenuItem::action("Go to Folder…", explorer::FocusPathBar),
            MenuItem::action("Refresh", explorer::Refresh),
        ]),
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expands_only_the_current_users_home() {
        assert_eq!(
            Path::new(&expand("~/a b")),
            crate::platform::paths::home().join("a b")
        );
        assert_eq!(expand("~other/test"), "~other/test");
        assert_eq!(expand("/tmp/~"), "/tmp/~");
    }
}
