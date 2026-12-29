//! The packaged Mac app links the Swift App Intent and Core Spotlight bridge.
use crate::{explorer::Services, global_search::GlobalSearch, open_request};
use arke_core::{index_query::NameMatch, takeover::Target};
use gpui::App;
use std::{
    ffi::{CStr, CString, c_char},
    path::PathBuf,
    sync::{Arc, OnceLock, atomic::AtomicBool},
    time::Duration,
};

unsafe extern "C" {
    fn marke_install_viewer();
    fn marke_is_viewer() -> bool;
    fn marke_set_viewer(active: bool);
    fn marke_setup_tour(mode: i32, quick: bool, key: *const c_char, launch: bool, folders: bool);
    fn marke_start(callback: extern "C" fn(*const c_char, u8));
    fn marke_options();
    fn marke_quick_search();
    fn marke_window_switcher();
    fn marke_configure_switcher(mode: i32, previews: bool);
    fn marke_switcher_accessible() -> bool;
    fn marke_switcher_callback(handler: extern "C" fn(i32, bool));
    fn marke_configure_quick(active: bool, key: *const c_char, scope: u8);
    fn marke_configure_quick_extra(
        clipboard_enabled: bool,
        clipboard_limit: u32,
        glass_style: u8,
        tiles: bool,
        compact_empty: bool,
        previews_enabled: bool,
        win_e_enabled: bool,
    );
    fn marke_record(save: extern "C" fn(*const c_char));
    fn marke_registered() -> bool;
    fn marke_state() -> i32;
    fn marke_sync(json: *const c_char);
}

static INBOX: OnceLock<flume::Sender<(String, u8)>> = OnceLock::new();

extern "C" fn receive(value: *const c_char, item: u8) {
    // Swift keeps the UTF-8 buffer alive throughout this callback.
    let text = unsafe { CStr::from_ptr(value) }
        .to_string_lossy()
        .into_owned();
    if let Some(sender) = INBOX.get() {
        let _ = sender.send((text, item));
    }
}

pub(crate) fn install_viewer() {
    unsafe { marke_install_viewer() }
}

pub(crate) fn is_viewer() -> bool {
    !cfg!(test) && unsafe { marke_is_viewer() }
}

pub(crate) fn set_viewer(active: bool) {
    if !cfg!(test) {
        unsafe { marke_set_viewer(active) }
    }
}

pub(crate) fn registered() -> bool {
    unsafe { marke_registered() }
}

static KEYS: OnceLock<flume::Sender<String>> = OnceLock::new();

pub(crate) fn record() {
    extern "C" fn save(value: *const c_char) {
        let value = unsafe { CStr::from_ptr(value) }
            .to_string_lossy()
            .into_owned();
        if let Some(tx) = KEYS.get() {
            let _ = tx.send(value);
        }
    }
    unsafe { marke_record(save) };
}

// Native Quick Search opens documents with Launch Services. Revalidate cached
// paths against the same current roots and volume identities as intent actions.
static QUICK_SETTINGS: std::sync::RwLock<Option<crate::settings::Settings>> =
    std::sync::RwLock::new(None);

fn allowed(settings: &crate::settings::Settings, path: &std::path::Path) -> bool {
    settings.mac_search_folders.iter().any(|root| {
        path.starts_with(root) && super::volumes::matches(path, settings.mac_volume_ids.get(root))
    }) && !settings
        .search_skipped_drives
        .iter()
        .any(|p| path.starts_with(p))
        && !super::access::exclusions(settings)
            .iter()
            .any(|p| path.starts_with(p))
        && path.canonicalize().ok().as_deref() == Some(path)
}

// Standard launch locations are separate from recursive document indexing.
// Only accept immediate app bundles, respecting explicit exclusions.
fn launcher_roots() -> [PathBuf; 4] {
    [
        PathBuf::from("/Applications"),
        PathBuf::from("/System/Applications"),
        PathBuf::from("/System/Applications/Utilities"),
        crate::platform::paths::home().join("Applications"),
    ]
}

fn launcher_app(settings: &crate::settings::Settings, path: &std::path::Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        && launcher_roots()
            .iter()
            .any(|root| path.parent() == Some(root.as_path()))
        && !settings
            .search_excluded
            .iter()
            .chain(&settings.search_skipped_drives)
            .any(|p| path.starts_with(p))
        && path.is_dir()
        && path.canonicalize().ok().as_deref() == Some(path)
}

