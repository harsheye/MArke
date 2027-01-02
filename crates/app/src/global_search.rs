// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Weak;
use std::sync::atomic::{AtomicBool, Ordering};

use arke_core::Fs;
use arke_core::index::{IndexHit, ItemSink, RootDrive};
use arke_core::index_query::{self as iq, BestBy, NameMatch, Wanted};
use arke_core::index_service::{IndexOptions, IndexService, IndexSet, IndexStatus, OpenSearches};
use arke_core::journal::Journal;
use gpui::{App, AppContext, Context, Entity, Global, Subscription, Task};

use crate::settings::SettingsStore;
use crate::shell::{PlaceKind, Shell};

const FRECENT_MAX: usize = 32;

fn rank_signals(
    history: Option<Arc<arke_core::frecency::FrecencySnapshot>>,
) -> arke_core::rank::RankSignals {
    static FOLDERS: std::sync::OnceLock<(Option<PathBuf>, Vec<PathBuf>)> =
        std::sync::OnceLock::new();
    let (home, system) = FOLDERS.get_or_init(|| {
        #[cfg(target_os = "macos")]
        {
            let home = crate::paths::home();
            let system = vec![
                home.join("Library"),
                PathBuf::from("/Library"),
                PathBuf::from("/System"),
                PathBuf::from("/Applications"),
            ];
            (Some(home), system)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
            let home = var("USERPROFILE");
            let mut system: Vec<PathBuf> = [
                "SystemRoot",
                "ProgramFiles",
                "ProgramFiles(x86)",
                "ProgramData",
            ]
            .into_iter()
            .filter_map(var)
            .collect();
            if let Some(home) = &home {
                system.push(home.join("AppData"));
            }
            (home, system)
        }
    });
    arke_core::rank::RankSignals::new(history, home.as_deref(), system)
}

#[derive(Clone)]
pub(crate) enum Roots {
    LocalDrives,
    #[cfg_attr(
        not(any(test, target_os = "macos")),
        expect(dead_code, reason = "only tests use fixed roots")
    )]
    Fixed(Vec<PathBuf>),
}

const NET_MAX_ITEMS: usize = 2_000_000;
const NET_THREADS: usize = 8;

static NET_SERVICES: parking_lot::RwLock<Vec<Arc<IndexService>>> =
    parking_lot::RwLock::new(Vec::new());

static LOCAL_SERVICE: parking_lot::RwLock<Weak<IndexSet>> = parking_lot::RwLock::new(Weak::new());
#[cfg(target_os = "macos")]
static MAC_SCOPE: parking_lot::RwLock<Option<crate::platform::macos::spotlight::Scope>> =
    parking_lot::RwLock::new(None);

pub(crate) fn indexed_tree(
    dir: &std::path::Path,
    show_hidden: bool,
    cancel: &AtomicBool,
    found: &mut ItemSink<'_>,
) -> Option<arke_core::index::IndexedTree> {
    let services = NET_SERVICES.read().clone();
    let mut handed = false;
    for service in services {
        let tree = service.items_under(dir, show_hidden, cancel, &mut |item| {
            handed = true;
            found(item)
        });
        if tree.is_some() || handed {
            return tree;
        }
    }
    let local = LOCAL_SERVICE.read().upgrade()?;
    local.items_under(dir, show_hidden, cancel, found)
}

pub(crate) struct NetIndex {
    pub(crate) root: PathBuf,
    service: Option<Arc<IndexService>>,
    pub(crate) status: IndexStatus,
    pub(crate) offline: bool,
    pub(crate) awake: bool,
    worker: Option<Task<()>>,
}

pub(crate) struct GlobalSearch {
    pub(crate) net: Vec<NetIndex>,
    skip_build_dirs: bool,
    mac_folders: Vec<PathBuf>,
    pub(crate) unavailable_folders: Vec<PathBuf>,
    mac_bookmarks: std::collections::BTreeMap<PathBuf, String>,
    mac_ids: std::collections::BTreeMap<PathBuf, String>,
    pub(crate) revision: u64,
    local_revision: u64,
    skipped_drives: Vec<PathBuf>,
    excluded: Vec<PathBuf>,
    added_back: Vec<String>,
    fs: Arc<dyn Fs>,
    shell: Arc<dyn Shell>,
    roots: Roots,
    cache: Option<PathBuf>,
    enabled: bool,
    service: Option<Arc<IndexSet>>,
    searches: Arc<OpenSearches>,
    pub(crate) status: IndexStatus,
    pub(crate) service_installed: Option<bool>,
    pub(crate) service_outdated: Option<String>,
    pub(crate) service_busy: bool,
    _settings: Subscription,
    _quit: Subscription,
    worker: Option<Task<()>>,
}

struct GlobalSearchHandle(Entity<GlobalSearch>);

impl Global for GlobalSearchHandle {}

impl GlobalSearch {
    pub(crate) fn init(
        fs: Arc<dyn Fs>,
        shell: Arc<dyn Shell>,
        roots: Roots,
        cache: Option<PathBuf>,
        cx: &mut App,
    ) -> Entity<Self> {
        if let Some(handle) = cx.try_global::<GlobalSearchHandle>() {
            return handle.0.clone();
        }
        let settings = SettingsStore::global(cx);
        let entity = cx.new(|cx| {
            let sub = cx.observe(&settings, |this: &mut Self, _, cx| this.sync(cx));
            let mut this = Self {
                net: Vec::new(),
                skip_build_dirs: SettingsStore::global(cx)
                    .read(cx)
                    .settings
                    .search_skip_build_dirs,
                mac_folders: Vec::new(),
                unavailable_folders: Vec::new(),
                mac_bookmarks: Default::default(),
                mac_ids: Default::default(),
                revision: 0,
                local_revision: 0,
                skipped_drives: SettingsStore::global(cx)
                    .read(cx)
                    .settings
                    .search_skipped_drives
                    .clone(),
                excluded: SettingsStore::global(cx)
                    .read(cx)
                    .settings
                    .search_excluded
                    .clone(),
                added_back: SettingsStore::global(cx)
                    .read(cx)
                    .settings
                    .search_defaults_added_back
                    .clone(),
                fs,
                shell,
                roots,
                cache,
                enabled: false,
                service: None,
                searches: Arc::default(),
                status: IndexStatus::default(),
                service_installed: None,
                service_outdated: None,
                service_busy: false,
                _settings: sub,
                _quit: cx.on_app_quit(Self::save_before_quit),
                worker: None,
            };
            this.sync(cx);
            this
        });
        cx.set_global(GlobalSearchHandle(entity.clone()));
        entity
    }

    fn save_before_quit(&mut self, cx: &mut Context<Self>) -> impl Future<Output = ()> + use<> {
        let local = self.service.clone();
        let services: Vec<Arc<IndexService>> = self
            .net
            .iter()
            .filter_map(|n| n.service.as_ref())
            .cloned()
            .collect();
        let background = cx.background_executor().clone();
        async move {
            if local.is_none() && services.is_empty() {
                return;
            }
            background
                .spawn(async move {
                    if let Some(local) = local {
                        local.save_changes();
                    }
                    for service in services {
                        service.save_changes();
                    }
                })
                .await;
        }
    }

