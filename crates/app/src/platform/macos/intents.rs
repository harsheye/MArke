//! The packaged Mac app links the Swift App Intent and Core Spotlight bridge.
use crate::{explorer::Services, global_search::GlobalSearch, open_request};
use arke_core::{index_query::NameMatch, takeover::Target};
use gpui::{App, AppContext};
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
    fn marke_start(callback: extern "C" fn(*const c_char, u8));
    fn marke_options();
    fn marke_quick_search();
    fn marke_window_switcher();
    fn marke_configure_switcher(mode: i32, previews: bool);
    fn marke_switcher_accessible() -> bool;
    fn marke_switcher_callback(handler: extern "C" fn(i32, bool));
    fn marke_configure_quick(active: bool, key: *const c_char, scope: u8);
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

fn configure(s: &crate::settings::Settings) {
    let key = CString::new(s.mac_quick_key.as_str()).unwrap_or_default();
    let scope = u8::from(s.mac_quick_files)
        | (u8::from(s.mac_quick_folders) << 1)
        | (u8::from(s.mac_quick_volumes) << 2);
    unsafe {
        marke_configure_quick(s.mac_quick_enabled && s.global_search, key.as_ptr(), scope);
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
                if item == 0 {
                    if crate::app_windows::last_window(cx).is_none() {
                        open_request::open_target(cx, &services, Target::Home, &[], None);
                    }
                    if !text.is_empty() {
                        open_request::search_computer(cx, text);
                    }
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
                    || !settings.mac_search_folders.iter().any(|root| {
                        path.starts_with(root)
                            && super::volumes::matches(&path, settings.mac_volume_ids.get(root))
                    })
                    || settings
                        .search_skipped_drives
                        .iter()
                        .any(|p| path.starts_with(p))
                    || super::access::exclusions(settings)
                        .iter()
                        .any(|p| path.starts_with(p))
                    || path.canonicalize().as_ref().ok() != Some(&path)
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
            scope & (if hit.is_dir { 2 } else { 1 }) != 0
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
