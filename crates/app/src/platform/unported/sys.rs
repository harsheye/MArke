// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode};
#[cfg(not(target_os = "linux"))]
use std::sync::Arc;
#[cfg(not(target_os = "linux"))]
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use arke_core::journal::{Cursor, Journal, JournalCallback};
use arke_core::net::{NetProbe, Reach};
#[cfg(not(target_os = "linux"))]
use arke_remote::RemoteResult;
#[cfg(not(target_os = "linux"))]
use arke_remote::mtp::{Device, NoDevices, Object, Portable};

use super::VirtualDrop;
#[cfg(not(target_os = "linux"))]
use crate::instance::{Asked, Quit, Reply, Request, SendOutcome};
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
use crate::platform::DriveEvent;
use crate::platform::DropEffect;
#[cfg(not(target_os = "linux"))]
use crate::platform::error::PlatformError;
use crate::shell::{ShellError, WindowRef};


pub(crate) fn current_user_sid() -> Option<String> {
    None
}

#[cfg(not(target_os = "linux"))]
#[derive(Default)]
pub(crate) struct SearchServiceJournal;

#[cfg(not(target_os = "linux"))]
impl SearchServiceJournal {
    pub(crate) fn new() -> Self {
        Self
    }
}

#[cfg(not(target_os = "linux"))]
impl Journal for SearchServiceJournal {
    fn cursor(&self, _root: &Path) -> Option<Cursor> {
        None
    }