    pub(crate) fn global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<GlobalSearchHandle>().map(|h| h.0.clone())
    }

    pub(crate) const fn enabled(&self) -> bool {
        self.enabled
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn needs_folders(cx: &App) -> bool {
        Self::global(cx).is_some_and(|g| {
            let g = g.read(cx);
            matches!(g.roots, Roots::LocalDrives) && g.mac_folders.is_empty()
        })
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn choose_home(cx: &mut App) {
        use crate::platform::macos::access;
        cx.spawn(async move |cx| {
            let folders = cx
                .background_executor()
                .spawn(async move { access::prepare(vec![crate::platform::paths::home()]) })
                .await;
            cx.update(|cx| {
                SettingsStore::global(cx).update(cx, |store, cx| {
                    store.update(|s| access::configure(s, folders, true), cx);
                });
            });
        })
        .detach();
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn choose_folders(cx: &mut App) {
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Index folders".into()),
        });
        cx.spawn(async move |cx| {
            let Ok(Ok(Some(paths))) = picker.await else {
                return;
            };
            let chosen = cx
                .background_executor()
                .spawn(async move { crate::platform::macos::access::prepare(paths) })
                .await;
            if chosen.is_empty() {
                return;
            }
            cx.update(|cx| {
                SettingsStore::global(cx).update(cx, |store, cx| {
                    store.update(|s| crate::platform::macos::access::include(s, chosen), cx)
                })
            });
        })
        .detach();
    }
    pub(crate) const fn searches(&self) -> &Arc<OpenSearches> {
        &self.searches
    }

    pub(crate) fn enable(cx: &mut App) {
        SettingsStore::global(cx).update(cx, |s, cx| s.update(|st| st.global_search = true, cx));
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let store = SettingsStore::global(cx).read(cx);
        let settings = &store.settings;
        let want = settings.global_search;
        let skip = settings.search_skip_build_dirs;
        crate::search_history::publish_used(settings.search_history);
        let scope = (
            settings.search_skipped_drives.clone(),
            #[cfg(target_os = "macos")]
            crate::platform::macos::access::exclusions(&settings),
            #[cfg(not(target_os = "macos"))]
            settings.search_excluded.clone(),
        );
        let want_net = if want
            && !(cfg!(target_os = "macos") && matches!(self.roots, Roots::LocalDrives))
        {
            let real = matches!(self.roots, Roots::LocalDrives);
            let drives = if real {
                crate::platform::sys::network_drive_roots()
            } else {
                Vec::new()
            };
            one_walk_per_share(
                settings.searched_network(&drives, &store.state.get().net_places, network_target),
                |root| {
                    use arke_core::net::NetProbe as _;
                    real.then(|| crate::platform::sys::SystemNetProbe.unc(root))
                        .flatten()
                },
            )
        } else {
            Vec::new()
        };
        let folders_changed = cfg!(target_os = "macos")
            && matches!(self.roots, Roots::LocalDrives)
            && (self.mac_folders != settings.mac_search_folders
                || self.mac_bookmarks != settings.mac_folder_bookmarks
                || self.mac_ids != settings.mac_volume_ids);
        if folders_changed {
            self.mac_folders.clone_from(&settings.mac_search_folders);
            self.mac_bookmarks
                .clone_from(&settings.mac_folder_bookmarks);
            self.mac_ids.clone_from(&settings.mac_volume_ids);
        }
        let same_drives =
            !folders_changed && skip == self.skip_build_dirs && scope.0 == self.skipped_drives;
        let added_back = settings.search_defaults_added_back.clone();
        if added_back != self.added_back {
            if same_drives && let Some(service) = &self.service {
                service.set_defaults_added_back(&added_back);
            }
            self.added_back = added_back;
        }
        if same_drives
            && !cfg!(target_os = "macos")
            && scope.1 != self.excluded
            && let Some(service) = &self.service
        {
            self.excluded = scope.1;
            service.set_excluded(self.excluded.clone());
        } else if !same_drives || scope.1 != self.excluded {
            self.skip_build_dirs = skip;
            (self.skipped_drives, self.excluded) = scope;
            self.net.clear();
            if self.enabled {
                self.service = None;
                self.worker = None;
                self.status = IndexStatus::default();
                self.publish_services();
                self.searches.all_changed();
                self.revision = self.revision.wrapping_add(1);
                cx.notify();
                if want {
                    self.start(cx);
                }
            }
        }
        self.sync_net(&want_net, cx);
        if want == self.enabled {
            return;
        }
        self.enabled = want;
        self.revision = self.revision.wrapping_add(1);
        self.service = None;
        self.worker = None;
        self.status = IndexStatus::default();
        self.publish_services();
        if want {
            self.start(cx);
        } else {
            self.searches.all_changed();
        }
        cx.notify();
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.unavailable_folders.clear();
        let fs = Arc::clone(&self.fs);
        let shell = Arc::clone(&self.shell);
        #[cfg(target_os = "macos")]
        let (ids, bookmarks) = (self.mac_ids.clone(), self.mac_bookmarks.clone());
        let roots = self.roots.clone();
        let real = matches!(roots, Roots::LocalDrives);
        #[cfg(target_os = "macos")]
        let roots = if real {
            if self.mac_folders.is_empty() {
                return;
            }
            Roots::Fixed(self.mac_folders.clone())
        } else {
            roots
        };
        let skip_build_dirs = self.skip_build_dirs;
        let skipped_drives = self.skipped_drives.clone();
        let excluded = self.excluded.clone();
        #[cfg(target_os = "macos")]
        let excluded = {
            let mut paths = excluded;
            if let Some(cache) = self.cache.as_deref().and_then(|p| p.parent())
                && real
                && self.mac_folders.iter().any(|r| cache.starts_with(r))
            {
                paths.push(cache.to_owned());
            }
            paths
        };
        let added_back = self.added_back.clone();
        let cache = self.cache.clone();
        let searches = Arc::clone(&self.searches);
        let (changed_tx, changed_rx) = flume::unbounded::<()>();
        let started = crate::ask::on_thread("index-roots", move || {
            let installed = matches!(roots, Roots::LocalDrives)
                && crate::platform::sys::search_service_installed();
            let outdated = installed
                .then(|| service_outdated(crate::platform::sys::search_service_version()))
                .flatten();
            let roots = match roots {
                Roots::Fixed(roots) => roots,
                Roots::LocalDrives => local_drives(shell.as_ref()),
            };
            let roots = without_skipped(roots, &skipped_drives);
            #[cfg(target_os = "macos")]
            let (roots, unavailable) = if real {
                use crate::platform::macos::{access, volumes};
                let _ = volumes::snapshot();
                roots.into_iter().partition::<Vec<_>, _>(|root| {
                    volumes::matches(root, ids.get(root))
                        && bookmarks
                            .get(root)
                            .is_none_or(|data| access::restore(root, data))
                        && std::fs::read_dir(root).is_ok()
                })
            } else {
                (roots, Vec::new())
            };
            #[cfg(not(target_os = "macos"))]
            let unavailable = Vec::new();
            log::info!("global search index roots: {roots:?}");
            let drives = if real {
                root_drives(&roots, crate::platform::sys::drive_seeks, |root| {
                    shell.drive_key(root)
                })
            } else {
                Vec::new()
            };
            let options = IndexOptions {
                searches,
                ..local_index_options(
                    roots,
                    drives,
                    cache,
                    installed.then(|| {
                        Arc::new(crate::platform::sys::SearchServiceJournal::new())
                            as Arc<dyn Journal>
                    }),
                    can_build(real),
                    skip_build_dirs,
                    excluded,
                    default_exclusions(real, &added_back),
                )
            };
            let service = IndexSet::start(fs, options, move || {
                let _ = changed_tx.send(());
            });
            (Arc::new(service), installed, outdated, unavailable)
        });
        self.worker = Some(cx.spawn(async move |this, cx| {
            let Some((service, installed, outdated, unavailable)) = started.await else {
                return;
            };
            let stored = this.update(cx, |this, cx| {
                this.joined(service.status());
                this.service = Some(service);
                this.unavailable_folders = unavailable;
                this.local_revision = 0;
                cx.notify();
                this.service_installed =
                    (cfg!(windows) || cfg!(target_os = "linux")).then_some(installed);
                this.service_outdated = outdated;
                this.refresh_status(cx);
            });
            if stored.is_err() {
                return;
            }
            while changed_rx.recv_async().await.is_ok() {
                while changed_rx.try_recv().is_ok() {}
                if this.update(cx, Self::refresh_status).is_err() {
                    return;
                }
            }
        }));
    }

    fn joined(&self, status: IndexStatus) {
        if status.count.is_some() {
            self.searches.all_changed();
        }
    }

    fn sync_net(&mut self, want: &[PathBuf], cx: &mut Context<Self>) {
        let before = self.net.len();
        self.net.retain(|n| want.contains(&n.root));
        let mut changed = before != self.net.len();
        if changed {
            self.searches.all_changed();
        }
        for root in want {
            if !self.net.iter().any(|n| n.root == *root) {
                self.net.push(NetIndex {
                    root: root.clone(),
                    service: None,
                    status: IndexStatus::default(),
                    offline: false,
                    awake: !matches!(self.roots, Roots::LocalDrives),
                    worker: None,
                });
                self.start_net(root.clone(), cx);
                changed = true;
            }
        }
        self.publish_services();
        if changed {
            cx.notify();
        }
    }

    fn publish_services(&self) {
        *NET_SERVICES.write() = self.net.iter().filter_map(|n| n.service.clone()).collect();
        *LOCAL_SERVICE.write() = self.service.as_ref().map_or_default(Arc::downgrade);
        #[cfg(target_os = "macos")]
        {
            let mut excluded = self.excluded.clone();
            if let Some(cache) = self.cache.as_deref().and_then(|p| p.parent()) {
                excluded.push(cache.to_owned());
            }
            *MAC_SCOPE.write() = Some(crate::platform::macos::spotlight::Scope {
                roots: without_skipped(self.mac_folders.clone(), &self.skipped_drives)
                    .into_iter()
                    .filter(|p| !self.unavailable_folders.contains(p))
                    .collect(),
                ids: self.mac_ids.clone(),
                rules: arke_core::index::BuildRules {
                    excluded,
                    skip_build_dirs: self.skip_build_dirs,
                    ..Default::default()
                },
            });
        }
    }

    fn start_net(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        let fs = Arc::clone(&self.fs);
        let real = matches!(self.roots, Roots::LocalDrives);
        let awake = self.net.iter().any(|n| n.root == root && n.awake);
        let skip_build_dirs = self.skip_build_dirs;
        let cache_dir = self
            .cache
            .as_ref()
            .and_then(|c| c.parent())
            .map(std::path::Path::to_path_buf);
        let searches = Arc::clone(&self.searches);
        let (changed_tx, changed_rx) = flume::unbounded::<()>();
        let key = root.clone();
        let started = crate::ask::on_thread("index-net", move || {
            let online = awake && (!real || reachable(&root));
            log::info!(
                "global search: network location {} ({})",
                root.display(),
                match (awake, online) {
                    (false, _) => "not opened yet, using last cache",
                    (true, true) => "reachable",
                    (true, false) => "unreachable, using last cache",
                }
            );
            let target = real
                .then(|| {
                    use arke_core::net::NetProbe as _;
                    crate::platform::sys::SystemNetProbe.unc(&root)
                })
                .flatten();
            let cache = cache_dir.map(|dir| dir.join(net_cache_name(&root, target.as_deref())));
            let options = IndexOptions {
                roots: vec![root],
                drives: Vec::new(),
                cache,
                threads: NET_THREADS,
                thread_init: Arc::new(crate::platform::sys::lower_io_priority),
                refresh_after: std::time::Duration::from_hours(24),
                journal: None,
                can_build: can_build(real),
                skip_build_dirs,
                passive: !online,
                excluded: Vec::new(),
                defaults: arke_core::index::DefaultExclusions::default(),
                max_items: Some(NET_MAX_ITEMS),
                incremental: true,
                private_bytes,
                searches,
            };
            let service = IndexService::start(fs, options, move || {
                let _ = changed_tx.send(());
            });
            (Arc::new(service), awake && !online)
        });
        let slot = key.clone();
        let worker = cx.spawn(async move |this, cx| {
            let Some((service, offline)) = started.await else {
                return;
            };
            let key2 = key.clone();
            let stored = this.update(cx, move |this, cx| {
                this.joined(service.status());
                if let Some(net) = this.net.iter_mut().find(|n| n.root == key2) {
                    net.service = Some(service);
                    net.offline = offline;
                }
                this.refresh_status(cx);
            });
            if stored.is_err() {
                return;
            }
            while changed_rx.recv_async().await.is_ok() {
                while changed_rx.try_recv().is_ok() {}
                if this.update(cx, Self::refresh_status).is_err() {
                    return;
                }
            }
        });
        if let Some(net) = self.net.iter_mut().find(|n| n.root == slot) {
            net.worker = Some(worker);
        }
    }

    pub(crate) fn wake(path: &std::path::Path, cx: &mut App) {
        let Some(global) = Self::global(cx) else {
            return;
        };
        let sleeping: Vec<PathBuf> = global
            .read(cx)
            .net
            .iter()
            .filter(|n| !n.awake && arke_core::path::is_within(path, &n.root))
            .map(|n| n.root.clone())
            .collect();
        if sleeping.is_empty() {
            return;
        }
        global.update(cx, |this, cx| {
            for root in sleeping {
                if let Some(net) = this.net.iter_mut().find(|n| n.root == root) {
                    log::info!("global search: {} opened, updating index", root.display());
                    net.awake = true;
                    net.service = None;
                    net.worker = None;
                    net.offline = false;
                    this.start_net(root, cx);
                }
            }
            this.publish_services();
            cx.notify();
        });
    }

    pub(crate) fn recheck_network(&mut self, cx: &mut Context<Self>) {
        let offline: Vec<PathBuf> = self
            .net
            .iter()
            .filter(|n| n.offline && n.service.is_some())
            .map(|n| n.root.clone())
            .collect();
        if offline.is_empty() {
            return;
        }
        let back = crate::ask::on_thread("index-net-recheck", move || {
            offline
                .into_iter()
                .filter(|r| reachable(r))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let Some(back) = back.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                for root in back {
                    if let Some(net) = this.net.iter_mut().find(|n| n.root == root) {
                        net.service = None;
                        net.worker = None;
                        net.offline = false;
                        this.start_net(root, cx);
                    }
                }
                this.publish_services();
            });
        })
        .detach();
    }

    fn refresh_status(&mut self, cx: &mut Context<Self>) {
        self.publish_services();
        for net in &mut self.net {
            let status = net.service.as_ref().map_or_default(|s| s.status());
            if status != net.status {
                net.status = status;
                cx.notify();
            }
        }
        let revision = self.service.as_ref().map_or(0, |s| s.revision());
        if revision != self.local_revision {
            self.local_revision = revision;
            self.revision = self.revision.wrapping_add(1);
            cx.notify();
        }
        let status = self.service.as_ref().map_or_default(|s| s.status());
        if status != self.status {
            self.status = status;
            cx.notify();
        }
    }

    pub(crate) fn local_service(cx: &App) -> Option<Arc<IndexSet>> {
        Self::global(cx).and_then(|g| g.read(cx).service.clone())
    }

    pub(crate) fn search(
        &self,
        query: String,
        limit: usize,
        similar: bool,
        best: BestBy,
        cx: &App,
    ) -> Option<Task<Found>> {
        #[cfg(target_os = "macos")]
        let spotlight = {
            let input = query.trim();
            let explicit = input.strip_prefix("spotlight:");
            let term = explicit.unwrap_or(input).trim();
            let plain = term.chars().count() >= 3
                && term
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '_'))
                && !iq::has_filter_syntax(term);
            (explicit.is_some() || plain).then(|| {
                let mut excluded = self.excluded.clone();
                if let Some(cache) = self.cache.as_deref().and_then(|p| p.parent()) {
                    excluded.push(cache.to_owned());
                }
                let scope = crate::platform::macos::spotlight::Scope {
                    roots: without_skipped(self.mac_folders.clone(), &self.skipped_drives)
                        .into_iter()
                        .filter(|p| !self.unavailable_folders.contains(p))
                        .collect(),
                    ids: self.mac_ids.clone(),
                    rules: arke_core::index::BuildRules {
                        excluded,
                        skip_build_dirs: self.skip_build_dirs,
                        ..Default::default()
                    },
                };
                (scope, term.to_owned(), explicit.is_some())
            })
        };
        let service = self.service.clone()?;
        let net: Vec<Arc<IndexService>> =
            self.net.iter().filter_map(|n| n.service.clone()).collect();
        let history = crate::search_history::SearchHistory::snapshot_for_search(cx);
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let found = crate::ask::on_thread("global-search", move || {
            #[cfg(target_os = "macos")]
            let mut spotlight = spotlight;
            #[cfg(target_os = "macos")]
            if let Some((scope, term, true)) = &mut spotlight {
                let mut found = Found::default();
                scope.supplement(term, &mut found, limit, &flag);
                return Some(found);
            }
            let found = query_indexes(
                &Indexes {
                    local: &service,
                    net: &net,
                    history,
                },
                &query,
                limit,
                similar,
                best,
                flag.as_ref(),
            )?;
            #[cfg(target_os = "macos")]
            let found = {
                let mut found = found;
                if let Some((scope, term, _)) = &mut spotlight {
                    scope.supplement(term, &mut found, limit, &flag);
                }
                if found.exact.len() < limit
                    && let Some(mut scope) = MAC_SCOPE.read().clone()
                {
                    scope.supplement_live(&query, &mut found, limit, &flag);
                }
                found
            };
            Some(found)
        });
        Some(cx.background_executor().spawn(async move {
            let _cancel_on_drop = CancelOnDrop(cancel);
            found.await.flatten().unwrap_or_default()
        }))
    }

    pub(crate) fn set_service(&mut self, install: bool, cx: &mut Context<Self>) {
        if self.service_busy || crate::paths::is_portable() || service_from_config() {
            return;
        }
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        self.service_busy = true;
        cx.notify();
        let set_up = crate::ask::on_thread("index-service-setup", move || {
            let args = if install {
                let Some(user) = crate::platform::sys::search_service_user() else {
                    return false;
                };
                format!("--indexd install --user {user}")
            } else {
                "--indexd uninstall".to_string()
            };
            match crate::platform::sys::run_elevated(&exe, &args) {
                Ok(0) => true,
                Ok(code) => {
                    log::warn!(
                        "background service {} failed (exit code {code})",
                        if install { "install" } else { "removal" }
                    );
                    false
                }
                Err(err) => {
                    log::info!(
                        "background service {} not done: {err}",
                        if install { "install" } else { "removal" }
                    );
                    false
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let ok = set_up.await.unwrap_or(false);
            let _ = this.update(cx, |this, cx| {
                this.service_busy = false;
                if ok && this.enabled {
                    this.service = None;
                    this.worker = None;
                    this.status = IndexStatus::default();
                    this.publish_services();
                    this.start(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn rebuild(&self) {
        if let Some(service) = &self.service {
            service.rebuild();
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn mounts_changed(&mut self, cx: &mut Context<Self>) {
        if self.enabled
            && self
                .mac_folders
                .iter()
                .any(|p| p.starts_with("/Volumes") || self.mac_ids.contains_key(p))
        {
            self.worker = None;
            self.service = None;
            self.status = IndexStatus::default();
            self.publish_services();
            self.revision = self.revision.wrapping_add(1);
            cx.notify();
            self.start(cx);
        } else {
            self.drives_changed();
        }
    }

    pub(crate) fn drives_changed(&self) {
        if let Some(service) = &self.service {
            service.drives_changed();
        }
    }
}

pub(crate) fn service_from_config() -> bool {
    static FROM_CONFIG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FROM_CONFIG.get_or_init(crate::platform::sys::search_service_from_config)
}

const MIN_SERVICE_VERSION: (u64, u64, u64) = (0, 12, 0);

fn version_core(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.trim().split('-').next()?.split('.');
    let mut next = || parts.next()?.parse::<u64>().ok();
    Some((next()?, next()?, next()?))
}

fn service_adequate(installed: &str, this_arke: &str, minimum: (u64, u64, u64)) -> bool {
    if installed == this_arke {
        return true;
    }
    version_core(installed).is_some_and(|v| v >= minimum)
}

fn service_outdated(installed: Option<String>) -> Option<String> {
    match installed {
        Some(v) if service_adequate(&v, crate::build_info::VERSION, MIN_SERVICE_VERSION) => None,
        Some(v) => {
            log::info!(
                "search service is version {v}, too old for Arke {}: Settings › Search offers to \
                 update it",
                crate::build_info::VERSION
            );
            Some(v)
        }
        None => {
            log::info!(
                "search service program has no readable version; Settings offers to update it"
            );
            Some(String::from("?"))
        }
    }
}

#[derive(Default)]
pub(crate) struct Found {
    pub(crate) exact: Vec<IndexHit>,
    pub(crate) similar: Option<Vec<IndexHit>>,
}

struct Indexes<'a> {
    local: &'a IndexSet,
    net: &'a [Arc<IndexService>],
    history: Option<Arc<arke_core::frecency::FrecencySnapshot>>,
}

fn query_indexes(
    indexes: &Indexes<'_>,
    query: &str,
    limit: usize,
    similar: bool,
    best: BestBy,
    cancel: &AtomicBool,
) -> Option<Found> {
    let Indexes {
        local: service,
        net,
        history,
    } = indexes;
    let signals = rank_signals(history.clone());
    let clock = crate::platform::sys::clock();
    let pass = |names: NameMatch| -> Option<Vec<IndexHit>> {
        let wanted = Wanted { names, best };
        let mut hits = service.search_until(query, clock, wanted, limit, false, cancel)?;
        for service in *net {
            hits.extend(service.search_until(query, clock, wanted, limit, false, cancel)?);
        }
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let extra = history
            .as_ref()
            .filter(|_| best == BestBy::Match)
            .map_or_else(Vec::new, |history| {
                service.frecent_hits(query, clock, names, false, history, FRECENT_MAX)
            });
        let parsed = iq::Query {
            names,
            best,
            ..iq::Query::parse(query, clock)
        };
        let merged = arke_core::rank::merge(hits, extra, &parsed, &signals, limit);
        #[cfg(target_os = "macos")]
        let merged = crate::platform::macos::volumes::readable_hits(merged, cancel);
        Some(merged)
    };
    let mut exact = pass(NameMatch::Exact)?;
    let parsed = iq::Query::parse(query, clock);
    #[cfg(all(target_os = "macos", marke_intents))]
    crate::platform::macos::intents::supplement_apps(&parsed, &mut exact, limit, cancel);
    #[cfg(target_os = "macos")]
    if parsed.folder_context.is_empty()
        && !parsed.has_filters()
        && !parsed.fuzzy
        && parsed.content.is_none()
        && exact.len() < limit
        && parsed.text.split_whitespace().count() >= 2
        && parsed
            .text
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
    {
        let scoped = format!("folder: {}", parsed.text);
        if !iq::Query::parse(&scoped, clock).folder_context.is_empty() {
            let extra = query_indexes(indexes, &scoped, limit, false, best, cancel)?;
            let mut seen: std::collections::HashSet<_> =
                exact.iter().map(|hit| hit.path.clone()).collect();
            exact.extend(
                extra
                    .exact
                    .into_iter()
                    .filter(|hit| seen.insert(hit.path.clone()))
                    .take(limit - exact.len()),
            );
        }
    }
    if !parsed.folder_context.is_empty() {
        exact.sort_by_cached_key(|hit| {
            let leaf = hit
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            let dependency = hit
                .path
                .components()
                .any(|part| part.as_os_str() == "node_modules");
            (
                !parsed.folder_context.contains(&leaf),
                dependency,
                hit.path.components().count(),
            )
        });
    }
    let wanted = (similar || exact.is_empty()) && iq::has_similar(&parsed.text);
    let similar = if wanted {
        Some(pass(NameMatch::Similar)?)
    } else {
        None
    };
    Some(Found { exact, similar })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotSearchable {
    Off,
    Building,
    Cancelled,
}

impl NotSearchable {
    pub(crate) const fn message(self) -> &'static str {
        match self {
            Self::Off => "the computer index is off",
            Self::Building => "the computer index is still being built",
            Self::Cancelled => "the search was stopped",
        }
    }
}

pub(crate) fn search_published(
    query: &str,
    limit: usize,
    cancel: &AtomicBool,
) -> Result<(Vec<IndexHit>, Option<usize>), NotSearchable> {
    let local = LOCAL_SERVICE.read().upgrade().ok_or(NotSearchable::Off)?;
    if local.status().count.is_none() {
        return Err(NotSearchable::Building);
    }
    let query = iq::without_content(query);
    let query = query.trim();
    if query.is_empty() {
        return Ok((Vec::new(), Some(0)));
    }
    let net = NET_SERVICES.read().clone();
    let indexes = Indexes {
        local: &local,
        net: &net,
        history: crate::search_history::published_for_search(),
    };
    #[cfg(not(target_os = "macos"))]
    {
        let mut hits = query_indexes(&indexes, query, limit + 1, false, BestBy::Match, cancel)
            .map(|found| found.exact)
            .ok_or(NotSearchable::Cancelled)?;
        if hits.len() <= limit {
            let total = hits.len();
            return Ok((hits, Some(total)));
        }
        hits.truncate(limit);
        let clock = crate::platform::sys::clock();
        let total = net
            .iter()
            .map(|service| service.count_until(query, clock, NameMatch::Exact, false, cancel))
            .chain([local.count_until(query, clock, NameMatch::Exact, false, cancel)])
            .sum::<Option<usize>>();
        Ok((hits, total))
    }
    #[cfg(target_os = "macos")]
    {
        let mut found = query_indexes(
            &indexes,
            query,
            limit.saturating_add(1),
            true,
            BestBy::default(),
            cancel,
        )
        .ok_or(NotSearchable::Cancelled)?;
        if found.exact.is_empty()
            && let Some(sim) = found.similar.take()
        {
            found.exact = sim;
        }
        #[cfg(target_os = "macos")]
        if found.exact.len() < limit
            && let Some(mut scope) = MAC_SCOPE.read().clone()
        {
            scope.supplement_live(query, &mut found, limit, cancel);
        }
        let total = found.exact.len();
        found.exact.truncate(limit);
        Ok((found.exact, (total <= limit).then_some(total)))
    }
}

struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn private_bytes() -> Option<u64> {
    let _ = crate::resource_growth::check();
    crate::platform::sys::memory_use().map(|(_, _, _, private)| private)
}

pub(crate) fn default_exclusions(
    real: bool,
    added_back: &[String],
) -> arke_core::index::DefaultExclusions {
    if !real {
        return arke_core::index::DefaultExclusions::default();
    }
    arke_core::index::DefaultExclusions::new(&known_folders(), added_back)
}

pub(crate) fn known_folders() -> arke_core::index::KnownFolders {
    arke_core::index::KnownFolders::of_this_user(arke_platform::paths::own_dirs())
}

pub(crate) fn local_index_options(
    roots: Vec<PathBuf>,
    drives: Vec<RootDrive>,
    cache: Option<PathBuf>,
    journal: Option<Arc<dyn Journal>>,
    can_build: Arc<dyn Fn() -> bool + Send + Sync>,
    skip_build_dirs: bool,
    excluded: Vec<PathBuf>,
    defaults: arke_core::index::DefaultExclusions,
) -> IndexOptions {
    let threads =
        (std::thread::available_parallelism().map_or(4, std::num::NonZero::get) / 2).clamp(1, 8);
    IndexOptions {
        roots,
        drives,
        cache,
        threads,
        thread_init: Arc::new(crate::platform::sys::lower_io_priority),
        refresh_after: std::time::Duration::from_hours(24),
        journal,
        can_build,
        skip_build_dirs,
        passive: false,
        excluded,
        defaults,
        max_items: None,
        incremental: false,
        private_bytes,
        searches: Arc::default(),
    }
}

pub(crate) fn root_drives(
    roots: &[PathBuf],
    seeks: impl Fn(&std::path::Path) -> bool,
    disk: impl Fn(&std::path::Path) -> String,
) -> Vec<RootDrive> {
    roots
        .iter()
        .map(|root| {
            if seeks(root) {
                RootDrive::Seeking(disk(root))
            } else {
                RootDrive::Parallel
            }
        })
        .collect()
}

pub(crate) fn without_skipped(roots: Vec<PathBuf>, skipped: &[PathBuf]) -> Vec<PathBuf> {
    roots
        .into_iter()
        .filter(|r| !skipped.iter().any(|s| arke_core::path::same(s, r)))
        .collect()
}

fn can_build(real: bool) -> Arc<dyn Fn() -> bool + Send + Sync> {
    if real {
        Arc::new(crate::platform::sys::background_work_ok)
    } else {
        Arc::new(|| true)
    }
}

fn reachable(root: &std::path::Path) -> bool {
    use arke_core::net::{NetProbe, Reach};
    let probe = crate::platform::sys::SystemNetProbe;
    let Some(server) = probe
        .unc(root)
        .and_then(|unc| arke_core::net::server_of(&unc))
    else {
        return true;
    };
    !arke_core::net::probe_trusted(&server)
        || !matches!(probe.reach(&server), Reach::Down | Reach::NoSuchHost)
}

fn net_cache_name(root: &std::path::Path, target: Option<&std::path::Path>) -> String {
    let hash = match target.filter(|t| !arke_core::path::same(t, root)) {
        Some(target) => fnv(&PathBuf::from(format!(
            "{}|{}",
            root.display(),
            target.display()
        ))),
        None => fnv(root),
    };
    format!("index-net-{hash:016x}.bin")
}

fn fnv(path: &std::path::Path) -> u64 {
    arke_core::hash::fnv1a(path.to_string_lossy().to_lowercase().as_bytes())
}

fn one_walk_per_share(
    roots: Vec<PathBuf>,
    unc: impl Fn(&std::path::Path) -> Option<PathBuf>,
) -> Vec<PathBuf> {
    let keys: Vec<String> = roots
        .iter()
        .map(|root| arke_core::path::key(&unc(root).unwrap_or_else(|| root.clone())))
        .collect();
    let covered = |i: usize| {
        keys.iter().enumerate().any(|(j, other)| {
            j != i
                && if other == &keys[i] {
                    j < i
                } else {
                    arke_core::path::key_within(&keys[i], other)
                }
        })
    };
    roots
        .into_iter()
        .enumerate()
        .filter(|&(i, ref root)| {
            let keep = !covered(i);
            if !keep {
                log::info!(
                    "global search: {} is already indexed through another location",
                    root.display()
                );
            }
            keep
        })
        .map(|(_, root)| root)
        .collect()
}

pub(crate) fn local_search_state(
    st: &crate::settings::Settings,
    path: &std::path::Path,
) -> Option<bool> {
    if !st.global_search || is_network_path(path) {
        return None;
    }
    let within = |root: &std::path::Path| arke_core::path::is_within(path, root);
    if st
        .search_excluded
        .iter()
        .any(|e| arke_core::path::same(e, path))
    {
        return Some(false);
    }
    let skipped = st.search_skipped_drives.iter().any(|d| within(d))
        || st.search_excluded.iter().any(|e| within(e));
    (!skipped).then_some(true)
}

pub(crate) fn toggle_local_exclusion(path: PathBuf, cx: &mut App) {
    SettingsStore::global(cx).update(cx, |s, cx| {
        s.update(
            |st| {
                let before = st.search_excluded.len();
                st.search_excluded
                    .retain(|e| !arke_core::path::same(e, &path));
                if st.search_excluded.len() == before {
                    st.search_excluded.push(path);
                }
            },
            cx,
        );
    });
}

pub(crate) fn local_drives(shell: &dyn Shell) -> Vec<PathBuf> {
    let roots: Vec<PathBuf> = shell
        .load_places()
        .into_iter()
        .filter(|p| matches!(p.kind, PlaceKind::Drive { remote: false, .. }))
        .map(|p| p.path)
        .filter(|p| {
            let fixed = shell.is_fixed_disk(p);
            if !fixed {
                log::info!(
                    "global search: {} is no fixed disk, not indexed",
                    p.display()
                );
            }
            fixed
        })
        .collect();
    #[cfg(target_os = "linux")]
    let roots = {
        let mut roots = roots;
        let more = crate::platform::sys::unlisted_fixed_roots(&roots);
        roots.extend(more);
        roots
    };
    distinct_volumes(roots, |root| {
        drive_of(root)
            .and_then(crate::platform::sys::dos_device)
            .map(|device| DriveTarget::parse(&device))
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DriveTarget {
    Volume(String),
    Folder(PathBuf),
}

impl DriveTarget {
    pub(crate) fn parse(device: &str) -> Self {
        match device.strip_prefix(r"\??\") {
            Some(folder) => Self::Folder(PathBuf::from(folder)),
            None => Self::Volume(device.to_ascii_lowercase()),
        }
    }
}

fn drive_of(path: &std::path::Path) -> Option<char> {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return None;
    };
    match prefix.kind() {
        Prefix::Disk(l) | Prefix::VerbatimDisk(l) => Some(char::from(l).to_ascii_uppercase()),
        _ => None,
    }
}

pub(crate) fn distinct_volumes(
    roots: Vec<PathBuf>,
    target: impl Fn(&std::path::Path) -> Option<DriveTarget>,
) -> Vec<PathBuf> {
    let targets: Vec<Option<DriveTarget>> = roots.iter().map(|r| target(r)).collect();
    let folder_of = |letter: char| {
        roots.iter().zip(&targets).find_map(|(r, t)| match t {
            Some(DriveTarget::Folder(f)) if drive_of(r) == Some(letter) => Some(f.clone()),
            _ => None,
        })
    };
    let resolve = |folder: &std::path::Path| {
        let mut folder = folder.to_path_buf();
        for _ in 0..8 {
            let Some(base) = drive_of(&folder).and_then(folder_of) else {
                break;
            };
            let rest: PathBuf = folder.components().skip(2).collect();
            folder = base.join(rest);
        }
        folder
    };
    let mut volumes: Vec<&str> = Vec::new();
    let mut kept = Vec::with_capacity(roots.len());
    for (root, t) in roots.iter().zip(&targets) {
        match t {
            Some(DriveTarget::Folder(folder)) => {
                let real = resolve(folder);
                let covered = roots.iter().zip(&targets).find(|(r, t)| {
                    !matches!(t, Some(DriveTarget::Folder(_)))
                        && arke_core::path::is_within(&real, r.as_path())
                });
                if let Some((other, _)) = covered {
                    log::info!(
                        "global search: {} is {} on {}, not indexed twice",
                        root.display(),
                        real.display(),
                        other.display()
                    );
                    continue;
                }
            }
            Some(DriveTarget::Volume(volume)) => {
                if volumes.contains(&volume.as_str()) {
                    log::info!(
                        "global search: {} is a volume already indexed, skipped",
                        root.display()
                    );
                    continue;
                }
                volumes.push(volume);
            }
            None => {}
        }
        kept.push(root.clone());
    }
    kept
}

pub(crate) fn default_cache_path() -> Option<PathBuf> {
    crate::paths::index_cache_file()
}

pub(crate) use crate::platform::sys::is_network_path;

pub(crate) fn is_searched(
    st: &crate::settings::Settings,
    shares: &[PathBuf],
    path: &std::path::Path,
) -> bool {
    st.search_network.iter().any(|p| p == path)
        || (auto_covered(st, shares, path) && !st.search_network_excluded.iter().any(|p| p == path))
}

fn auto_covered(
    st: &crate::settings::Settings,
    shares: &[PathBuf],
    path: &std::path::Path,
) -> bool {
    st.auto_covers(
        path,
        &crate::platform::sys::network_drive_roots(),
        shares,
        network_target,
    )
}

pub(crate) fn network_target(path: &std::path::Path) -> Option<PathBuf> {
    use arke_core::net::NetProbe as _;
    crate::platform::sys::SystemNetProbe.unc(path)
}

pub(crate) fn toggle_network(path: PathBuf, cx: &mut App) {
    SettingsStore::global(cx).update(cx, |s, cx| {
        let shares = s.state.get().net_places.clone();
        s.update(
            |st| {
                let auto = auto_covered(st, &shares, &path);
                if is_searched(st, &shares, &path) {
                    st.search_network.retain(|p| *p != path);
                    if auto && !st.search_network_excluded.contains(&path) {
                        st.search_network_excluded.push(path);
                    }
                } else {
                    st.search_network_excluded.retain(|p| *p != path);
                    if !auto && !st.search_network.contains(&path) {
                        st.search_network.push(path);
                    }
                    st.global_search = true;
                }
            },
            cx,
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_from_another_version_is_outdated() {
        assert_eq!(
            service_outdated(Some(crate::build_info::VERSION.to_owned())),
            None
        );
        assert_eq!(
            service_outdated(Some("0.0.1-test".to_owned())),
            Some("0.0.1-test".to_owned())
        );
        assert_eq!(service_outdated(None), Some("?".to_owned()));
    }

    #[test]
    fn a_service_new_enough_is_not_outdated_after_an_arke_update() {
        let min = (0, 12, 0);
        assert!(service_adequate("0.12.0", "0.12.3", min));
        assert!(service_adequate("0.12.1", "0.13.0", min));
        assert!(service_adequate("0.12.0-rc.1", "0.12.2", min));
        assert!(service_adequate("0.13.0-nightly.20261201", "0.12.2", min));
        assert!(service_adequate("0.11.2", "0.11.2", min), "same version");
        assert!(!service_adequate("0.11.2", "0.12.0", min));
        assert!(!service_adequate("0.9.10", "0.12.0", min));
        assert!(!service_adequate("garbage", "0.12.0", min));
        assert!(!service_adequate("", "0.12.0", min));
    }
    use std::path::Path;

    #[test]
    fn hard_disks_are_named_by_their_physical_disk() {
        let roots: Vec<PathBuf> = [r"C:\", r"D:\", r"E:\", r"F:\"]
            .into_iter()
            .map(PathBuf::from)
            .collect();
        let seeks = |root: &Path| !root.starts_with(r"C:\");
        let disk = |root: &Path| {
            assert!(!root.starts_with(r"C:\"), "the SSD isn't asked");
            if root.starts_with(r"F:\") {
                "disk2".to_owned()
            } else {
                "disk1".to_owned()
            }
        };
        assert_eq!(
            root_drives(&roots, seeks, disk),
            [
                RootDrive::Parallel,
                RootDrive::Seeking("disk1".into()),
                RootDrive::Seeking("disk1".into()),
                RootDrive::Seeking("disk2".into()),
            ]
        );
    }

    #[test]
    fn a_remapped_drive_letter_gets_its_own_cache() {
        let p = PathBuf::from;
        let x = p(r"X:\");
        let first = net_cache_name(&x, Some(&p(r"\\10.0.0.1\dad")));
        assert_ne!(first, net_cache_name(&x, Some(&p(r"\\10.0.0.2\other"))));
        assert_eq!(first, net_cache_name(&x, Some(&p(r"\\10.0.0.1\DAD"))));
        let share = p(r"\\nas\share");
        assert_eq!(
            net_cache_name(&share, Some(&share)),
            format!("index-net-{:016x}.bin", fnv(&share))
        );
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "UNC paths")]
    fn each_share_is_indexed_once() {
        let p = PathBuf::from;
        let unc = |root: &Path| {
            root.to_string_lossy()
                .starts_with("X:")
                .then(|| p(r"\\10.0.0.1\dad"))
        };
        let roots = vec![
            p(r"X:\"),
            p(r"\\10.0.0.1\DAD"),
            p(r"\\10.0.0.1\dad\Projects"),
            p(r"\\nas\other"),
            p(r"\\nas\other\"),
            p(r"\\nas\other2"),
        ];
        assert_eq!(
            one_walk_per_share(roots, unc),
            [p(r"X:\"), p(r"\\nas\other"), p(r"\\nas\other2")]
        );
        assert_eq!(
            one_walk_per_share(vec![p(r"\\nas\s\sub"), p(r"\\nas\s")], |_| None),
            [p(r"\\nas\s")]
        );
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "Windows folder names ignore case")]
    fn local_folders_can_be_excluded_only_where_they_were_excluded() {
        let p = PathBuf::from;
        let mut st = crate::settings::Settings {
            global_search: true,
            search_excluded: vec![p(r"C:\Games")],
            search_skipped_drives: vec![p(r"D:\")],
            ..crate::settings::Settings::default()
        };
        assert_eq!(local_search_state(&st, Path::new(r"C:\Work")), Some(true));
        assert_eq!(local_search_state(&st, Path::new(r"c:\games")), Some(false));
        assert_eq!(local_search_state(&st, Path::new(r"C:\Games\Steam")), None);
        assert_eq!(local_search_state(&st, Path::new(r"D:\Media")), None);
        assert_eq!(
            local_search_state(&st, Path::new(r"C:\GamesBackup")),
            Some(true)
        );
        st.global_search = false;
        assert_eq!(local_search_state(&st, Path::new(r"C:\Work")), None);
        assert!(arke_core::path::same(
            Path::new(r"C:\Games\"),
            Path::new(r"c:\GAMES")
        ));
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "Windows drive letters")]
    fn each_volume_is_indexed_once() {
        let p = PathBuf::from;
        let table = |root: &Path| {
            let device = match root.to_str()? {
                r"C:\" => r"\Device\HarddiskVolume3",
                r"D:\" => r"\Device\HarddiskVolume5",
                r"E:\" => r"\Device\HARDDISKVOLUME5",
                r"S:\" => r"\??\C:\Users\me\AppData\Local\Temp\Arke Demo",
                r"T:\" => r"\??\S:\nested",
                r"U:\" => r"\??\F:\Media",
                _ => return None,
            };
            Some(DriveTarget::parse(device))
        };
        let roots = ["C:\\", "D:\\", "E:\\", "S:\\", "T:\\", "U:\\", "V:\\"].map(p);
        assert_eq!(
            distinct_volumes(roots.to_vec(), table),
            ["C:\\", "D:\\", "U:\\", "V:\\"].map(p),
            "S: and T: are folders on C:, E: is D: again; U: and the unknown V: stay"
        );
        assert_eq!(
            distinct_volumes(["S:\\", "C:\\"].map(p).to_vec(), table),
            [p("C:\\")]
        );
        assert_eq!(
            DriveTarget::parse(r"\??\C:\Users"),
            DriveTarget::Folder(p(r"C:\Users"))
        );
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "the DOS device table is Windows only")]
    fn the_system_drive_is_a_volume() {
        let device = crate::platform::sys::dos_device('C').expect("C: exists");
        assert!(
            matches!(DriveTarget::parse(&device), DriveTarget::Volume(v) if v.starts_with(r"\device\")),
            "{device}"
        );
    }
}

#[cfg(all(test, target_os = "macos"))]
mod mac_live {
    use super::*;
    use std::{
        fs,
        time::{Duration, Instant},
    };

    #[test]
    fn actual_fsevents_and_restart() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let root = base.join("My Files");
        let other = base.join("Other");
        let private = root.join("Excluded");
        fs::create_dir_all(&private).unwrap();
        fs::create_dir(&other).unwrap();
        fs::write(private.join("secret.txt"), "ignored").unwrap();
        for dir in [
            "Demo.app",
            "Family.photoslibrary",
            ".hidden",
            "node_modules",
        ] {
            fs::create_dir(root.join(dir)).unwrap();
            fs::write(root.join(dir).join("secret.txt"), "ignored").unwrap();
        }
        fs::write(other.join("second.pdf"), "two").unwrap();
        let start = || {
            let options = local_index_options(
                vec![root.clone(), other.clone()],
                vec![],
                Some(base.join("index.bin")),
                None,
                Arc::new(|| true),
                true,
                vec![private.clone()],
                Default::default(),
            );
            let (tx, rx) = flume::unbounded();
            let service =
                IndexService::start(Arc::new(arke_core::fs::RealFs), options, move || {
                    let _ = tx.send(());
                });
            (service, rx)
        };
        let (svc, rx) = start();
        let check = |svc: &IndexService,
                     rx: &flume::Receiver<()>,
                     label: &str,
                     q: &str,
                     expected: Option<&std::path::Path>| {
            let begin = Instant::now();
            loop {
                let hits = svc
                    .search_until(
                        q,
                        iq::Clock::default(),
                        NameMatch::Exact,
                        20,
                        false,
                        &AtomicBool::new(false),
                    )
                    .unwrap();
                let paths: Vec<_> = hits.iter().map(|h| h.path.as_path()).collect();
                if svc.status().live && paths == expected.into_iter().collect::<Vec<_>>() {
                    break;
                }
                assert!(
                    begin.elapsed() < Duration::from_secs(5),
                    "{label} {:?} {paths:?}",
                    svc.status()
                );
                rx.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| {
                    panic!("{label} missed callback {:?} {paths:?}", svc.status())
                });
            }
            while rx.try_recv().is_ok() {}
        };
        check(
            &svc,
            &rx,
            "initial",
            "ext:pdf",
            Some(&other.join("second.pdf")),
        );
        check(&svc, &rx, "excluded", "secret", None);
        let first = root.join("alpha.txt");
        for dir in [
            "Demo.app",
            "Family.photoslibrary",
            ".hidden",
            "node_modules",
            "Excluded",
        ] {
            fs::write(root.join(dir).join("secret-live.txt"), "ignored").unwrap();
        }
        fs::write(&first, "a").unwrap();
        check(&svc, &rx, "create", "alpha", Some(&first));
        fs::write(&first, "123456789").unwrap();
        check(&svc, &rx, "edit", "ext:txt size:>5b", Some(&first));
        let next = root.join("Bravo.txt");
        fs::rename(&first, &next).unwrap();
        check(&svc, &rx, "rename", "bravo", Some(&next));
        check(&svc, &rx, "old name", "alpha", None);
        let lower = root.join("bravo.txt");
        fs::rename(&next, &lower).unwrap();
        check(&svc, &rx, "case rename", "bravo", Some(&lower));
        fs::remove_file(lower).unwrap();
        check(&svc, &rx, "delete", "bravo", None);
        let incoming = base.join("Incoming");
        fs::create_dir_all(incoming.join("Nested")).unwrap();
        fs::write(incoming.join("Nested/packet.pdf"), "x").unwrap();
        fs::rename(incoming, root.join("Inbox")).unwrap();
        check(
            &svc,
            &rx,
            "move in",
            "packet",
            Some(&root.join("Inbox/Nested/packet.pdf")),
        );
        fs::rename(root.join("Inbox"), root.join("Renamed")).unwrap();
        check(
            &svc,
            &rx,
            "directory rename",
            "packet",
            Some(&root.join("Renamed/Nested/packet.pdf")),
        );
        fs::remove_dir_all(root.join("Renamed")).unwrap();
        check(&svc, &rx, "directory delete", "packet", None);
        check(&svc, &rx, "live exclusions", "secret", None);
        drop(svc);
        assert!(base.join("index.bin").exists());
        fs::write(root.join("offline.txt"), "new").unwrap();
        let (svc, rx) = start();
        check(
            &svc,
            &rx,
            "restart",
            "offline",
            Some(&root.join("offline.txt")),
        );
    }
}
