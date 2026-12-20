use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use hobel::credentials::Credentials;
use hobel::prefs::Prefs;

use super::{State, ThemeMode};
use crate::i18n::LanguageMode;
use crate::local::LocalSourceConfig;
use crate::model::{AuthSession, Bookmark, CustomList, ListeningStats, SortBy};
use crate::playable::FileStamp;
use crate::player::{MAX_RATE, MIN_RATE, normalize_rate};
use crate::sources::{
    LocalProgress, ServerSourceConfig, default_server_name, server_credential_key,
};

const APP_ID: &str = "dev.rune.openaudible";

#[cfg(target_arch = "wasm32")]
fn migrate_browser_prefs() {
    let Some(store) = web_sys::window().and_then(|window| window.local_storage().ok().flatten())
    else {
        return;
    };
    let key = format!("hobel.prefs.{APP_ID}");
    if let Ok(None) = store.get_item(&key)
        && let Ok(Some(saved)) = store.get_item(&format!("rune.prefs.{APP_ID}"))
    {
        let _ = store.set_item(&key, &saved);
    }
}

#[derive(Default)]
pub(super) struct Storage {
    pub(super) backend: Option<Arc<Mutex<Backend>>>,
    revision: u64,
    library_revision: u64,
    saved_library: Arc<std::sync::atomic::AtomicU64>,
    credential_revision: u64,
    pub(super) demo_bookmarks: Vec<Bookmark>,
    pub(super) local_bookmarks: Vec<Bookmark>,
    pub(super) live_bookmarks: Vec<SavedBookmark>,
    #[cfg(test)]
    pub(super) test_ui:
        Option<std::sync::mpsc::Sender<Box<dyn FnOnce(&mut State, &mut hobel::Tx) + Send>>>,
}

impl Storage {
    pub(super) fn has_backend(&self) -> bool {
        self.backend.is_some()
    }
}

pub(super) struct Backend {
    prefs: Prefs,
    credentials: Credentials,
    prefs_revision: u64,
    credential_revisions: HashMap<String, u64>,
}

fn default_true() -> bool {
    true
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub(super) struct Settings {
    pub theme: ThemeMode,
    #[serde(default)]
    pub wallpaper_colors: bool,
    #[serde(default)]
    pub mobile_downloads: bool,
    pub positions: super::progress::SavedPositions,
    #[serde(default)]
    pub sessions: super::sessions::SavedSessions,
    #[serde(default)]
    pub cached_shares: HashMap<String, crate::api::ItemShareInfo>,
    #[serde(default)]
    pub bookmark_sync: super::bookmarks::SavedBookmarks,
    pub language: LanguageMode,
    #[serde(default = "default_true")]
    pub auto_update: bool,
    pub skipped_update: Option<String>,
    pub rate: Option<f32>,
    pub skip: Option<(u32, u32)>,
    #[serde(default)]
    pub sleep_fade_out: bool,
    #[serde(default)]
    pub sleep_shake_reset: bool,
    pub grid_mode: bool,
    #[serde(default)]
    pub series_cards: bool,
    #[serde(default)]
    pub author_cards: bool,
    #[serde(default)]
    pub narrator_cards: bool,
    #[serde(default)]
    pub genre_cards: bool,
    #[serde(default)]
    pub collection_cards: bool,
    #[serde(default)]
    pub search_cards: bool,
    #[serde(default)]
    pub unplayable_files: HashMap<String, FileStamp>,
    pub sort_by: SortBy,
    pub queue: Vec<String>,
    pub favorites: Vec<String>,
    pub custom_lists: Vec<CustomList>,
    #[serde(default)]
    pub remote_lists: super::remote_lists::RemoteListsPersisted,
    #[serde(default)]
    pub item_counter: u64,
    pub stats: ListeningStats,
    pub demo_bookmarks: Vec<Bookmark>,
    pub local_bookmarks: Vec<Bookmark>,
    pub live_bookmarks: Vec<SavedBookmark>,
    pub local_sources: Vec<LocalSourceConfig>,
    pub server_sources: Vec<ServerSourceConfig>,
    pub local_progress: HashMap<String, LocalProgress>,
    #[serde(default)]
    pub server_permissions: HashMap<String, crate::api::admin::AdminPermissions>,
    #[serde(default)]
    pub pending_uploads: Vec<crate::state::admin::PersistedUploadJob>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::default(),
            wallpaper_colors: false,
            mobile_downloads: false,
            positions: super::progress::SavedPositions::default(),
            sessions: super::sessions::SavedSessions::default(),
            cached_shares: HashMap::new(),
            bookmark_sync: super::bookmarks::SavedBookmarks::default(),
            language: LanguageMode::default(),
            auto_update: true,
            skipped_update: None,
            rate: None,
            skip: None,
            sleep_fade_out: false,
            sleep_shake_reset: false,
            grid_mode: false,
            series_cards: false,
            author_cards: false,
            narrator_cards: false,
            genre_cards: false,
            collection_cards: false,
            search_cards: false,
            unplayable_files: HashMap::new(),
            sort_by: SortBy::default(),
            queue: Vec::new(),
            favorites: Vec::new(),
            custom_lists: Vec::new(),
            remote_lists: super::remote_lists::RemoteListsPersisted::default(),
            item_counter: 0,
            stats: ListeningStats::default(),
            demo_bookmarks: Vec::new(),
            local_bookmarks: Vec::new(),
            live_bookmarks: Vec::new(),
            local_sources: Vec::new(),
            server_sources: Vec::new(),
            local_progress: HashMap::new(),
            server_permissions: HashMap::new(),
            pending_uploads: Vec::new(),
        }
    }
}