    fn follow(
        &self,
        _root: &Path,
        _from: Cursor,
        _on_event: JournalCallback,
    ) -> io::Result<Box<dyn Send>> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn search_service_installed() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn search_service_version() -> Option<String> {
    None
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn search_service_profiles() -> Option<arke_core::dirsize::Profiles> {
    None
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn search_service_user() -> Option<String> {
    None
}

#[cfg(not(target_os = "linux"))]
pub(crate) const fn ansi_encoding() -> Option<&'static arke_remote::Encoding> {
    None
}

pub(crate) use arke_remote::creds::NoSecrets as SystemSecrets;

#[cfg(not(target_os = "linux"))]
#[derive(Default)]
pub(crate) struct SystemPortable;

#[cfg(not(target_os = "linux"))]
impl SystemPortable {
    pub(crate) fn new() -> Self {
        Self
    }
}

#[cfg(not(target_os = "linux"))]
impl Portable for SystemPortable {
    fn devices(&self) -> RemoteResult<Vec<Device>> {
        NoDevices.devices()
    }

    fn list(&self, device: &str, path: &str) -> RemoteResult<Vec<Object>> {
        NoDevices.list(device, path)
    }

    fn stat(&self, device: &str, path: &str) -> RemoteResult<Object> {
        NoDevices.stat(device, path)
    }

    fn read(
        &self,
        device: &str,
        path: &str,
        out: &mut dyn io::Write,
        max: u64,
        sink: &dyn arke_remote::TransferSink,
    ) -> RemoteResult<u64> {
        NoDevices.read(device, path, out, max, sink)
    }
}


#[cfg(not(target_os = "linux"))]
pub(crate) fn ui_locale() -> String {
    std::env::var("ARKE_LANG").unwrap_or_else(|_| "en".to_owned())
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn user_locale_name() -> String {
    "en-US".to_owned()
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn system_display_locale() -> Option<&'static str> {
    None
}

pub(crate) fn text_locale(_ui: &str, _system: &str) -> Option<&'static str> {
    None
}


pub(crate) fn keyboard_cues_always() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn double_click_time() -> Duration {
    Duration::from_millis(500)
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn mouse_hover_time() -> Duration {
    Duration::from_millis(400)
}

pub(crate) const fn wheel_lines_per_notch() -> f32 {
    1.
}

pub(crate) fn snap_to_default_button() -> bool {
    false
}

pub(crate) fn move_cursor_to(_x: i32, _y: i32) {}

pub(crate) fn pointer_is_touch_or_pen() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn refresh_ui_settings() {}

#[cfg(not(target_os = "linux"))]
pub(crate) fn sync_ui_settings(cx: &mut gpui::App) {
    refresh_ui_settings();
    #[cfg(target_os = "macos")]
    crate::theme::set_system_fonts(Some(".SystemUIFont"), Some("Menlo"));
    cx.set_reduce_motion(!crate::motion::enabled());
}

pub(crate) fn set_dark_frame(_window: WindowRef, _dark: bool) {}

pub(crate) fn supports_mica() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn system_accent() -> Option<u32> {
    None
}


#[cfg(not(target_os = "linux"))]
pub(crate) fn windows_front_to_back() -> Vec<isize> {
    Vec::new()
}

pub(crate) fn bring_to_front(_window: WindowRef, _also: Option<u32>) {}

pub(crate) fn on_current_desktop(windows: &[WindowRef]) -> Vec<bool> {
    vec![true; windows.len()]
}

pub(crate) const fn owns_foreground() -> bool {
    true
}

pub(crate) fn set_taskbar_progress(
    _window: WindowRef,
    _progress: crate::platform::types::TaskbarProgress,
) {
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn move_window(
    _window: WindowRef,
    _monitor: u64,
    _screen: gpui::Bounds<gpui::Pixels>,
    _bounds: gpui::Bounds<gpui::Pixels>,
) {
}

pub(crate) fn stack_windows(_front_to_back: &[WindowRef]) {}

#[cfg(not(target_os = "linux"))]
pub(crate) fn restore_window(_window: WindowRef) {}

pub(crate) fn serve_window_requests(
    _handler: impl Fn(isize, &[u8]) -> Option<Vec<u8>> + Send + Sync + 'static,
) {
}

pub(crate) fn label_app_window(_window: WindowRef) {}

pub(crate) fn take_taskbar_identity() {}

pub(crate) const fn shift_down() -> bool {
    false
}

pub(crate) fn ui_activity() -> Option<crate::ui_stall::UiSample> {
    None
}

pub(crate) fn when_devices_ready(f: impl FnOnce() + Send + 'static) -> bool {
    f();
    false
}

pub(crate) fn note_ui_thread() {}

pub(crate) fn wait_ui_busy(_timeout: Option<std::time::Duration>) {}


#[cfg(not(target_os = "linux"))]
pub(crate) fn background_work_ok() -> bool {
    true
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn clock() -> arke_core::index_query::Clock {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    #[cfg(target_os = "macos")]
    let utc_offset = i64::from(chrono::Local::now().offset().local_minus_utc());
    #[cfg(not(target_os = "macos"))]
    let utc_offset = 0;
    arke_core::index_query::Clock { now, utc_offset }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn lower_io_priority() {}

pub(crate) fn open_in_explorer(_target: &str) -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn run_elevated(_exe: &Path, _args: &str) -> io::Result<u32> {
    Err(io::ErrorKind::Unsupported.into())
}

pub(crate) fn elevation_declined(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::PermissionDenied
}

pub(crate) fn windows_version() -> Option<(u32, u32, u32)> {
    None
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn connection_metered() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn shutting_down() -> bool {
    false
}


#[cfg(not(target_os = "linux"))]
pub(crate) fn drive_seeks(_root: &Path) -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn drive_seek_penalty(_root: &Path) -> Option<bool> {
    None
}

#[cfg(not(target_os = "linux"))]
pub(crate) const fn tree_watch_is_free() -> bool {
    false
}

pub(crate) fn dos_device(_letter: char) -> Option<String> {
    None
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn fixed_drive_roots() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn network_drive_roots() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn mount_points() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn mount_point_of(_path: &Path) -> Option<PathBuf> {
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn is_network_path(_path: &Path) -> bool {
    false
}

pub(crate) fn free_space(_dir: &Path) -> Option<u64> {
    None
}

pub(crate) fn report_drives() -> Vec<crate::platform::types::DriveReport> {
    Vec::new()
}

pub(crate) fn report_edition() -> Option<crate::platform::types::WindowsEdition> {
    None
}

pub(crate) fn report_modules() -> Vec<crate::platform::types::LoadedModule> {
    Vec::new()
}

pub(crate) fn report_display(
    _window: Option<crate::platform::types::WindowRef>,
) -> crate::platform::types::DisplayReport {
    crate::platform::types::DisplayReport::default()
}

pub(crate) fn drive_type(_letter: char) -> u32 {
    0
}

pub(crate) fn report_security() -> crate::platform::types::SecurityReport {
    crate::platform::types::SecurityReport::default()
}

pub(crate) struct SystemNetProbe;

impl NetProbe for SystemNetProbe {
    fn unc(&self, _path: &Path) -> Option<PathBuf> {
        None
    }

    fn reach(&self, _server: &str) -> Reach {
        Reach::Unknown
    }
}


pub(crate) fn set_fast_copy(_on: bool) {}

pub(crate) fn set_fast_recycle(_on: bool) {}

pub(crate) fn is_virtual_drop(_paths: &[PathBuf]) -> bool {
    false
}

pub(crate) fn is_shell_drop(_paths: &[PathBuf]) -> bool {
    false
}

pub(crate) fn drop_for_shell(
    _dest: &Path,
    _modifiers: gpui::Modifiers,
) -> Option<Result<(), ShellError>> {
    None
}

pub(crate) fn copy_placeholders(
    _paths: &[PathBuf],
    _dest: &Path,
) -> Option<Result<(), ShellError>> {
    None
}

pub(crate) fn take_virtual_drop() -> Option<Result<VirtualDrop, ShellError>> {
    None
}

pub(crate) struct ThreadSetup;

pub(crate) fn clipboard_thread() -> ThreadSetup {
    ThreadSetup
}

pub(crate) fn cancel_source_calls(
    _progress: &std::sync::Arc<crate::shell::OpProgress>,
) -> ThreadSetup {
    ThreadSetup
}

pub(crate) fn ask_for_clipboard_files() -> Option<ThreadSetup> {
    None
}

pub(crate) fn paste_clipboard_object(
    _dest: &std::path::Path,
    _owner: Option<WindowRef>,
    _progress: &std::sync::Arc<crate::shell::OpProgress>,
) -> (
    Result<crate::shell::OpOutcome, crate::shell::ShellError>,
    Option<crate::shell::Undo>,
) {
    (Err(crate::shell::ShellError::ClipboardEmpty), None)
}

pub(crate) fn bring_over_files(
    _listed: &[std::path::PathBuf],
    _dest: &std::path::Path,
    _progress: &std::sync::Arc<crate::shell::OpProgress>,
) -> Result<crate::shell::BroughtOver, crate::shell::ShellError> {
    Err(crate::shell::ShellError::ClipboardEmpty)
}

pub(crate) fn drop_thread() -> ThreadSetup {
    ThreadSetup
}

pub(crate) fn drop_allows(_effect: DropEffect) -> bool {
    true
}

pub(crate) fn show_drop_effect(_effect: Option<DropEffect>) {}

pub(crate) fn let_drop_wait(_may: bool) {}

pub(crate) fn files_after_drop<T>(
    _hold: impl FnOnce(Vec<PathBuf>) -> T + Send + 'static,
) -> Option<flume::Receiver<T>> {
    None
}

pub(crate) fn dropped_with_right_button() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn run_on_file_op_thread<T: Send>(f: impl FnOnce() -> T + Send) -> io::Result<T> {
    Ok(f())
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn file_in_use(_path: &Path) -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn webdav_transport() -> Option<Arc<dyn arke_remote::dav::Transport>> {
    log::info!("WebDAV: no HTTP transport on this system yet");
    None
}

pub(crate) fn cloud_files_available() -> bool {
    false
}


pub(crate) fn before_quit() {}

pub(crate) fn before_background() {}

pub(crate) fn release_gpu() {}

pub(crate) fn on_user_presence(_callback: impl Fn(Option<&'static str>) + Send + Sync + 'static) {}

pub(crate) fn prepare_gpu() {}

pub(crate) const fn is_minimized(_window: WindowRef) -> bool {
    false
}

pub(crate) const fn release_minimized_surface(_window: WindowRef) -> bool {
    false
}

pub(crate) fn warm_up_recycle_bin() {}

pub(crate) fn run_helper(_args: &[String]) -> Option<ExitCode> {
    None
}

pub(crate) fn admin_helper(_args: &[String]) -> Option<ExitCode> {
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ElevationPlan {
    Normal,
}

pub(crate) fn elevation_plan() -> ElevationPlan {
    ElevationPlan::Normal
}

pub(crate) fn start_unelevated(_plan: ElevationPlan) -> bool {
    false
}

pub(crate) const RELAUNCHED_ARG: &str = "--relaunched";

pub(crate) fn remembered_redirection_policy(stored: bool) -> bool {
    stored
}

pub(crate) fn restart_unguarded(_by_policy: impl FnOnce() -> bool) -> bool {
    false
}

pub(crate) fn desktop_user_light_theme() -> Option<bool> {
    None
}

pub(crate) const FROM_SETUP_ARG: &str = "--from-setup";

pub(crate) fn restart_outside_setup(_from_setup: bool) -> bool {
    false
}

pub(crate) fn attach_parent_console() -> bool {
    false
}

pub(crate) fn end_with_arke(_child: &Child) {}

#[cfg(not(target_os = "linux"))]
pub(crate) fn memory_use() -> Option<(u64, u64, u64, u64)> {
    None
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn resource_counts() -> crate::platform::types::ResourceCounts {
    crate::platform::types::ResourceCounts::default()
}

pub(crate) struct Crash<'a> {
    pub(crate) code: u32,
    pub(crate) address: usize,
    pub(crate) module: String,
    pub(crate) access: Option<(&'static str, usize)>,
    _context: std::marker::PhantomData<&'a ()>,
}

impl Crash<'_> {
    #[cfg_attr(
        not(target_os = "linux"),
        expect(dead_code, reason = "only Linux reports crashes without Windows")
    )]
    pub(crate) const fn new(code: u32, address: usize, module: String) -> Self {
        Self {
            code,
            address,
            module,
            access: None,
            _context: std::marker::PhantomData,
        }
    }

    #[cfg_attr(
        target_os = "linux",
        expect(
            clippy::unused_self,
            reason = "called as Windows' crash, which walks its context"
        )
    )]
    pub(crate) const fn stack(&self, _max: usize) -> Vec<String> {
        Vec::new()
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn on_crash(_handler: fn(&Crash<'_>)) {}

#[cfg(not(target_os = "linux"))]
pub(crate) fn process_running(_pid: u32) -> bool {
    true
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn set_background_priority(_background: bool) {}

#[cfg(not(target_os = "linux"))]
pub(crate) fn set_thread_background_priority() -> Result<(), impl std::fmt::Display> {
    Err::<(), _>(PlatformError::Unsupported)
}

#[cfg(not(target_os = "linux"))]
pub(crate) const fn replaced_program() -> Option<PathBuf> {
    None
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn wait_for_process(_pid: u32, _timeout: Duration) {}

pub(crate) fn without_any_console(command: &mut Command) -> &mut Command {
    command
}

pub(crate) fn without_console(command: &mut Command) -> &mut Command {
    command
}


#[cfg(not(target_os = "linux"))]
pub(crate) fn close_shared_handle(_handle: u64) {}

pub(crate) fn precise_video_timer() {}


#[cfg(not(target_os = "linux"))]
pub(crate) enum Listener {}

#[cfg(not(target_os = "linux"))]
pub(crate) fn ask(_json: &str, _timeout: Duration) -> Asked {
    Asked::NoServer
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn listen() -> Option<Listener> {
    None
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn process_exe(_pid: u32) -> Option<PathBuf> {
    None
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn quit_resident_of(_exe: &Path, _timeout: Duration) -> Quit {
    Quit::Gone
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn resident_exists() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn send(_req: &Request, _timeout: Duration) -> SendOutcome {
    SendOutcome::NoServer
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn serve<R: Into<Reply>>(
    listener: Listener,
    _handler: impl Fn(Request) -> R + Send + 'static,
) {
    match listener {}
}


pub(crate) fn os_str_to_wide(s: &OsStr) -> Vec<u16> {
    s.to_string_lossy().encode_utf16().collect()
}

pub(crate) fn os_string_from_wide(units: &[u16]) -> OsString {
    OsString::from(String::from_utf16_lossy(units))
}

pub(crate) fn raw_command_line() -> String {
    std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(target_os = "macos")]
pub(crate) use crate::platform::macos::volumes::watch_drives;

#[cfg(target_os = "macos")]
pub(crate) fn mount_points() -> Vec<PathBuf> {
    crate::platform::macos::volumes::snapshot()
        .iter()
        .map(|v| v.root.clone())
        .collect()
}
#[cfg(target_os = "macos")]
pub(crate) fn mount_point_of(path: &Path) -> Option<PathBuf> {
    crate::platform::macos::volumes::volume(path).map(|v| v.root)
}
#[cfg(target_os = "macos")]
pub(crate) fn is_network_path(path: &Path) -> bool {
    crate::platform::macos::volumes::volume(path).is_some_and(|v| v.remote)
}


#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn watch_drives() -> flume::Receiver<DriveEvent> {
    flume::unbounded::<DriveEvent>().1
}

#[expect(clippy::unnecessary_wraps, reason = "the same signature as Windows'")]
pub(crate) fn update_jump_list(_pinned: &[PathBuf], _recent: &[PathBuf]) -> Result<(), ShellError> {
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn registered_default_icon(_ext: &str) -> Option<String> {
    None
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn has_thumbnail_handler(_ext: &str) -> bool {
    false
}

pub(crate) const fn runs_with_dropped_files(_ext: &str) -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn registered_type_name(_ext: &str) -> Option<String> {
    None
}
