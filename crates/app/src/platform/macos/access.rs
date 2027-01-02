unsafe extern "C" {
    fn arke_access_intro_needed() -> bool;
    fn arke_access_intro() -> bool;
    fn arke_access_settings();
    fn marke_pending_home() -> bool;
    fn marke_double_click_interval() -> f64;
    fn marke_is_root() -> bool;
}

pub(crate) fn root() -> bool {
    // SAFETY: The linked native function takes no arguments and retains no Rust references.
    unsafe { marke_is_root() }
}
pub(crate) fn double_click_interval() -> std::time::Duration {
    // SAFETY: The linked native function takes no arguments and retains no Rust references.
    std::time::Duration::from_secs_f64(unsafe { marke_double_click_interval() }.clamp(0.25, 2.0))
}

pub(crate) fn configure(s: &mut Settings, folders: Vec<Folder>, home: bool) {
    if folders.is_empty() {
        return;
    }
    s.mac_search_folders.clear();
    s.mac_volume_ids.clear();
    s.mac_folder_bookmarks.clear();
    s.mac_user_files = home;
    include(s, folders);
}

pub(crate) fn pending_home() -> bool {
    // SAFETY: The linked native function takes no arguments and retains no Rust references.
    unsafe { marke_pending_home() }
}

pub(crate) fn exclusions(s: &Settings) -> Vec<PathBuf> {
    let mut excluded = s.search_excluded.clone();
    if s.mac_user_files {
        let home = crate::platform::paths::home();
        excluded.extend(["Applications", "Library"].map(|name| home.join(name)));
    }
    excluded
}

pub(crate) fn needs_intro(background: bool, benchmark: bool) -> bool {
    // SAFETY: Foundation checks the current bundle and its own preferences.
    !background && !benchmark && unsafe { arke_access_intro_needed() }
}

pub(crate) fn introduce() -> bool {
    // SAFETY: called from GPUI's main-thread launch callback.
    unsafe { arke_access_intro() }
}

pub(crate) fn open_settings() {
    // SAFETY: the bridge dispatches its AppKit work to the main queue.
    unsafe { arke_access_settings() }
}

#[cfg(test)]
mod tests {
    #[test]
    fn no_prompts_for_background_bench_or_unbundled_tests() {
        assert!(!super::needs_intro(true, false));
        assert!(!super::needs_intro(false, true));
        assert!(!super::needs_intro(false, false));
    }
}