#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub(super) struct SavedBookmark {
    pub server: String,
    pub username: String,
    pub bookmark: Bookmark,
}

pub(super) struct LoadedStorage {
    pub storage: Storage,
    pub settings: Settings,
    pub sessions: HashMap<String, AuthSession>,
    pub library_db: crate::library_db::LibraryDb,
}

pub(super) fn load() -> LoadedStorage {
    #[cfg(target_arch = "wasm32")]
    migrate_browser_prefs();
    let mut prefs = Prefs::open(APP_ID);
    if !prefs.is_persistent() {
        eprintln!(
            "open-audible: Prefs::open fell back to in-memory store (config dir unavailable)"
        );
    }
    let credentials = Credentials::system();
    let mut settings: Settings = prefs.get("settings").unwrap_or_default();
    let mut sessions = HashMap::new();
    let library_db = crate::library_db::load_db();

    for srv in &settings.server_sources {
        let key = srv.credential_key();
        if let Some(session) = read_session(&credentials, &key)
            && session.username == srv.username
            && session.server == srv.server
        {
            sessions.insert(srv.id.clone(), session);
        }
    }

    // Automatic migration from legacy single-server `dev.rune.openaudible` credential.
    if settings.server_sources.is_empty()
        && let Some(legacy) = read_session(&credentials, APP_ID)
    {
        let id = crate::sources::next_source_id("srv", std::iter::empty());
        let config = ServerSourceConfig {
            id: id.clone(),
            name: default_server_name(&legacy.server),
            server: legacy.server.clone(),
            username: legacy.username.clone(),
            library_id: None,
            library_name: None,
            media_type: "book".into(),
            enabled: true,
            auth_kind: crate::sources::ServerAuthKind::Password,
            user_context: None,
        };
        let key = server_credential_key(&id);
        if write_verified(&credentials, &key, &legacy) {
            settings.server_sources.push(config);
            if prefs.is_persistent() && prefs.set("settings", &settings).is_ok() {
                let _ = credentials.delete(APP_ID);
                sessions.insert(id, legacy);
            } else {
                settings.server_sources.pop();
            }
        }
    }

    let storage = Storage {
        backend: Some(Arc::new(Mutex::new(Backend {
            prefs,
            credentials,
            prefs_revision: 0,
            credential_revisions: HashMap::new(),
        }))),
        ..Storage::default()
    };
    LoadedStorage {
        storage,
        settings,
        sessions,
        library_db,
    }
}

