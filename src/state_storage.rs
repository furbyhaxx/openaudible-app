use std::collections::{HashMap, HashSet};
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use hobel::credentials::{Credential, CredentialError, Credentials};
use hobel::prefs::Prefs;

use super::{State, ThemeMode};
use crate::i18n::LanguageMode;
use crate::local::LocalSourceConfig;
use crate::model::{AuthSession, Bookmark, CustomList, ListeningStats, SortBy};
use crate::playable::FileStamp;
use crate::player::{MAX_RATE, MIN_RATE, normalize_rate};
use crate::sources::{
    LocalProgress, STORAGE_APP_ID as APP_ID, ServerSourceConfig, default_server_name,
    server_credential_key,
};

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

pub(super) trait CredentialBackend: Send + Sync {
    fn write(&self, service: &str, account: &str, secret: &[u8]) -> Result<(), CredentialError>;
    fn read(&self, service: &str) -> Result<Option<Credential>, CredentialError>;
    fn delete(&self, service: &str) -> Result<(), CredentialError>;
}

impl CredentialBackend for Credentials {
    fn write(&self, service: &str, account: &str, secret: &[u8]) -> Result<(), CredentialError> {
        Credentials::write(self, service, account, secret)
    }

    fn read(&self, service: &str) -> Result<Option<Credential>, CredentialError> {
        Credentials::read(self, service)
    }

    fn delete(&self, service: &str) -> Result<(), CredentialError> {
        Credentials::delete(self, service)
    }
}

#[derive(Default)]
pub(super) struct Storage {
    pub(super) backend: Option<Arc<Backend>>,
    revision: u64,
    prefs_target_rev: u64,
    saved_prefs: Arc<AtomicU64>,
    prefs_dirty: bool,
    progress_target_rev: u64,
    saved_progress: Arc<AtomicU64>,
    progress_dirty: bool,
    dirty_server_progress: HashSet<String>,
    dirty_local_progress: HashSet<String>,
    dirty_last_book: bool,
    has_unfolded_progress: bool,
    last_progress_dirty_rev: u64,
    library_revision: u64,
    saved_library: Arc<AtomicU64>,
    #[cfg(not(target_arch = "wasm32"))]
    library_written: Arc<Mutex<u64>>,
    #[cfg(not(target_arch = "wasm32"))]
    library_writes: Arc<AtomicU64>,
    #[cfg(not(target_arch = "wasm32"))]
    library_db_path: Option<PathBuf>,
    credential_revisions: HashMap<String, u64>,
    startup_credential_errors: HashSet<String>,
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

#[derive(Default)]
struct CredentialSlot {
    latest_revision: u64,
}

struct PrefsBackend {
    prefs: Prefs,
    #[cfg(not(target_arch = "wasm32"))]
    progress_path: Option<PathBuf>,
    prefs_revision: u64,
    progress_revision: u64,
    prefs_writes: u64,
    progress_writes: u64,
}

pub(super) struct Backend {
    prefs: Mutex<PrefsBackend>,
    credentials: Arc<dyn CredentialBackend>,
    credential_slots: Mutex<HashMap<String, Arc<Mutex<CredentialSlot>>>>,
    #[cfg(test)]
    credential_hook: Option<Arc<dyn Fn(&str, u64) + Send + Sync>>,
}

impl Backend {
    fn new(prefs: Prefs, credentials: Arc<dyn CredentialBackend>) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let progress_path = prefs.path().map(|p| p.with_file_name("progress.json"));
        Self {
            prefs: Mutex::new(PrefsBackend {
                prefs,
                #[cfg(not(target_arch = "wasm32"))]
                progress_path,
                prefs_revision: 0,
                progress_revision: 0,
                prefs_writes: 0,
                progress_writes: 0,
            }),
            credentials,
            credential_slots: Mutex::new(HashMap::new()),
            #[cfg(test)]
            credential_hook: None,
        }
    }

    fn slot_for(&self, key: &str) -> Arc<Mutex<CredentialSlot>> {
        let mut slots = self
            .credential_slots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slots
            .entry(key.to_owned())
            .or_insert_with(|| Arc::new(Mutex::new(CredentialSlot::default())))
            .clone()
    }
}