use super::volumes;
use crate::settings::Settings;
use std::{
    ffi::{CStr, CString, c_char, c_void},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

unsafe extern "C" {
    fn arke_pending_folders(push: extern "C" fn(*const c_char));
    fn arke_folders_saved();
    fn arke_folder_bookmark(
        path: *const c_char,
        context: *mut c_void,
        save: extern "C" fn(*mut c_void, *const c_char),
    );
    fn arke_restore_folder(path: *const c_char, encoded: *const c_char) -> bool;
}

pub(crate) fn pending() -> Vec<PathBuf> {
    thread_local! {static PATHS: std::cell::RefCell<Vec<PathBuf>> = const {std::cell::RefCell::new(Vec::new())};}
    extern "C" fn push(path: *const c_char) {
        // SAFETY: Foundation supplies a filesystem string for this synchronous call.
        let bytes = unsafe { CStr::from_ptr(path) }.to_bytes();
        PATHS.with_borrow_mut(|v| v.push(std::ffi::OsStr::from_bytes(bytes).into()));
    }
    // SAFETY: The static callback copies each path within its lifetime.
    unsafe { arke_pending_folders(push) };
    PATHS.take()
}

pub(crate) fn saved() {
    // SAFETY: The linked native function takes no arguments and retains no Rust references.
    unsafe { arke_folders_saved() }
}

fn bookmark(path: &Path) -> Option<String> {
    extern "C" fn save(context: *mut c_void, data: *const c_char) {
        if data.is_null() {
            return;
        }
        // SAFETY: the bookmark bridge supplies a NUL-terminated string until save returns.
        let value = unsafe { CStr::from_ptr(data) }
            .to_str()
            .ok()
            .map(str::to_owned);
        // SAFETY: the caller owns this output slot until the synchronous bridge returns.
        unsafe {
            *context.cast::<Option<String>>() = value;
        }
    }
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut out: Option<String> = None;
    // SAFETY: The path and exclusive output slot live through the synchronous callback.
    unsafe { arke_folder_bookmark(path.as_ptr(), (&raw mut out).cast(), save) };
    out
}

pub(crate) fn restore(path: &Path, data: &str) -> bool {
    let (Ok(path), Ok(data)) = (
        CString::new(path.as_os_str().as_bytes()),
        CString::new(data),
    ) else {
        return false;
    };
    // SAFETY: Both C strings remain live until the native lookup returns.
    unsafe { arke_restore_folder(path.as_ptr(), data.as_ptr()) }
}

pub(crate) struct Folder(PathBuf, Option<String>, Option<String>);

pub(crate) fn prepare(paths: Vec<PathBuf>) -> Vec<Folder> {
    let _ = volumes::snapshot();
    paths
        .into_iter()
        .filter_map(|path| {
            let path = path.canonicalize().ok()?;
            if !path.is_dir() {
                return None;
            }
            let id = volumes::identity(&path);
            let data = bookmark(&path);
            Some(Folder(path, id, data))
        })
        .collect()
}

pub(crate) fn include(s: &mut Settings, folders: Vec<Folder>) {
    for Folder(folder, id, data) in folders {
        if s.mac_search_folders
            .iter()
            .any(|root| root != &folder && folder.starts_with(root))
        {
            continue;
        }
        s.mac_search_folders
            .retain(|root| !root.starts_with(&folder));
        s.mac_volume_ids
            .retain(|root, _| !root.starts_with(&folder));
        s.mac_folder_bookmarks
            .retain(|root, _| !root.starts_with(&folder));
        if let Some(id) = id {
            s.mac_volume_ids.insert(folder.clone(), id);
        }
        if let Some(data) = data {
            s.mac_folder_bookmarks.insert(folder.clone(), data);
        }
        s.mac_search_folders.push(folder);
        s.global_search = true;
    }
    s.mac_search_folders.sort();
}

#[cfg(test)]
mod mode_tests {
    use super::*;
    #[test]
    fn mac_live_home_scope() {
        let mut s = Settings::default();
        let home = crate::paths::home();
        let excluded = home.join("Personal/Skip");
        s.search_excluded.push(excluded.clone());
        configure(&mut s, vec![Folder(home.clone(), None, None)], true);
        assert!(s.mac_user_files);
        assert_eq!(
            exclusions(&s),
            vec![
                excluded.clone(),
                home.join("Applications"),
                home.join("Library")
            ]
        );
        configure(
            &mut s,
            vec![Folder(home.join("Pictures"), None, None)],
            false,
        );
        assert_eq!(exclusions(&s), vec![excluded]);
        assert_eq!(s.mac_search_folders, vec![home.join("Pictures")]);
    }

    #[test]
    fn mac_live_permission_check() {
        use std::os::unix::fs::PermissionsExt;
        if root() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let sub = tmp.path().join("locked");
        std::fs::create_dir(&sub).unwrap();
        let check = |mode| {
            std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(mode)).unwrap();
            let entry = std::fs::read_dir(tmp.path())
                .unwrap()
                .next()
                .unwrap()
                .unwrap();
            arke_core::Entry::from_dir_entry(&entry).unwrap()
        };
        assert!(check(0o300).denied);
        assert!(check(0o400).denied);
        let allowed = check(0o700);
        assert!(!allowed.denied);
        assert_eq!(allowed.attributes_shown(), "rwx------");
    }
}