fn write_verified(credentials: &Credentials, key: &str, session: &AuthSession) -> bool {
    serde_json::to_vec(session).is_ok_and(|secret| {
        credentials.write(key, &session.username, &secret).is_ok()
            && credentials
                .read(key)
                .ok()
                .flatten()
                .is_some_and(|value| value.secret() == secret)
    })
}

fn read_session(credentials: &Credentials, key: &str) -> Option<AuthSession> {
    credentials
        .read(key)
        .ok()
        .flatten()
        .and_then(|credential| serde_json::from_slice(credential.secret()).ok())
}

impl State {
    pub(super) fn apply_storage(&mut self, storage: Storage, settings: Settings) {
        self.storage = storage;
        self.storage.demo_bookmarks = settings.demo_bookmarks;
        self.storage.local_bookmarks = settings.local_bookmarks;
        self.storage.live_bookmarks = settings.live_bookmarks;
        self.theme_mode = settings.theme;
        self.wallpaper_colors = settings.wallpaper_colors;
        self.downloads.allow_mobile = settings.mobile_downloads;
        self.progress.saved = settings.positions;
        self.apply_saved_sessions(settings.sessions);
        self.shares.cached = settings.cached_shares;
        self.language_mode = settings.language;
        self.updater.enabled = settings.auto_update;
        self.updater.skipped_version = settings.skipped_update;
        crate::i18n::sync_locale(self.language_mode, &[]);
        self.default_rate = settings
            .rate
            .filter(|rate| rate.is_finite() && *rate >= MIN_RATE && *rate <= MAX_RATE)
            .map(normalize_rate)
            .unwrap_or(1.0);
        self.player.set_rate(self.default_rate);
        self.player.set_skip(
            settings
                .skip
                .filter(|(back, fwd)| (5..=120).contains(back) && (5..=120).contains(fwd))
                .unwrap_or((15, 30)),
        );
        self.player
            .set_sleep_settings(crate::player::SleepSettings {
                fade_out: settings.sleep_fade_out,
                shake_to_reset: settings.sleep_shake_reset,
            });
        self.grid_mode = settings.grid_mode;
        self.series_cards = settings.series_cards;
        self.author_cards = settings.author_cards;
        self.narrator_cards = settings.narrator_cards;
        self.genre_cards = settings.genre_cards;
        self.collection_cards = settings.collection_cards;
        self.search_cards = settings.search_cards;
        self.unplayable_files = settings.unplayable_files;
        self.sort_by = settings.sort_by;
        self.queue = settings.queue;
        self.favorites = settings.favorites;
        self.custom_lists = settings.custom_lists;
        self.remote_lists.apply_persisted(settings.remote_lists);
        let item_counter = settings.item_counter;
        self.stats = settings.stats;
        self.stats
            .reconcile_after_load(self.stats_clock.today(self.last_mono_clock));
        self.local_sources = settings.local_sources;
        self.server_sources = settings.server_sources;
        self.local_progress = settings.local_progress;
        self.admin.permissions = settings.server_permissions;
        self.admin.upload_jobs = settings.pending_uploads;
        self.admin.mark_restarted_uploads_interrupted();
        // Reattach persisted Android SAF document-tree handles (`content://…`) so local
        // sources remain scannable and playable after the app is closed and relaunched.
        for src in &self.local_sources {
            if src.path.starts_with("content://")
                && !self.folder_handles.contains_key(&src.id)
                && let Some(folder) = hobel::FolderHandle::from_uri(&src.path)
            {
                self.folder_handles.insert(src.id.clone(), folder);
            }
        }
        self.repair_identities(item_counter);
        if !self.demo_mode {
            self.bookmarks.clone_from(&self.storage.local_bookmarks);
        }
        self.apply_saved_bookmarks(settings.bookmark_sync);
    }