/// Application requests in both search views include standard launch locations
/// even when their contents are outside the recursive document index.
pub(crate) fn supplement_apps(
    query: &arke_core::index_query::Query,
    hits: &mut Vec<arke_core::index::IndexHit>,
    limit: usize,
    cancel: &AtomicBool,
) {
    use arke_core::index_query::TypeFilter;
    if !query.types.contains(&TypeFilter::Executable) || hits.len() >= limit {
        return;
    }
    let Some(settings) = QUICK_SETTINGS.read().ok().and_then(|s| s.clone()) else {
        return;
    };
    let words = query.text.to_lowercase();
    let mut apps = Vec::new();
    for root in launcher_roots() {
        if !query.accepts_parent(&root) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let lower = name.to_lowercase();
            if name.starts_with('.')
                || !lower.ends_with(".app")
                || !words.split_whitespace().all(|word| lower.contains(word))
            {
                continue;
            }
            let path = entry.path();
            if !launcher_app(&settings, &path) || hits.iter().any(|hit| hit.path == path) {
                continue;
            }
            let modified = entry.metadata().ok().and_then(|m| m.modified().ok());
            let secs = modified
                .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs() as i64);
            if query.accepts(name, true, 0, secs) {
                apps.push(arke_core::index::IndexHit::new(
                    path,
                    true,
                    0,
                    modified,
                    Vec::new(),
                    0,
                ));
            }
        }
    }
    apps.sort_by(|a, b| a.path.file_name().cmp(&b.path.file_name()));
    hits.extend(apps.into_iter().take(limit - hits.len()));
}

#[unsafe(no_mangle)]
unsafe extern "C" fn marke_quick_allowed(path: *const c_char) -> bool {
    // Swift owns the NUL-terminated path for this call.
    let Ok(path) = (unsafe { CStr::from_ptr(path) }).to_str() else {
        return false;
    };
    QUICK_SETTINGS.read().is_ok_and(|snapshot| {
        snapshot.as_ref().is_some_and(|settings| {
            settings.global_search
                && settings.mac_quick_enabled
                && (launcher_app(settings, std::path::Path::new(path))
                    || allowed(settings, std::path::Path::new(path)))
        })
    })
}

fn configure(s: &crate::settings::Settings) {
    if let Ok(mut snapshot) = QUICK_SETTINGS.write() {
        *snapshot = Some(s.clone());
    }
    let key = CString::new(s.mac_quick_key.as_str()).unwrap_or_default();
    let scope = u8::from(s.mac_quick_files)
        | (u8::from(s.mac_quick_folders) << 1)
        | (u8::from(s.mac_quick_volumes) << 2);
    unsafe {
        marke_configure_quick(s.mac_quick_enabled && s.global_search, key.as_ptr(), scope);
        marke_configure_quick_extra(
            s.mac_clipboard_enabled,
            s.mac_clipboard_limit,
            s.mac_quick_glass_style,
            s.mac_quick_tiles,
            s.mac_quick_compact_empty,
            s.mac_quick_previews,
            s.mac_win_e_enabled,
        );
        marke_configure_switcher(s.mac_window_switcher.as_raw(), s.mac_window_previews);
    }
}

pub(crate) fn switcher_accessible() -> bool {
    !cfg!(test) && unsafe { marke_switcher_accessible() }
}

pub(crate) fn window_switcher() {
    // The menu dispatches on the AppKit main thread.
    unsafe { marke_window_switcher() }
}

pub(crate) fn quick_search() {
    // Swift defers presentation until GPUI has finished dispatching the menu.
    unsafe { marke_quick_search() }
}

pub(crate) fn setup_tour(cx: &mut App) {
    if cfg!(test) || super::access::root() {
        return;
    }
    let store = crate::settings::SettingsStore::global(cx);
    let s = &store.read(cx).settings;
    let key = CString::new(s.mac_quick_key.as_str()).unwrap_or_default();
    // Swift copies the shortcut before scheduling the modal on the main queue.
    unsafe {
        marke_setup_tour(
            s.mac_window_switcher.as_raw(),
            s.global_search && s.mac_quick_enabled,
            key.as_ptr(),
            s.mac_win_e_enabled,
            !s.mac_search_folders.is_empty(),
        )
    }
}

#[derive(serde::Deserialize)]
struct TourChoices {
    mode: i32,
    quick: bool,
    launch: bool,
    home: bool,
    paths: Vec<PathBuf>,
}

fn apply_setup(text: &str, cx: &mut App) {
    let store = crate::settings::SettingsStore::global(cx);
    let choices = serde_json::from_str::<TourChoices>(text).ok();
    store.update(cx, |store, cx| {
        store.update(
            |s| {
                s.onboarding_done = true;
                if let Some(choice) = &choices {
                    s.mac_window_switcher = crate::settings::WindowSwitcherMode::from_raw(choice.mode);
                    s.mac_win_e_enabled = choice.launch;
                    // An existing independent in-app index survives disabling the shortcut.
                    if choice.quick || s.global_search {
                        s.mac_quick_enabled = choice.quick;
                    }
                    if choice.quick && choice.paths.is_empty() {
                        s.global_search = true;
                    }
                }
            },
            cx,
        )
    });
    let Some(choice) = choices.filter(|c| c.quick && !c.paths.is_empty()) else {
        return;
    };
    cx.spawn(async move |cx| {
        let folders = cx
            .background_executor()
            .spawn(async move { super::access::prepare(choice.paths) })
            .await;
        cx.update(|cx| {
            store.update(cx, |store, cx| {
                store.update(|s| super::access::configure(s, folders, choice.home), cx)
            })
        });
    })
    .detach();
}

