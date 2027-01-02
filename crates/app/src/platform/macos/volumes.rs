//! Only the volume worker calls Foundation to discover mounts. Drawing, path checks
//! and menus use immutable snapshots and never wait for a removable disk to respond.
use crate::{
    platform::DriveEvent,
    shell::{Place, PlaceKind, ShellError},
};
use objc2_app_kit::{
    NSWorkspace, NSWorkspaceDidMountNotification, NSWorkspaceDidRenameVolumeNotification,
    NSWorkspaceDidUnmountNotification,
};
use objc2_foundation::{
    NSArray, NSFileManager, NSNotification, NSNumber, NSString, NSURL,
    NSURLVolumeAvailableCapacityKey, NSURLVolumeIsEjectableKey, NSURLVolumeIsInternalKey,
    NSURLVolumeIsLocalKey, NSURLVolumeIsReadOnlyKey, NSURLVolumeIsRemovableKey,
    NSURLVolumeLocalizedNameKey, NSURLVolumeTotalCapacityKey, NSURLVolumeUUIDStringKey,
    NSVolumeEnumerationOptions,
};
use parking_lot::RwLock;
use std::{
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::Arc,
    time::Duration,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Volume {
    pub(crate) root: PathBuf,
    pub(crate) uuid: Option<String>,
    label: String,
    pub(crate) remote: bool,
    pub(crate) internal: bool,
    pub(crate) readonly: bool,
    ejectable: bool,
    pub(crate) space: Option<(u64, u64)>,
}

impl Volume {
    pub(crate) fn place(&self) -> Place {
        let mut label = self.label.clone();
        if self.readonly && self.root != Path::new("/") {
            label.push_str(" · Read-only");
        }
        Place {
            path: self.root.clone(),
            label,
            kind: PlaceKind::Drive {
                remote: self.remote,
                space: self.space,
            },
        }
    }
    fn same_mount(&self, other: &Self) -> bool {
        self.root == other.root && self.uuid == other.uuid
    }
}

static VOLUMES: RwLock<Option<Arc<[Volume]>>> = RwLock::new(None);

fn discover() -> Option<Vec<Volume>> {
    objc2::rc::autoreleasepool(|_| {
        // SAFETY: Foundation exports these immutable NSURL resource key constants.
        let (id, name, local, internal, readonly, ejectable, removable, available, total) = unsafe {
            (
                NSURLVolumeUUIDStringKey,
                NSURLVolumeLocalizedNameKey,
                NSURLVolumeIsLocalKey,
                NSURLVolumeIsInternalKey,
                NSURLVolumeIsReadOnlyKey,
                NSURLVolumeIsEjectableKey,
                NSURLVolumeIsRemovableKey,
                NSURLVolumeAvailableCapacityKey,
                NSURLVolumeTotalCapacityKey,
            )
        };
        let keys =
            NSArray::from_slice(&[id, name, local, internal, readonly, ejectable, removable]);
        let space_keys = NSArray::from_slice(&[available, total]);
        let urls = NSFileManager::defaultManager()
            .mountedVolumeURLsIncludingResourceValuesForKeys_options(
                Some(&keys),
                NSVolumeEnumerationOptions::SkipHiddenVolumes,
            )?;
        let mut mounts = Vec::new();
        for url in urls.iter() {
            let Some(path) = url.path() else { continue };
            let root = PathBuf::from(path.to_string());
            let Ok(values) = url.resourceValuesForKeys_error(&keys) else {
                continue;
            };
            let flag = |key: &NSString| {
                values
                    .objectForKey(key)?
                    .downcast::<NSNumber>()
                    .ok()
                    .map(|n| n.boolValue())
            };
            let text = |key: &NSString| {
                values
                    .objectForKey(key)?
                    .downcast::<NSString>()
                    .ok()
                    .map(|s| s.to_string())
            };
            let remote = flag(local) != Some(true);
            let is_internal = root == Path::new("/") || flag(internal) == Some(true);
            let space = if remote {
                None
            } else {
                url.resourceValuesForKeys_error(&space_keys)
                    .ok()
                    .and_then(|v| {
                        let bytes = |k: &NSString| {
                            v.objectForKey(k)?
                                .downcast::<NSNumber>()
                                .ok()
                                .map(|n| n.unsignedLongLongValue())
                        };
                        Some((bytes(available)?, bytes(total)?))
                    })
            };
            let label = text(name).unwrap_or_else(|| {
                root.file_name()
                    .unwrap_or(root.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            });
            mounts.push(Volume {
                label,
                uuid: text(id),
                remote,
                internal: is_internal,
                readonly: flag(readonly).unwrap_or(true),
                ejectable: !remote
                    && root.starts_with("/Volumes")
                    && (flag(ejectable) == Some(true)
                        || flag(removable) == Some(true)
                        || flag(internal) == Some(false)),
                root,
                space,
            });
        }
        mounts.sort_by(|a, b| a.root.cmp(&b.root));
        (!mounts.is_empty()).then_some(mounts)
    })
}

/// Called on workers at startup, before the first mount notification.
pub(crate) fn snapshot() -> Arc<[Volume]> {
    if let Some(current) = VOLUMES.read().clone() {
        return current;
    }
    let Some(first) = discover() else {
        return Arc::from([]);
    };
    VOLUMES
        .write()
        .get_or_insert_with(|| Arc::from(first))
        .clone()
}

pub(crate) fn volume(path: &Path) -> Option<Volume> {
    VOLUMES
        .read()
        .as_ref()?
        .iter()
        .filter(|v| path.starts_with(&v.root))
        .max_by_key(|v| v.root.as_os_str().len())
        .cloned()
}

pub(crate) fn ejectable(path: &Path) -> bool {
    volume(path).is_some_and(|v| v.root == path && v.ejectable)
}

pub(crate) fn eject(root: &Path) -> Result<(), ShellError> {
    let current = volume(root)
        .filter(|v| v.root == root && v.ejectable)
        .ok_or(ShellError::Unsupported)?;
    if !discover().is_some_and(|list| list.iter().any(|v| v.same_mount(&current) && v.ejectable)) {
        return Err(std::io::Error::other("The mounted volume changed. Select it again.").into());
    }
    let url =
        NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&root.to_string_lossy()), true);
    arke_core::watches::release_volume(root);
    let result = NSWorkspace::sharedWorkspace().unmountAndEjectDeviceAtURL_error(&url);
    if let Err(error) = result {
        arke_core::watches::rearm_volume(root);
        return Err(std::io::Error::other(error.localizedDescription().to_string()).into());
    }
    arke_core::watches::forget_volume(root);
    Ok(())
}