fn default_true() -> bool {
    true
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub(super) struct Settings {
    pub reader_prefs: crate::reader::ReaderPrefs,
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
    pub local_timelines: HashMap<String, Vec<crate::playable::TrackSpan>>,
    #[serde(default)]
    pub server_permissions: HashMap<String, crate::api::admin::AdminPermissions>,
    #[serde(default)]
    pub pending_uploads: Vec<crate::state::admin::PersistedUploadJob>,
    #[serde(default)]
    pub server_catalog_counts: HashMap<String, usize>,
    #[serde(default)]
    pub last_online_catalog_count: Option<usize>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            reader_prefs: Default::default(),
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
            local_timelines: HashMap::new(),
            server_permissions: HashMap::new(),
            pending_uploads: Vec::new(),
            server_catalog_counts: HashMap::new(),
            last_online_catalog_count: None,
        }
    }
}

#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
pub(super) struct DirtyProgressSnapshot {
    #[serde(default)]
    pub last_book: Option<String>,
    #[serde(default)]
    pub positions: HashMap<String, super::progress::Entry>,
    #[serde(default)]
    pub local_progress: HashMap<String, LocalProgress>,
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
    let prefs = Prefs::open(APP_ID);
    if !prefs.is_persistent() {
        eprintln!(
            "open-audible: Prefs::open fell back to in-memory store (config dir unavailable)"
        );
    }
    let credentials: Arc<dyn CredentialBackend> = Arc::new(Credentials::system());
    let library_db = crate::library_db::load_db();
    load_with(prefs, credentials, library_db)
}

pub(super) fn load_with(
    mut prefs: Prefs,
    credentials: Arc<dyn CredentialBackend>,
    library_db: crate::library_db::LibraryDb,
) -> LoadedStorage {
    let mut settings: Settings = prefs.get("settings").unwrap_or_default();
    let mut dirty_server_progress = HashSet::new();
    let mut dirty_local_progress = HashSet::new();
    let mut dirty_last_book = false;
    let mut has_unfolded_progress = false;

    if let Some(snap) = read_progress_snapshot(&prefs) {
        if let Some(last) = snap.last_book {
            settings.positions.last_book = Some(last);
            dirty_last_book = true;
            has_unfolded_progress = true;
        }
        for (id, entry) in snap.positions {
            settings.positions.books.insert(id.clone(), entry);
            dirty_server_progress.insert(id);
            has_unfolded_progress = true;
        }
        for (id, progress) in snap.local_progress {
            settings.local_progress.insert(id.clone(), progress);
            dirty_local_progress.insert(id);
            has_unfolded_progress = true;
        }
    }

    let mut sessions = HashMap::new();
    let mut startup_credential_errors = HashSet::new();

    for srv in &settings.server_sources {
        let key = srv.credential_key();
        match read_session_result(&*credentials, &key) {
            Ok(Some(session)) => {
                if session.username == srv.username && session.server == srv.server {
                    sessions.insert(srv.id.clone(), session);
                }
            }
            Ok(None) => {}
            Err(err) => {
                if should_warn_credential_error(&err) {
                    startup_credential_errors.insert(srv.id.clone());
                }
            }
        }
    }

    // Automatic migration from legacy single-server `dev.rune.openaudible` credential.
    if settings.server_sources.is_empty() {
        match read_session_result(&*credentials, APP_ID) {
            Ok(Some(_)) if !prefs.is_persistent() => {
                startup_credential_errors.insert(APP_ID.to_owned());
            }
            Ok(Some(legacy)) => {
                let id = crate::sources::next_source_id("srv", std::iter::empty());
                let config = ServerSourceConfig {
                    id: id.clone(),
                    name: default_server_name(&legacy.server),
                    server: legacy.server.clone(),
                    username: legacy.username.clone(),
                    library_id: None,
                    library_name: None,
                    media_type: "book".into(),
                    auth_kind: crate::sources::ServerAuthKind::Password,
                    user_context: None,
                    enabled: true,
                };
                let key = server_credential_key(&id);
                match write_verified(&*credentials, &key, &legacy) {
                    WriteOutcome::Verified => {
                        settings.server_sources.push(config);
                        if prefs.set("settings", &settings).is_ok() {
                            let _ = credentials.delete(APP_ID);
                            sessions.insert(id, legacy);
                        } else {
                            settings.server_sources.pop();
                            let _ = credentials.delete(&key);
                            startup_credential_errors.insert(id);
                        }
                    }
                    WriteOutcome::Failed => {
                        let _ = credentials.delete(&key);
                        startup_credential_errors.insert(id);
                    }
                    WriteOutcome::UnsupportedWeb => {}
                }
            }
            Ok(None) => {}
            Err(err) => {
                if should_warn_credential_error(&err) {
                    startup_credential_errors.insert(APP_ID.to_owned());
                }
            }
        }
    }

    let storage = Storage {
        backend: Some(Arc::new(Backend::new(prefs, credentials))),
        dirty_server_progress,
        dirty_local_progress,
        dirty_last_book,
        has_unfolded_progress,
        startup_credential_errors,
        ..Storage::default()
    };
    LoadedStorage {
        storage,
        settings,
        sessions,
        library_db,
    }
}