pub(crate) fn reopen() {
    if let Some(sender) = INBOX.get() {
        let _ = sender.send((String::new(), 0));
    }
}

pub(crate) fn options() {
    // Called on the AppKit main thread by the menu.
    unsafe { marke_options() }
}

pub(crate) fn start(cx: &mut App, services: Services) {
    let (tx, rx) = flume::unbounded();
    if INBOX.set(tx).is_err() {
        return;
    }
    // All Swift entry points run on the GPUI main thread.
    unsafe { marke_start(receive) };
    let store = crate::settings::SettingsStore::global(cx);
    configure(&store.read(cx).settings);
    cx.observe(&store, |store, cx| configure(&store.read(cx).settings))
        .detach();
    let sw_store = store.clone();
    let (key_tx, key_rx) = flume::unbounded();
    let _ = KEYS.set(key_tx);
    cx.spawn(async move |cx| {
        while let Ok(key) = key_rx.recv_async().await {
            cx.update(|cx| {
                store.update(cx, |s, cx| s.update(|prefs| prefs.mac_quick_key = key, cx))
            });
        }
    })
    .detach();
    static SWITCHER_SAVES: OnceLock<flume::Sender<(i32, bool)>> = OnceLock::new();
    extern "C" fn save_switcher(mode: i32, previews: bool) {
        if let Some(tx) = SWITCHER_SAVES.get() {
            let _ = tx.send((mode, previews));
        }
    }
    let (sw_tx, sw_rx) = flume::unbounded();
    let _ = SWITCHER_SAVES.set(sw_tx);
    unsafe { marke_switcher_callback(save_switcher) };
    cx.spawn(async move |cx| {
        while let Ok((mode, previews)) = sw_rx.recv_async().await {
            cx.update(|cx| {
                sw_store.update(cx, |s, cx| {
                    s.update(
                        |prefs| {
                            prefs.mac_window_switcher =
                                crate::settings::WindowSwitcherMode::from_raw(mode);
                            prefs.mac_window_previews = previews;
                        },
                        cx,
                    )
                })
            });
        }
    })
    .detach();
    cx.spawn(async move |cx| {
        while let Ok((text, item)) = rx.recv_async().await {
            cx.update(|cx| {
                if item == 8 {
                    apply_setup(&text, cx);
                    return;
                }
                if item == 7 {
                    crate::update_quiet::quit(crate::update_quiet::QuitReason::User, cx);
                    return;
                }
                if item == 6 {
                    if let Some(handle) = crate::app_windows::last_window(cx) {
                        let _ = handle.update(cx, |_, window, _| window.activate_window());
                    } else {
                        open_request::open_target(cx, &services, Target::Home, &[], None);
                    }
                    cx.activate(true);
                    return;
                }
                if item == 0 {
                    if crate::app_windows::last_window(cx).is_none() {
                        open_request::open_target(cx, &services, Target::Home, &[], None);
                    }
                    if !text.is_empty() {
                        open_request::search_computer(cx, text);
                    }
                    cx.activate(true);
                    return;
                }
                // A Finder reveal is a navigation request, independent of the search
                // index. Never launch an item or add its folder to the index.
                if item == 4 {
                    if let Ok(paths) = serde_json::from_str::<Vec<PathBuf>>(&text)
                        && let Some(folder) = paths.first().and_then(|p| p.parent())
                        && folder.is_absolute()
                        && paths
                            .iter()
                            .all(|p| p.parent() == Some(folder) && p.file_name().is_some())
                    {
                        open_request::select_items(cx, &services, folder, &paths);
                        cx.activate(true);
                    }
                    return;
                }
                let path = PathBuf::from(text);
                // SearchAction.folder comes from a local Open Documents event.
                if item == 5 {
                    if path.is_absolute() {
                        open_request::open_target(cx, &services, Target::Folder(path), &[], None);
                    }
                    return;
                }
                let settings = &crate::settings::SettingsStore::global(cx).read(cx).settings;
                if !settings.global_search
                    || GlobalSearch::local_service(cx).is_none()
                    || !allowed(settings, &path)
                {
                    return;
                }
                // Quick Search opens ordinary files directly. Spotlight's Open in
                // Marke action continues to select them in their parent folder.
                if item == 3 || (item == 2 && path.is_file()) {
                    if let Err(error) = super::open(&path, item == 3) {
                        log::warn!("Quick Search could not open item: {error}");
                    }
                } else if path.is_dir() {
                    open_request::open_target(cx, &services, Target::Folder(path), &[], None);
                } else if let Some(parent) = path.parent() {
                    open_request::select_items(cx, &services, parent, std::slice::from_ref(&path));
                }
            });
        }
    })
    .detach();

    cx.spawn(async move |cx| {
        let mut previous = None;
        loop {
            let state = unsafe { marke_state() };
            if state == 1 {
                unsafe { marke_sync(std::ptr::null()) };
                previous = None;
            } else if state >= 2 {
                let service = cx.update(|cx| GlobalSearch::local_service(cx));
                let key = service.as_ref().map(|s| {
                    (
                        Arc::as_ptr(s) as usize,
                        s.revision(),
                        s.status().count.is_some(),
                    )
                });
                if key.is_some_and(|k| !k.2) && previous.is_none() {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    continue;
                }
                if state == 2 || previous != Some(key) {
                    let json = cx
                        .background_executor()
                        .spawn(async move {
                            let mut paths = std::collections::HashMap::new();
                            if let Some(service) = service.filter(|s| s.status().count.is_some()) {
                                let cancel = AtomicBool::new(false);
                                for query in ["folder:", "file:"] {
                                    let hits = service
                                        .search_until(
                                            query,
                                            crate::platform::sys::clock(),
                                            NameMatch::Exact,
                                            1000,
                                            false,
                                            &cancel,
                                        )
                                        .unwrap_or_default();
                                    for hit in super::volumes::readable_hits(hits, &cancel) {
                                        if let Some(path) = hit.path.to_str()
                                            && hit.path.canonicalize().as_ref().ok()
                                                == Some(&hit.path)
                                        {
                                            paths.insert(path.to_owned(), hit.is_dir);
                                        }
                                    }
                                }
                            }
                            CString::new(serde_json::to_vec(&paths).unwrap()).unwrap()
                        })
                        .await;
                    let current = cx.update(|cx| GlobalSearch::local_service(cx));
                    if current.as_ref().map(|s| Arc::as_ptr(s) as usize) == key.map(|k| k.0) {
                        // Swift decodes the JSON synchronously before scheduling index writes.
                        unsafe { marke_sync(json.as_ptr()) };
                        previous = Some(key);
                    }
                }
            }
            cx.background_executor().timer(Duration::from_secs(5)).await;
        }
    })
    .detach();
}

