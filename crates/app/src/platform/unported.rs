// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use std::path::{Path, PathBuf};
#[cfg(not(target_os = "linux"))]
use std::sync::Arc;
#[cfg(not(target_os = "linux"))]
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::platform::error::PlatformError;
use crate::platform::types::OpProgress;

#[cfg(not(target_os = "linux"))]
pub(crate) mod shell;
pub(crate) mod sys;

#[cfg(not(target_os = "linux"))]
pub(crate) use shell::SystemShell;

pub(crate) enum VirtualDrop {}

pub(crate) struct Extraction {
    pub(crate) top: Vec<PathBuf>,
    pub(crate) cancelled: bool,
    pub(crate) failed: Option<PlatformError>,
}

impl VirtualDrop {
    pub(crate) fn subject(&self) -> Option<(String, usize)> {
        match *self {}
    }

    pub(crate) fn extract(self, _stage: &Path, _progress: &OpProgress) -> Extraction {
        match self {}
    }

    pub(crate) fn goes_straight_in(&self, _dest: &Path) -> bool {
        match *self {}
    }

    pub(crate) fn extract_into(self, _dest: &Path, _progress: &OpProgress) -> Extraction {
        match self {}
    }

    pub(crate) fn feedback(&mut self) -> Option<Feedback> {
        match *self {}
    }
}

pub(crate) enum Feedback {}

impl Feedback {
    pub(crate) fn copied(self) {
        match self {}
    }
}

#[cfg(not(target_os = "linux"))]
#[derive(Clone, Debug)]
pub(crate) struct SharedTexture {
    pub(crate) id: u64,
    pub(crate) handles: Arc<[u64]>,
    pub(crate) current: Arc<AtomicUsize>,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

#[cfg(not(target_os = "linux"))]
impl SharedTexture {
    #[cfg(test)]
    pub(crate) fn current_index(&self) -> usize {
        self.current.load(Ordering::Acquire)
    }
}

#[cfg(not(target_os = "linux"))]
impl PartialEq for SharedTexture {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && Arc::ptr_eq(&self.current, &other.current)
            && self.handles == other.handles
            && (self.width, self.height) == (other.width, other.height)
    }
}

#[cfg(not(target_os = "linux"))]
impl Eq for SharedTexture {}

pub(crate) mod takeover {
    use std::path::PathBuf;

    use gpui::App;
    #[cfg(not(target_os = "linux"))]
    use gpui::Entity;

    use crate::platform::takeover::OpenRequest;
    #[cfg(not(target_os = "linux"))]
    use crate::settings::SettingsStore;

    pub(crate) enum Watcher {}

    impl Watcher {
        pub(crate) fn start(_tx: flume::Sender<OpenRequest>) -> Option<Self> {
            None
        }
    }

    pub(crate) enum KeyHook {}

    impl KeyHook {
        pub(crate) fn start(_tx: flume::Sender<()>) -> Option<Self> {
            None
        }
    }

    pub(crate) enum DirectLaunchWatch {}

    impl DirectLaunchWatch {
        pub(crate) fn start(_tx: flume::Sender<()>) -> Option<Self> {
            None
        }
    }

    pub(crate) fn key_skips_handler() -> bool {
        false
    }

    pub(crate) fn key_skips_handler_details() -> String {
        "no such key here".to_owned()
    }

    pub(crate) fn set_key_wanted(_wanted: bool) {}

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn forward_until_idle() {}

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn is_server_start_arg(_arg: &str) -> bool {
        false
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn serve() -> flume::Receiver<bool> {
        let (tx, rx) = flume::bounded(1);
        let _ = tx.send(false);
        rx
    }

    pub(crate) enum ShowInFolder {}

    impl ShowInFolder {
        pub(crate) fn wait(self) {
            match self {}
        }
    }

    pub(crate) fn catch_show_in_folder(
        _folder: PathBuf,
        _deliver: impl FnOnce(PathBuf, Vec<PathBuf>) + Send + 'static,
    ) -> Option<ShowInFolder> {
        None
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct AdminProgramsStatus {
        pub(crate) missing: bool,
        pub(crate) busy: bool,
    }

    impl AdminProgramsStatus {
        pub(crate) const fn shows_line(self, setting_on: bool) -> bool {
            setting_on && self.missing
        }
    }

    pub(crate) fn admin_programs_status(_cx: &App) -> AdminProgramsStatus {
        AdminProgramsStatus::default()
    }

    pub(crate) fn fix_admin_programs(_cx: &mut App) {}

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn describe_registration() -> Vec<String> {
        Vec::new()
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn follow_registration(
        _store: &Entity<SettingsStore>,
        _resident: bool,
        _cx: &mut App,
    ) {
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn restore_cli() -> bool {
        true
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn registration_allowed() -> bool {
        false
    }
}

pub(crate) mod tray {
    use crate::platform::tray::TrayCommand;

    pub(crate) fn install() -> Option<flume::Receiver<TrayCommand>> {
        None
    }

    pub(crate) fn set_visible(_visible: bool) -> bool {
        false
    }

    pub(crate) fn set_takeover(_on: bool) {}

    pub(crate) fn set_update(_version: Option<String>) {}

    pub(crate) fn remove() {}

    pub(crate) fn notify(_title: &str, _text: &str) {}
}

#[cfg(not(target_os = "linux"))]
pub(crate) mod http {
    use crate::platform::http::HttpError;

    fn unsupported() -> HttpError {
        HttpError::System("HTTP is not supported on this system yet".to_owned())
    }

    pub(crate) fn get_text(_url: &str, _headers: &[&str]) -> Result<String, HttpError> {
        Err(unsupported())
    }

    pub(crate) fn get_text_via(
        _url: &str,
        _headers: &[&str],
        _proxy: Option<&str>,
    ) -> Result<String, HttpError> {
        Err(unsupported())
    }

    pub(crate) fn get_resumed_via(
        _url: &str,
        _file: &mut std::fs::File,
        _progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
        _proxy: Option<&str>,
    ) -> Result<(), HttpError> {
        Err(unsupported())
    }
}