fn should_warn_credential_error(err: &CredentialError) -> bool {
    if cfg!(target_arch = "wasm32") {
        !matches!(err, CredentialError::Unsupported)
    } else {
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WriteOutcome {
    Verified,
    UnsupportedWeb,
    Failed,
}

fn write_verified(
    credentials: &dyn CredentialBackend,
    key: &str,
    session: &AuthSession,
) -> WriteOutcome {
    let Ok(secret) = serde_json::to_vec(session) else {
        return WriteOutcome::Failed;
    };
    match &credentials.write(key, &session.username, &secret) {
        Ok(()) => match &credentials.read(key) {
            Ok(Some(value)) if value.secret() == secret => WriteOutcome::Verified,
            Ok(_) => WriteOutcome::Failed,
            Err(err) if !should_warn_credential_error(err) => WriteOutcome::UnsupportedWeb,
            Err(_) => WriteOutcome::Failed,
        },
        Err(err) if !should_warn_credential_error(err) => WriteOutcome::UnsupportedWeb,
        Err(_) => WriteOutcome::Failed,
    }
}

fn read_session_result(
    credentials: &dyn CredentialBackend,
    key: &str,
) -> Result<Option<AuthSession>, CredentialError> {
    credentials
        .read(key)
        .map(|opt| opt.and_then(|credential| serde_json::from_slice(credential.secret()).ok()))
}

#[cfg(not(target_arch = "wasm32"))]
fn read_progress_snapshot(prefs: &Prefs) -> Option<DirtyProgressSnapshot> {
    let path = prefs.path()?.with_file_name("progress.json");
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

#[cfg(target_arch = "wasm32")]
fn read_progress_snapshot(_prefs: &Prefs) -> Option<DirtyProgressSnapshot> {
    let store = web_sys::window().and_then(|window| window.local_storage().ok().flatten())?;
    let raw = store.get_item(&format!("hobel.progress.{APP_ID}")).ok()??;
    serde_json::from_str(&raw).ok()
}

#[cfg(not(target_arch = "wasm32"))]
fn write_progress_snapshot_file(
    path: &std::path::Path,
    snapshot: &DirtyProgressSnapshot,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create progress dir: {e}"))?;
    }
    let bytes = serde_json::to_vec(snapshot)
        .map_err(|e| format!("Could not serialize progress snapshot: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)
        .map_err(|e| format!("Could not write temporary progress snapshot: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("Could not commit progress snapshot: {e}"))?;
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn remove_progress_snapshot(prefs: &PrefsBackend) {
    if let Some(path) = &prefs.progress_path {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(path.with_extension("json.tmp"));
    }
}

#[cfg(target_arch = "wasm32")]
fn write_progress_snapshot_web(snapshot: &DirtyProgressSnapshot) -> Result<(), String> {
    let Some(store) = web_sys::window().and_then(|window| window.local_storage().ok().flatten())
    else {
        return Ok(());
    };
    let raw = serde_json::to_string(snapshot)
        .map_err(|e| format!("Could not serialize progress snapshot: {e}"))?;
    store
        .set_item(&format!("hobel.progress.{APP_ID}"), &raw)
        .map_err(|_| "Could not write progress snapshot to localStorage".to_owned())
}

#[cfg(target_arch = "wasm32")]
fn remove_progress_snapshot(_prefs: &PrefsBackend) {
    if let Some(store) = web_sys::window().and_then(|window| window.local_storage().ok().flatten())
    {
        let _ = store.remove_item(&format!("hobel.progress.{APP_ID}"));
    }
}

fn bookmarks_equal(a: &[Bookmark], b: &[Bookmark]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.id == y.id
                && x.library_item_id == y.library_item_id
                && x.time.to_bits() == y.time.to_bits()
                && x.title == y.title
                && x.note == y.note
        })
}

impl State {
    pub(super) fn apply_storage(&mut self, storage: Storage, settings: Settings) {
        self.storage = storage;
        self.credential_errors = std::mem::take(&mut self.storage.startup_credential_errors);
        self.storage.demo_bookmarks = settings.demo_bookmarks;
        self.storage.local_bookmarks = settings.local_bookmarks;
        self.storage.live_bookmarks = settings.live_bookmarks;
        self.reader_prefs = settings.reader_prefs;
        self.theme_mode = settings.theme;
        self.wallpaper_colors = settings.wallpaper_colors;
        self.downloads.allow_mobile = settings.mobile_downloads;
        self.progress.saved = settings.positions;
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
        self.local_timelines = settings.local_timelines;
        self.admin.permissions = settings.server_permissions;
        self.admin.upload_jobs = settings.pending_uploads;
        self.server_catalog_counts = settings.server_catalog_counts;
        self.last_online_catalog_count = settings.last_online_catalog_count;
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
        self.apply_saved_sessions(settings.sessions);
        self.apply_saved_bookmarks(settings.bookmark_sync);
    }

    pub fn attach_prefs_for_test(&mut self, prefs: Prefs) {
        self.storage.prefs_dirty = !prefs.contains("settings");
        self.storage.backend = Some(Arc::new(Backend::new(
            prefs,
            Arc::new(Credentials::memory()),
        )));
    }

    pub(super) fn mark_prefs_dirty(&mut self) {
        self.storage.prefs_dirty = true;
    }

    pub(super) fn mark_server_progress_dirty(&mut self, id: &str) {
        self.storage.dirty_server_progress.insert(id.to_owned());
        self.storage.progress_dirty = true;
        self.storage.last_progress_dirty_rev = self.storage.revision.saturating_add(1);
    }

    pub(super) fn mark_local_progress_dirty(&mut self, id: &str) {
        self.storage.dirty_local_progress.insert(id.to_owned());
        self.storage.progress_dirty = true;
        self.storage.last_progress_dirty_rev = self.storage.revision.saturating_add(1);
    }

    pub(super) fn mark_last_book_dirty(&mut self) {
        self.storage.dirty_last_book = true;
        self.storage.progress_dirty = true;
        self.storage.last_progress_dirty_rev = self.storage.revision.saturating_add(1);
    }

    pub(super) fn clear_dirty_progress_for_source(&mut self, source_id: &str) {
        let prefix = format!("{source_id}:");
        self.storage
            .dirty_server_progress
            .retain(|id| !id.starts_with(&prefix));
        self.storage
            .dirty_local_progress
            .retain(|id| !id.starts_with(&prefix));
    }

    pub(super) fn flush_library_db_sync(&mut self) {
        if self.demo_scene
            || self.storage.saved_library.load(Ordering::Acquire) >= self.storage.library_revision
        {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some(path) = self
                .storage
                .library_db_path
                .clone()
                .or_else(crate::library_db::db_path)
            else {
                return;
            };
            let db = self.snapshot_library_db();
            match crate::library_db::save_db_to_newest(
                &self.storage.library_written,
                &path,
                &db,
                self.storage.library_revision,
            ) {
                Ok(wrote) => {
                    if wrote {
                        self.storage.library_writes.fetch_add(1, Ordering::Relaxed);
                    }
                    self.storage
                        .saved_library
                        .fetch_max(self.storage.library_revision, Ordering::Release);
                }
                Err(err) => {
                    eprintln!("open-audible: failed flushing library db: {err}");
                }
            }
        }
    }

    pub(crate) fn save_library_db(&mut self) {
        if self.demo_scene {
            return;
        }
        self.storage.library_revision += 1;
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some(path) = self
                .storage
                .library_db_path
                .clone()
                .or_else(crate::library_db::db_path)
            else {
                return;
            };
            let db = self.snapshot_library_db();
            let revision = self.storage.library_revision;
            let saved = self.storage.saved_library.clone();
            let written = self.storage.library_written.clone();
            let writes = self.storage.library_writes.clone();
            background("save-library-db", async move {
                match crate::library_db::save_db_to_newest(&written, &path, &db, revision) {
                    Ok(wrote) => {
                        if wrote {
                            writes.fetch_add(1, Ordering::Relaxed);
                        }
                        saved.fetch_max(revision, Ordering::Release);
                    }
                    Err(err) => {
                        eprintln!("open-audible: failed saving library db: {err}");
                    }
                }
            });
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn snapshot_library_db(&self) -> crate::library_db::LibraryDb {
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
        self.flush_storage_inner(false);
    }

    pub(super) fn flush_storage_on_close(&mut self) {
        self.flush_storage_inner(true);
    }

    fn flush_storage_inner(&mut self, fold_for_close: bool) {
        self.update_book_position();
        if self.sample_listening(self.player.last_clock()) {
            self.storage.prefs_dirty = true;
        }
        if self.flush_listening_on_close() {
            self.storage.prefs_dirty = true;
        }
        self.sync_progress(f64::NEG_INFINITY, true);
        let bookmarks_changed = if self.demo_mode {
            if !bookmarks_equal(&self.storage.demo_bookmarks, &self.bookmarks) {
                self.storage.demo_bookmarks.clone_from(&self.bookmarks);
                true
            } else {
                false
            }
        } else if !bookmarks_equal(&self.storage.local_bookmarks, &self.bookmarks) {
            self.storage.local_bookmarks.clone_from(&self.bookmarks);
            true
        } else {
            false
        };
        if bookmarks_changed {
            self.storage.prefs_dirty = true;
        }

        if let Some(backend) = self.storage.backend.clone() {
            let saved_prefs = self.storage.saved_prefs.load(Ordering::Acquire);
            if self.storage.last_progress_dirty_rev <= saved_prefs {
                self.storage.dirty_server_progress.clear();
                self.storage.dirty_local_progress.clear();
                self.storage.dirty_last_book = false;
                self.storage.has_unfolded_progress = false;
            }
            let pending_prefs = saved_prefs < self.storage.prefs_target_rev;
            let pending_progress = saved_prefs
                .max(self.storage.saved_progress.load(Ordering::Acquire))
                < self.storage.progress_target_rev;
            let has_dirty_progress_keys = self.storage.progress_dirty
                || self.storage.has_unfolded_progress
                || pending_progress
                || !self.storage.dirty_server_progress.is_empty()
                || !self.storage.dirty_local_progress.is_empty()
                || self.storage.dirty_last_book;
            let need_prefs = self.storage.prefs_dirty
                || pending_prefs
                || (fold_for_close && has_dirty_progress_keys);
            let need_progress = !need_prefs && (self.storage.progress_dirty || pending_progress);

            if need_prefs {
                let write_current = self.storage.prefs_dirty
                    || self.storage.progress_dirty
                    || pending_progress
                    || fold_for_close;
                let rev = if write_current {
                    self.storage.revision += 1;
                    self.storage.prefs_target_rev = self.storage.revision;
                    self.storage.prefs_dirty = false;
                    self.storage.progress_dirty = false;
                    self.storage.revision
                } else {
                    self.storage.prefs_target_rev
                };
                let settings = self.snapshot_settings();
                let mut prefs = backend
                    .prefs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if rev > prefs.prefs_revision {
                    match prefs.prefs.set("settings", &settings) {
                        Ok(()) => {
                            prefs.prefs_revision = rev;
                            if prefs.prefs.is_persistent() {
                                prefs.prefs_writes += 1;
                            }
                            self.storage.saved_prefs.fetch_max(rev, Ordering::Release);
                            if prefs.progress_revision <= rev {
                                remove_progress_snapshot(&prefs);
                                self.storage.dirty_server_progress.clear();
                                self.storage.dirty_local_progress.clear();
                                self.storage.dirty_last_book = false;
                                self.storage.has_unfolded_progress = false;
                            }
                        }
                        Err(err) => {
                            eprintln!("open-audible: failed flushing preferences: {err}");
                        }
                    }
                }
            } else if need_progress {
                let rev = if self.storage.progress_dirty {
                    self.storage.revision += 1;
                    self.storage.progress_target_rev = self.storage.revision;
                    self.storage.progress_dirty = false;
                    self.storage.revision
                } else {
                    self.storage.progress_target_rev
                };
                let snapshot = self.snapshot_dirty_progress();
                let mut prefs = backend
                    .prefs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if rev > prefs.progress_revision && rev > prefs.prefs_revision {
                    let result = write_progress_snapshot(&prefs, &snapshot);
                    match result {
                        Ok(wrote) => {
                            prefs.progress_revision = rev;
                            if wrote {
                                prefs.progress_writes += 1;
                            }
                            self.storage
                                .saved_progress
                                .fetch_max(rev, Ordering::Release);
                        }
                        Err(err) => {
                            eprintln!("open-audible: failed flushing progress snapshot: {err}");
                        }
                    }
                }
            }
        }
        self.flush_library_db_sync();
    }

    fn snapshot_dirty_progress(&self) -> DirtyProgressSnapshot {
        let mut positions = HashMap::with_capacity(self.storage.dirty_server_progress.len());
        for id in &self.storage.dirty_server_progress {
            if let Some(entry) = self.progress.saved.books.get(id) {
                positions.insert(id.clone(), entry.clone());
            }
        }
        let mut local_progress = HashMap::with_capacity(self.storage.dirty_local_progress.len());
        for id in &self.storage.dirty_local_progress {
            if let Some(entry) = self.local_progress.get(id) {
                local_progress.insert(id.clone(), entry.clone());
            }
        }
        DirtyProgressSnapshot {
            last_book: self
                .storage
                .dirty_last_book
                .then(|| self.progress.saved.last_book.clone())
                .flatten(),
            positions,
            local_progress,
        }
    }

    pub(super) fn snapshot_settings(&self) -> Settings {
        Settings {
            reader_prefs: self.reader_prefs,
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
            local_timelines: self.local_timelines.clone(),
            server_permissions: self.admin.permissions.clone(),
            pending_uploads: self.admin.upload_jobs.clone(),
            server_catalog_counts: self.server_catalog_counts.clone(),
            last_online_catalog_count: self.last_online_catalog_count,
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
        self.storage.prefs_target_rev = revision;
        self.storage.prefs_dirty = false;
        self.storage.progress_dirty = false;
        let saved_prefs = self.storage.saved_prefs.clone();
        let settings = self.snapshot_settings();
        background("preferences", async move {
            let mut prefs = backend
                .prefs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if revision > prefs.prefs_revision {
                match prefs.prefs.set("settings", &settings) {
                    Ok(()) => {
                        prefs.prefs_revision = revision;
                        if prefs.prefs.is_persistent() {
                            prefs.prefs_writes += 1;
                        }
                        saved_prefs.fetch_max(revision, Ordering::Release);
                        if prefs.progress_revision <= revision {
                            remove_progress_snapshot(&prefs);
                        }
                    }
                    Err(err) => {
                        eprintln!("open-audible: failed saving preferences: {err}");
                    }
                }
            }
        });
    }

    pub(super) fn save_progress_snapshot(&mut self) {
        let Some(backend) = self.storage.backend.clone() else {
            return;
        };
        self.storage.revision += 1;
        let revision = self.storage.revision;
        self.storage.progress_target_rev = revision;
        self.storage.progress_dirty = false;
        let saved_progress = self.storage.saved_progress.clone();
        let snapshot = self.snapshot_dirty_progress();
        background("progress", async move {
            let mut prefs = backend
                .prefs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if revision > prefs.progress_revision && revision > prefs.prefs_revision {
                match write_progress_snapshot(&prefs, &snapshot) {
                    Ok(wrote) => {
                        prefs.progress_revision = revision;
                        if wrote {
                            prefs.progress_writes += 1;
                        }
                        saved_progress.fetch_max(revision, Ordering::Release);
                    }
                    Err(err) => {
                        eprintln!("open-audible: failed saving progress snapshot: {err}");
                    }
                }
            }
        });
    }

    pub(super) fn save_server_credential(&mut self, source_id: &str, session: Option<AuthSession>) {
        let Some(backend) = self.storage.backend.clone() else {
            return;
        };
        let key = server_credential_key(source_id);
        let source = source_id.to_owned();
        let rev = {
            let entry = self
                .storage
                .credential_revisions
                .entry(source.clone())
                .or_default();
            *entry += 1;
            *entry
        };
        let ui = self.ui_dispatcher();
        let is_delete = session.is_none();
        if !background("credentials", async move {
            #[cfg(test)]
            if let Some(hook) = &backend.credential_hook {
                hook(&source, rev);
            }
            let slot = backend.slot_for(&key);
            let mut guard = slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if rev <= guard.latest_revision {
                return;
            }
            guard.latest_revision = rev;
            let warn = match &session {
                Some(session) => matches!(
                    write_verified(&*backend.credentials, &key, session),
                    WriteOutcome::Failed
                ),
                None => match &backend.credentials.delete(&key) {
                    Ok(()) => false,
                    Err(err) => should_warn_credential_error(err),
                },
            };
            drop(guard);
            if let Some(ui) = ui {
                ui.update_if(move |state, _| {
                    if state
                        .storage
                        .credential_revisions
                        .get(&source)
                        .copied()
                        .unwrap_or(0)
                        != rev
                    {
                        return false;
                    }
                    let exists = state.server_sources.iter().any(|s| s.id == source);
                    if !exists {
                        return state.credential_errors.remove(&source);
                    }
                    if warn {
                        state.credential_errors.insert(source)
                    } else if is_delete || state.server_sessions.contains_key(&source) {
                        state.credential_errors.remove(&source)
                    } else {
                        false
                    }
                });
            }
        }) && !is_delete
        {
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

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn attach_storage_for_test(
        &mut self,
        prefs: Prefs,
        library_db_path: PathBuf,
        credentials: Arc<dyn CredentialBackend>,
        hook: Option<Arc<dyn Fn(&str, u64) + Send + Sync>>,
    ) {
        self.storage.prefs_dirty = !prefs.contains("settings");
        let mut backend = Backend::new(prefs, credentials);
        backend.credential_hook = hook;
        self.storage.backend = Some(Arc::new(backend));
        self.storage.library_db_path = Some(library_db_path);
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn set_library_db_path_for_test(&mut self, path: PathBuf) {
        self.storage.library_db_path = Some(path);
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn storage_write_counts(&self) -> (u64, u64, u64) {
        let (prefs_writes, progress_writes) =
            self.storage.backend.as_ref().map_or((0, 0), |backend| {
                let prefs = backend
                    .prefs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                (prefs.prefs_writes, prefs.progress_writes)
            });
        (
            prefs_writes,
            progress_writes,
            self.storage.library_writes.load(Ordering::Acquire),
        )
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn wait_credentials_for_test(&self, source_id: &str) {
        if let Some(backend) = &self.storage.backend {
            let slot = backend.slot_for(&server_credential_key(source_id));
            let _guard = slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
}

fn write_progress_snapshot(
    prefs: &PrefsBackend,
    snapshot: &DirtyProgressSnapshot,
) -> Result<bool, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(path) = &prefs.progress_path else {
            return Ok(false);
        };
        write_progress_snapshot_file(path, snapshot)?;
        Ok(true)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = prefs;
        write_progress_snapshot_web(snapshot)?;
        Ok(true)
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

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "state_storage_tests.rs"]
mod tests;