// Swift's entity picker calls this on its search actor, away from the UI thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn marke_matches(query: *const c_char, scope: u8) -> *mut c_char {
    let Ok(query) = (unsafe { CStr::from_ptr(query) }).to_str() else {
        return std::ptr::null_mut();
    };
    if query.len() > 1024 || query.trim().is_empty() {
        return std::ptr::null_mut();
    }
    // Rank contextual folder queries over a wider set before trimming the picker.
    let kind = scope >> 3;
    let limit = if scope != 7 || query.split_whitespace().nth(1).is_some() {
        1024
    } else {
        25
    };
    let Ok(hits) = crate::global_search::search_published(query, limit, &AtomicBool::new(false))
    else {
        return std::ptr::null_mut();
    };
    let rows: Vec<_> = hits
        .into_iter()
        .filter(|hit| {
            (match kind {
                1 => hit
                    .path
                    .extension()
                    .is_none_or(|ext| !ext.eq_ignore_ascii_case("app")),
                2 => hit
                    .path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("app")),
                _ => true,
            }) && scope & (if hit.is_dir { 2 } else { 1 }) != 0
                && (scope & 4 != 0 || !hit.path.starts_with("/Volumes"))
        })
        .filter_map(|hit| {
            let path = hit.path.to_str()?;
            (hit.path.canonicalize().as_ref().ok() == Some(&hit.path))
                .then(|| serde_json::json!({"path": path,"folder": hit.is_dir}))
        })
        .take(25)
        .collect();
    CString::new(serde_json::to_vec(&rows).unwrap())
        .unwrap()
        .into_raw()
}

#[unsafe(no_mangle)]
unsafe extern "C" fn marke_release(result: *mut c_char) {
    // The Swift caller releases exactly once, after copying the JSON.
    drop(unsafe { CString::from_raw(result) });
}

// The operating system owns this preference. Read it back on the Settings page
// so external changes and pending approvals are reflected in the switch.
unsafe extern "C" {
    fn marke_login_status() -> i32;
    fn marke_login_set(enabled: bool);
}

pub(crate) fn login_status() -> i32 {
    if cfg!(test) {
        return 0;
    }
    unsafe { marke_login_status() }
}

pub(crate) fn set_login(enabled: bool) {
    if !cfg!(test) {
        unsafe { marke_login_set(enabled) }
    }
}