    pub fn attach_prefs_for_test(&mut self, prefs: Prefs) {
        self.storage.backend = Some(Arc::new(Mutex::new(Backend {
            prefs,
            credentials: Credentials::memory(),
            prefs_revision: 0,
            credential_revisions: HashMap::new(),
        })));
    }

    pub(super) fn flush_library_db_sync(&mut self) {
        if self.demo_scene
            || self
                .storage
                .saved_library
                .load(std::sync::atomic::Ordering::Acquire)
                >= self.storage.library_revision
        {
            return;
        }
        let db = self.snapshot_library_db();
        if let Err(err) = crate::library_db::save_db(&db, self.storage.library_revision) {
            eprintln!("open-audible: failed flushing library db: {err}");
        } else {
            self.storage.saved_library.fetch_max(
                self.storage.library_revision,
                std::sync::atomic::Ordering::Release,
            );
        }
    }

    pub(crate) fn save_library_db(&mut self) {
        if self.demo_scene {
            return;
        }
        self.storage.library_revision += 1;
        let db = self.snapshot_library_db();
        let revision = self.storage.library_revision;
        let saved = self.storage.saved_library.clone();
        background("save-library-db", async move {
            if let Err(err) = crate::library_db::save_db(&db, revision) {
                eprintln!("open-audible: failed saving library db: {err}");
            } else {
                saved.fetch_max(revision, std::sync::atomic::Ordering::Release);
            }
        });
    }

    fn snapshot_library_db(&mut self) -> crate::library_db::LibraryDb {
        let mut sources: HashMap<String, Vec<crate::library_db::PersistedBook>> = HashMap::new();
        for local in &self.local_sources {
            let entries: Vec<crate::library_db::PersistedBook> = self
                .scanned_books
                .values()
                .filter(|b| b.source_id == local.id)
                .map(crate::library_db::PersistedBook::from_scanned)
                .collect();
            if !entries.is_empty() {
                sources.insert(local.id.clone(), entries);
            }
        }
        crate::library_db::LibraryDb {
            version: 1,
            sources,
        }
    }

    pub(super) fn flush_storage(&mut self) {
        self.update_book_position();
        self.sample_listening(self.player.last_clock());
        self.flush_listening_on_close();
        self.sync_progress(f64::NEG_INFINITY, true);
        if self.demo_mode {
            self.storage.demo_bookmarks.clone_from(&self.bookmarks);
        } else {
            self.storage.local_bookmarks.clone_from(&self.bookmarks);
        }
        let Some(backend) = self.storage.backend.clone() else {
            return;
        };
        self.storage.revision += 1;
        let revision = self.storage.revision;
        let settings = self.snapshot_settings();
        let mut backend = backend
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if revision > backend.prefs_revision {
            backend.prefs_revision = revision;
            if let Err(err) = backend.prefs.set("settings", &settings) {
                eprintln!("open-audible: failed flushing preferences: {err}");
            }
        }
        drop(backend);
        self.flush_library_db_sync();
    }

