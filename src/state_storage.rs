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
    backend: Option<Arc<Mutex<Backend>>>,
    revision: u64,
    library_revision: u64,
    pub(super) demo_bookmarks: Vec<Bookmark>,
    pub(super) local_bookmarks: Vec<Bookmark>,
    pub(super) live_bookmarks: Vec<SavedBookmark>,
}

pub(super) struct Backend {
    prefs: Prefs,
    credentials: Credentials,
    prefs_revision: u64,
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
    pub language: LanguageMode,
    #[serde(default = "default_true")]
    pub auto_update: bool,
    pub skipped_update: Option<String>,
    pub rate: Option<f32>,
    pub skip: Option<(u32, u32)>,
    pub grid_mode: bool,
    #[serde(default)]
    pub series_cards: bool,
    #[serde(default)]
    pub author_cards: bool,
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
    pub stats: ListeningStats,
    pub demo_bookmarks: Vec<Bookmark>,
    pub local_bookmarks: Vec<Bookmark>,
    pub live_bookmarks: Vec<SavedBookmark>,
    pub local_sources: Vec<LocalSourceConfig>,
    pub server_sources: Vec<ServerSourceConfig>,
    pub local_progress: HashMap<String, LocalProgress>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::default(),
            wallpaper_colors: false,
            mobile_downloads: false,
            language: LanguageMode::default(),
            auto_update: true,
            skipped_update: None,
            rate: None,
            skip: None,
            grid_mode: false,
            series_cards: false,
            author_cards: false,
            genre_cards: false,
            collection_cards: false,
            search_cards: false,
            unplayable_files: HashMap::new(),
            sort_by: SortBy::default(),
            queue: Vec::new(),
            favorites: Vec::new(),
            custom_lists: Vec::new(),
            stats: ListeningStats::default(),
            demo_bookmarks: Vec::new(),
            local_bookmarks: Vec::new(),
            live_bookmarks: Vec::new(),
            local_sources: Vec::new(),
            server_sources: Vec::new(),
            local_progress: HashMap::new(),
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
        eprintln!("open-audible: Prefs::open fell back to in-memory store (config dir unavailable)");
    }
    let credentials = Credentials::system();
    let mut settings: Settings = prefs.get("settings").unwrap_or_default();
    let mut sessions = HashMap::new();
    let library_db = crate::library_db::load_db();

    for srv in &settings.server_sources {
        let key = srv.credential_key();
        if let Some(session) = read_session(&credentials, &key) {
            sessions.insert(srv.id.clone(), session);
        }
    }

    // Automatic migration from legacy single-server `dev.rune.openaudible` credential.
    if settings.server_sources.is_empty()
        && let Some(legacy) = read_session(&credentials, APP_ID)
    {
        let id = "srv-1".to_owned();
        let config = ServerSourceConfig {
            id: id.clone(),
            name: default_server_name(&legacy.server),
            server: legacy.server.clone(),
            username: legacy.username.clone(),
            library_id: None,
            library_name: None,
            enabled: true,
        };
        if let Ok(secret) = serde_json::to_vec(&legacy) {
            let _ = credentials.write(&server_credential_key(&id), &legacy.username, &secret);
        }
        let _ = credentials.delete(APP_ID);
        settings.server_sources.push(config);
        let _ = prefs.set("settings", &settings);
        sessions.insert(id, legacy);
    }

    let storage = Storage {
        backend: Some(Arc::new(Mutex::new(Backend {
            prefs,
            credentials,
            prefs_revision: 0,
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
        self.grid_mode = settings.grid_mode;
        self.series_cards = settings.series_cards;
        self.author_cards = settings.author_cards;
        self.genre_cards = settings.genre_cards;
        self.collection_cards = settings.collection_cards;
        self.search_cards = settings.search_cards;
        self.unplayable_files = settings.unplayable_files;
        self.sort_by = settings.sort_by;
        self.queue = settings.queue;
        self.favorites = settings.favorites;
        self.custom_lists = settings.custom_lists;
        self.stats = settings.stats;
        self.local_sources = settings.local_sources;
        self.server_sources = settings.server_sources;
        self.local_progress = settings.local_progress;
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
    }

    pub fn attach_prefs_for_test(&mut self, prefs: Prefs) {
        self.storage.backend = Some(Arc::new(Mutex::new(Backend {
            prefs,
            credentials: Credentials::memory(),
            prefs_revision: 0,
        })));
    }

    pub(super) fn flush_library_db_sync(&mut self) {
        if self.demo_scene {
            return;
        }
        let db = self.snapshot_library_db();
        if let Err(err) = crate::library_db::save_db(&db, self.storage.library_revision) {
            eprintln!("open-audible: failed flushing library db: {err}");
        }
    }

    pub(crate) fn save_library_db(&mut self) {
        if self.demo_scene {
            return;
        }
        let db = self.snapshot_library_db();
        let revision = self.storage.library_revision;
        background("save-library-db", async move {
            if let Err(err) = crate::library_db::save_db(&db, revision) {
                eprintln!("open-audible: failed saving library db: {err}");
            }
        });
    }

    fn snapshot_library_db(&mut self) -> crate::library_db::LibraryDb {
        self.storage.library_revision += 1;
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
        if let Some(book) = self.player.book().cloned()
            && book.source_kind == crate::sources::SourceKind::Local
        {
            let position = self.player.position();
            let finished = self.is_finished(&book.id);
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64);
            self.local_progress.insert(
                book.id,
                LocalProgress {
                    position,
                    finished,
                    updated_at: now_ms,
                },
            );
        }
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

    fn snapshot_settings(&self) -> Settings {
        Settings {
            theme: self.theme_mode,
            wallpaper_colors: self.wallpaper_colors,
            mobile_downloads: self.downloads.allow_mobile,
            language: self.language_mode,
            auto_update: self.updater.enabled,
            skipped_update: self.updater.skipped_version.clone(),
            rate: Some(self.default_rate),
            skip: Some(self.player.skip),
            grid_mode: self.grid_mode,
            series_cards: self.series_cards,
            author_cards: self.author_cards,
            genre_cards: self.genre_cards,
            collection_cards: self.collection_cards,
            search_cards: self.search_cards,
            unplayable_files: self.unplayable_files.clone(),
            sort_by: self.sort_by,
            queue: self.queue.clone(),
            favorites: self.favorites.clone(),
            custom_lists: self.custom_lists.clone(),
            stats: self.stats.clone(),
            demo_bookmarks: self.storage.demo_bookmarks.clone(),
            local_bookmarks: self.storage.local_bookmarks.clone(),
            live_bookmarks: self.storage.live_bookmarks.clone(),
            local_sources: self.local_sources.clone(),
            server_sources: self.server_sources.clone(),
            local_progress: self.local_progress.clone(),
        }
    }

    pub fn set_theme(&mut self, theme: ThemeMode) {
        self.theme_mode = theme;
        self.save_preferences();
    }

    pub fn set_wallpaper_colors(&mut self, enabled: bool) {
        self.wallpaper_colors = enabled;
        self.save_preferences();
    }

    pub fn set_mobile_downloads(&mut self, enabled: bool) {
        self.downloads.allow_mobile = enabled;
        self.save_preferences();
        self.pump_downloads();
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

    pub fn toggle_grid(&mut self) {
        self.grid_mode = !self.grid_mode;
        self.save_preferences();
    }

    pub(super) fn save_preferences(&mut self) {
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

    pub(super) fn save_server_credential(&self, source_id: &str, session: Option<AuthSession>) {
        let Some(backend) = self.storage.backend.clone() else {
            return;
        };
        let key = server_credential_key(source_id);
        background("credentials", async move {
            let backend = backend
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(session) = session {
                if let Ok(secret) = serde_json::to_vec(&session)
                    && let Err(err) = backend.credentials.write(&key, &session.username, &secret)
                {
                    eprintln!("open-audible: failed saving server credential {key}: {err}");
                }
            } else if let Err(err) = backend.credentials.delete(&key) {
                eprintln!("open-audible: failed deleting server credential {key}: {err}");
            }
        });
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