fn changes(before: &[Volume], after: &[Volume]) -> Vec<DriveEvent> {
    let mut events = Vec::new();
    for old in before {
        if after.iter().any(|v| v.same_mount(old)) {
            continue;
        }
        if let Some(new) = after.iter().find(|v| {
            old.uuid.is_some()
                && v.uuid == old.uuid
                && v.root != old.root
                && !before.iter().any(|prior| prior.same_mount(v))
        }) {
            events.push(DriveEvent::Renamed {
                from: old.root.clone(),
                to: new.root.clone(),
            });
        } else {
            events.push(DriveEvent::Leaving(old.root.clone()));
        }
    }
    if before.len() != after.len()
        || before.iter().zip(after).any(|(a, b)| {
            !a.same_mount(b)
                || a.label != b.label
                || a.readonly != b.readonly
                || a.remote != b.remote
                || a.ejectable != b.ejectable
        })
    {
        events.push(DriveEvent::Changed);
    }
    events
}

pub(crate) fn watch_drives() -> flume::Receiver<DriveEvent> {
    let (tx, rx) = flume::unbounded();
    let (wake, signal) = flume::bounded(1);
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    let block = block2::RcBlock::new(move |_: NonNull<NSNotification>| {
        let _ = wake.try_send(());
    });
    // SAFETY: the workspace notification center owns these observers for the app's
    // lifetime. The copied block captures only a thread-safe sender and ignores the pointer.
    unsafe {
        for name in [
            NSWorkspaceDidMountNotification,
            NSWorkspaceDidUnmountNotification,
            NSWorkspaceDidRenameVolumeNotification,
        ] {
            let _token =
                center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block);
        }
    }
    crate::explorer::spawn_thread("mac-volumes", move || {
        let mut before = snapshot();
        loop {
            // Recover notifications missed during sleep or an unusually early mount.
            let notified = signal.recv_timeout(Duration::from_secs(4)).is_ok();
            if tx.is_disconnected() {
                break;
            }
            // During a rename Foundation briefly reports neither mount path. Allow
            // the new URL to settle before treating the old path as an eject.
            if notified {
                std::thread::sleep(Duration::from_millis(100));
            }
            let Some(mut list) = discover() else { continue };
            if before
                .iter()
                .any(|old| old.uuid.is_some() && !list.iter().any(|v| v.uuid == old.uuid))
            {
                std::thread::sleep(Duration::from_millis(150));
                if let Some(retry) = discover() {
                    list = retry;
                }
            }
            let after: Arc<[Volume]> = list.into();
            let events = changes(&before, &after);
            if !events.is_empty() {
                log::info!(
                    "volume changes (workspace notification: {notified}): {}",
                    events.len()
                );
            }
            *VOLUMES.write() = Some(after.clone());
            for event in events {
                if let DriveEvent::Leaving(root) | DriveEvent::Renamed { from: root, .. } = &event {
                    arke_core::watches::release_volume(root);
                    arke_core::watches::forget_volume(root);
                }
                if tx.send(event).is_err() {
                    return;
                }
            }
            before = after;
        }
    });
    rx
}