    pub(super) fn snapshot_settings(&self) -> Settings {
        Settings {
            theme: self.theme_mode,
            wallpaper_colors: self.wallpaper_colors,
            mobile_downloads: self.downloads.allow_mobile,
            positions: self.progress.saved.clone(),
            sessions: self.snapshot_sessions(),
            cached_shares: self.shares.cached.clone(),
            bookmark_sync: self
                .before_demo
                .as_ref()
                .map_or(&self.bookmark_sync.saved, |s| &s.bookmark_sync)
                .clone(),
            language: self.language_mode,
            auto_update: self.updater.enabled,
            skipped_update: self.updater.skipped_version.clone(),
            rate: Some(self.default_rate),
            skip: Some(self.player.skip),
            sleep_fade_out: self.player.sleep_settings().fade_out,
            sleep_shake_reset: self.player.sleep_settings().shake_to_reset,
            grid_mode: self.grid_mode,
            series_cards: self.series_cards,
            author_cards: self.author_cards,
            narrator_cards: self.narrator_cards,
            genre_cards: self.genre_cards,
            collection_cards: self.collection_cards,
            search_cards: self.search_cards,
            unplayable_files: self.unplayable_files.clone(),
            sort_by: self.sort_by,
            queue: self
                .before_demo
                .as_ref()
                .map_or(&self.queue, |s| &s.queue)
                .clone(),
            favorites: self
                .before_demo
                .as_ref()
                .map_or(&self.favorites, |s| &s.favorites)
                .clone(),
            custom_lists: self
                .before_demo
                .as_ref()
                .map_or(&self.custom_lists, |s| &s.custom_lists)
                .clone(),
            remote_lists: self
                .before_demo
                .as_ref()
                .map_or_else(|| self.remote_lists.snapshot(), |s| s.remote_lists.clone()),
            item_counter: self.next_item_id,
            stats: self
                .before_demo
                .as_ref()
                .map_or(&self.stats, |s| &s.stats)
                .clone(),
            demo_bookmarks: self.storage.demo_bookmarks.clone(),
            local_bookmarks: self.storage.local_bookmarks.clone(),
            live_bookmarks: self.storage.live_bookmarks.clone(),
            local_sources: self.local_sources.clone(),
            server_sources: self.server_sources.clone(),
            local_progress: self.local_progress.clone(),
            server_permissions: self.admin.permissions.clone(),
            pending_uploads: self.admin.upload_jobs.clone(),
        }
    }

    pub fn set_theme(&mut self, theme: ThemeMode) {
        self.theme_mode = theme;
        self.sync_window_scheme();
        self.save_preferences();
    }

    /// Native window chrome follows the app's theme choice. Android keeps the system scheme
    /// because its bars are drawn from it and the view reads it to guard their icons.
    pub(crate) fn sync_window_scheme(&self) {
        #[cfg(not(target_os = "android"))]
        if let Some(handle) = &self.handle {
            handle.set_color_scheme(crate::theme::window_scheme(self.theme_mode));
        }
    }

    pub fn set_wallpaper_colors(&mut self, enabled: bool) {
        self.wallpaper_colors = enabled;
        self.save_preferences();
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_mobile_downloads(&mut self, enabled: bool) {
        self.downloads.allow_mobile = enabled;
        self.save_preferences();
        self.enforce_download_policy();
    }

    pub fn set_language(&mut self, language: LanguageMode) {
        self.language_mode = language;
        crate::i18n::sync_locale(self.language_mode, &[]);
        self.save_preferences();
    }

    pub fn set_default_rate(&mut self, rate: f32) {
        let rate = normalize_rate(rate);
        self.default_rate = rate;
        self.player.set_rate(rate);
        self.save_preferences();
    }

    pub fn set_skip(&mut self, skip: (u32, u32)) {
        self.player.set_skip(skip);
        self.save_preferences();
    }

    pub fn set_sleep_fade_out(&mut self, enabled: bool, tx: &mut hobel::Tx) {
        self.player.set_sleep_fade_out(enabled);
        self.save_preferences();
        if let Some(due) = self.player.next_wake(tx.clock(), tx.window_visible()) {
            tx.wake_at(due);
        }
    }

    pub fn set_sleep_shake_reset(&mut self, enabled: bool, tx: &mut hobel::Tx) {
        if enabled
            && self.player.motion_capability()
                == crate::player::MotionCapability::PermissionRequired
        {
            self.player.request_motion_permission();
        }
        self.player.set_sleep_shake_reset(enabled);
        self.save_preferences();
        if let Some(due) = self.player.next_wake(tx.clock(), tx.window_visible()) {
            tx.wake_at(due);
        }
    }

    pub fn set_motion_access(&mut self, enabled: bool, tx: &mut hobel::Tx) {
        self.player.set_motion_access(enabled);
        if !enabled {
            self.player.set_sleep_shake_reset(false);
            self.save_preferences();
        }
        if let Some(due) = self.player.next_wake(tx.clock(), tx.window_visible()) {
            tx.wake_at(due);
        }
    }

    pub fn extend_sleep_timer(&mut self, extra_minutes: u32, tx: &mut hobel::Tx) {
        if self.player.extend_sleep_timer(extra_minutes, tx.clock()) {
            self.playback_changed(tx);
        }
    }

    pub fn extend_sleep_chapter(&mut self, tx: &mut hobel::Tx) {
        if self.player.extend_sleep_chapter(tx.clock()) {
            self.playback_changed(tx);
        }
    }

    pub fn toggle_grid(&mut self) {
        self.grid_mode = !self.grid_mode;
        self.save_preferences();
    }

    pub(super) fn save_preferences(&mut self) {
        #[cfg(target_os = "android")]
        self.sync_android_auto();
        if self.demo_mode {
            self.storage.demo_bookmarks.clone_from(&self.bookmarks);
        } else {
            self.storage.local_bookmarks.clone_from(&self.bookmarks);
        }
        let Some(backend) = self.storage.backend.clone() else {
            return;
        };
        self.storage.revision += 1;
        let revision = self.storage.revision;
        let settings = self.snapshot_settings();
        background("preferences", async move {
            let mut backend = backend
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if revision > backend.prefs_revision {
                backend.prefs_revision = revision;
                if let Err(err) = backend.prefs.set("settings", &settings) {
                    eprintln!("open-audible: failed saving preferences: {err}");
                }
            }
        });
    }

    pub(super) fn save_server_credential(&mut self, source_id: &str, session: Option<AuthSession>) {
        let Some(backend) = self.storage.backend.clone() else {
            return;
        };
        let key = server_credential_key(source_id);
        self.storage.credential_revision += 1;
        let revision = self.storage.credential_revision;
        let source = source_id.to_owned();
        let handle = self.handle.clone();
        if !background("credentials", async move {
            let mut backend = backend
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let latest = backend.credential_revisions.entry(key.clone()).or_default();
            if revision <= *latest {
                return;
            }
            *latest = revision;
            let ok = match session {
                Some(session) => write_verified(&backend.credentials, &key, &session),
                None => backend.credentials.delete(&key).is_ok(),
            };
            drop(backend);
            if let Some(handle) = handle {
                handle.update_if(move |state, _| {
                    if ok {
                        state.credential_errors.remove(&source)
                    } else {
                        state.credential_errors.insert(source)
                    }
                });
            }
        }) {
            self.credential_errors.insert(source_id.to_owned());
        }
    }

    pub(super) fn ui_dispatcher(&self) -> Option<UiDispatcher> {
        #[cfg(test)]
        if let Some(tx) = &self.storage.test_ui {
            return Some(UiDispatcher::Test(tx.clone()));
        }
        self.handle.clone().map(UiDispatcher::App)
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn background(name: &str, job: impl Future<Output = ()> + Send + 'static) -> bool {
    hobel::task::spawn(format!("openaudible-{name}"), move || {
        pollster::block_on(job)
    })
    .is_ok()
}

#[cfg(target_arch = "wasm32")]
pub(super) fn background(_name: &str, job: impl Future<Output = ()> + 'static) -> bool {
    wasm_bindgen_futures::spawn_local(job);
    true
}

#[derive(Clone)]
pub(super) enum UiDispatcher {
    App(hobel::AppHandle<State>),
    #[cfg(test)]
    Test(std::sync::mpsc::Sender<Box<dyn FnOnce(&mut State, &mut hobel::Tx) + Send>>),
}

impl UiDispatcher {
    pub(super) fn update_if(
        self,
        f: impl FnOnce(&mut State, &mut hobel::Tx) -> bool + Send + 'static,
    ) {
        match self {
            Self::App(handle) => handle.update_if(f),
            #[cfg(test)]
            Self::Test(tx) => {
                let _ = tx.send(Box::new(move |state, app_tx| {
                    let _ = f(state, app_tx);
                }));
            }
        }
    }
}