pub(crate) fn identity(path: &Path) -> Option<String> {
    volume(path)
        .filter(|v| v.root != Path::new("/"))
        .and_then(|v| v.uuid)
}

/// A mount path alone is not authorization to index a replacement device.
pub(crate) fn matches(path: &Path, expected: Option<&String>) -> bool {
    match expected {
        Some(id) => identity(path).as_ref() == Some(id),
        None => !path.starts_with("/Volumes") && identity(path).is_none(),
    }
}

/// Recheck listing permission before publishing cached results. In particular, a
/// write-only Drop Box may accept a known file without permitting name discovery.
pub(crate) fn readable_hits(
    mut hits: Vec<arke_core::index::IndexHit>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Vec<arke_core::index::IndexHit> {
    let mut parents = std::collections::HashMap::new();
    hits.retain(|hit| {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return false;
        }
        let Some(parent) = hit.path.parent() else {
            return false;
        };
        *parents
            .entry(parent.to_path_buf())
            .or_insert_with(|| std::fs::read_dir(parent).is_ok())
            && std::fs::symlink_metadata(&hit.path).is_ok()
    });
    hits
}

/// A background Mac window can have a paused display link. Commit the sidebar
/// and accessibility tree after the worker replies even without keyboard input.
pub(crate) fn refresh_after_mount(cx: &mut gpui::App) {
    use gpui::AppContext as _;
    cx.spawn(async move |cx| {
        for wait in [100, 400] {
            cx.background_executor()
                .timer(Duration::from_millis(wait))
                .await;
            cx.update(|cx| {
                for handle in cx.windows() {
                    if handle.downcast::<crate::workspace::Workspace>().is_some() {
                        let _ = cx.update_window(handle, |_, window, cx| {
                            window.refresh();
                            window.draw(cx).clear(cx);
                            window.request_present();
                        });
                    }
                }
            });
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn same_name_replacement_and_rename_are_distinct() {
        let a = Volume {
            root: "/Volumes/Camera".into(),
            uuid: Some("a".into()),
            label: "Camera".into(),
            remote: false,
            internal: false,
            readonly: false,
            ejectable: true,
            space: None,
        };
        let b = Volume {
            uuid: Some("b".into()),
            ..a.clone()
        };
        let renamed = Volume {
            root: "/Volumes/Renamed".into(),
            ..a.clone()
        };
        // Two copies of one disk image can have identical filesystem UUIDs.
        assert_eq!(
            changes(&[a.clone(), renamed.clone()], &[renamed.clone()]),
            [DriveEvent::Leaving(a.root.clone()), DriveEvent::Changed]
        );
        assert_eq!(
            changes(&[a.clone()], &[b]),
            [DriveEvent::Leaving(a.root.clone()), DriveEvent::Changed]
        );
        assert_eq!(
            changes(&[a.clone()], &[renamed.clone()]),
            [
                DriveEvent::Renamed {
                    from: a.root.clone(),
                    to: renamed.root
                },
                DriveEvent::Changed
            ]
        );
        assert!(!matches(Path::new("/Volumes/Missing-Arke-test"), None));
        assert!(!ejectable(Path::new("/")));
        assert!(eject(Path::new("/")).is_err());
        assert_eq!(
            arke_core::watches::volume_key(Path::new("/Volumes/A Disk/folder")),
            Some("/Volumes/A Disk".into())
        );
        assert_ne!(
            arke_core::watches::volume_key(Path::new("/Volumes/A Disk")),
            arke_core::watches::volume_key(Path::new("/Volumes/A Disk 2"))
        );
    }

    #[test]
    fn shared_rows_follow_settings() {
        let places = crate::platform::macos::places();
        let mut prefs = crate::settings::Settings::default();
        let shared = Path::new("/Users/Shared");
        let public = crate::paths::home().join("Public");
        assert!(places.iter().any(|p| p.path == shared));
        assert!(places.iter().any(|p| p.path == public));
        assert!(!prefs.is_place_hidden(shared));
        prefs.mac_shared = false;
        prefs.mac_external = false;
        assert!(prefs.is_place_hidden(shared));
        assert!(prefs.is_place_hidden(&public));
        assert!(prefs.is_place_hidden(Path::new("/Volumes/USB")));
        assert!(!prefs.is_place_hidden(Path::new("/")));
    }

    #[test]
    fn write_only_drop_box_hides_cached_hits() {
        use arke_core::Fs;
        use arke_core::index_service::IndexService;
        use std::sync::atomic::AtomicBool;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let drop_box = root.join("Drop Box");
        fs::create_dir(&drop_box).unwrap();
        fs::write(drop_box.join("document.txt"), "fixture").unwrap();
        let opts = crate::global_search::local_index_options(
            vec![root],
            vec![],
            None,
            None,
            Arc::new(|| true),
            false,
            vec![],
            Default::default(),
        );
        let svc = IndexService::start(Arc::new(arke_core::fs::RealFs), opts, || {});
        let start = std::time::Instant::now();
        while svc.status().count.is_none() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
        }
        let hits = svc.search("document", Default::default(), 10, false);
        let cancel = AtomicBool::new(false);
        assert_eq!(readable_hits(hits.clone(), &cancel).len(), 1);
        fs::set_permissions(&drop_box, fs::Permissions::from_mode(0o300)).unwrap();
        let blocked = arke_core::fs::RealFs
            .read_dir(&drop_box)
            .err()
            .map(|e| e.kind());
        let visible = readable_hits(hits.clone(), &cancel);
        fs::set_permissions(&drop_box, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(blocked, Some(std::io::ErrorKind::PermissionDenied));
        assert!(visible.is_empty());
        assert_eq!(readable_hits(hits, &cancel).len(), 1);
    }
}

/// Opt-in integration test. Only touches the uniquely named disk image created here.
#[cfg(test)]
#[test]
#[ignore = "mounts a disposable macOS disk image"]
fn eject_disposable_image() {
    use std::process::Command;
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("volume.dmg");
    let name = format!("ArkeTest-{}", std::process::id());
    let root = Path::new("/Volumes").join(&name);
    assert!(!root.exists());
    assert!(
        Command::new("/usr/bin/hdiutil")
            .args([
                "create", "-size", "32m", "-fs", "HFS+", "-volname", &name, "-type", "UDIF"
            ])
            .arg(&image)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("/usr/bin/hdiutil")
            .args(["attach", "-readonly", "-noautoopen"])
            .arg(&image)
            .status()
            .unwrap()
            .success()
    );
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            if self.0.exists() {
                let _ = Command::new("/usr/bin/hdiutil")
                    .arg("detach")
                    .arg(&self.0)
                    .status();
            }
        }
    }
    let _guard = Cleanup(root.clone());
    *VOLUMES.write() = Some(discover().unwrap().into());
    let v = volume(&root).unwrap();
    assert_eq!(v.root, root);
    assert!(v.readonly && v.ejectable && !v.remote && v.space.is_some());
    assert!(matches(&root, v.uuid.as_ref()));
    assert!(!matches(&root, Some(&"replacement".to_string())));
    eject(&root).unwrap();
    assert!(!root.exists());
}
