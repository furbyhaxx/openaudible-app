use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use hobel::credentials::{Credential, CredentialError};
use hobel::prefs::Prefs;
use hobel::test::TestApp;

use super::*;
use crate::downloads::Store;
use crate::library_db::{LibraryDb, PersistedBook, PersistedChapter, PersistedTrack, load_db_from};
use crate::local::{GroupingMode, LocalSourceConfig};
use crate::model::{AppTab, AuthSession, CustomList, Route};
use crate::sources::{SourceKind, server_credential_key};

fn temp_dir(prefix: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "open-audible-storage-{prefix}-{}-{id}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[derive(Default)]
struct FaultState {
    entries: BTreeMap<String, (String, Vec<u8>)>,
    fail_writes: bool,
    corrupt_readback: bool,
    read_error: Option<CredentialError>,
    fail_deletes: bool,
}

#[derive(Clone, Default)]
struct FaultyCredentials {
    inner: Arc<Mutex<FaultState>>,
}

impl FaultyCredentials {
    fn new() -> Self {
        Self::default()
    }

    fn seed(&self, service: &str, account: &str, secret: &[u8]) {
        self.inner
            .lock()
            .unwrap()
            .entries
            .insert(service.to_owned(), (account.to_owned(), secret.to_vec()));
    }

    fn get_bytes(&self, service: &str) -> Option<Vec<u8>> {
        self.inner
            .lock()
            .unwrap()
            .entries
            .get(service)
            .map(|(_, bytes)| bytes.clone())
    }

    fn keys(&self) -> Vec<String> {
        self.inner.lock().unwrap().entries.keys().cloned().collect()
    }
}

impl CredentialBackend for FaultyCredentials {
    fn write(&self, service: &str, account: &str, secret: &[u8]) -> Result<(), CredentialError> {
        let mut state = self.inner.lock().unwrap();
        if state.fail_writes {
            return Err(CredentialError::Failed(
                "org.freedesktop.DBus.Error.ServiceUnknown: The name is not activatable".into(),
            ));
        }
        let stored = if state.corrupt_readback {
            b"corrupted".to_vec()
        } else {
            secret.to_vec()
        };
        state
            .entries
            .insert(service.to_owned(), (account.to_owned(), stored));
        Ok(())
    }

    fn read(&self, service: &str) -> Result<Option<Credential>, CredentialError> {
        let state = self.inner.lock().unwrap();
        if let Some(err) = &state.read_error {
            return Err(err.clone());
        }
        Ok(state.entries.get(service).map(|(account, secret)| {
            // Reconstruct via serde or Credential API isn't public; use Credentials::memory if needed,
            // wait: Credential fields are private! Use Credentials::memory() per entry.
            let mem = Credentials::memory();
            mem.write(service, account, secret).unwrap();
            mem.read(service).unwrap().unwrap()
        }))
    }

    fn delete(&self, service: &str) -> Result<(), CredentialError> {
        let mut state = self.inner.lock().unwrap();
        if state.fail_deletes {
            return Err(CredentialError::Failed("delete blocked".into()));
        }
        state.entries.remove(service);
        Ok(())
    }
}

fn sample_session(server: &str, username: &str, token: &str) -> AuthSession {
    AuthSession {
        refresh_token: None,
        server: server.to_owned(),
        username: username.to_owned(),
        token: token.to_owned(),
        is_admin: false,
    }
}

fn drain_test_ui(
    rx: &mpsc::Receiver<Box<dyn FnOnce(&mut State, &mut hobel::Tx) + Send>>,
    state: &mut State,
) {
    let mut app = TestApp::phone(std::mem::take(state), crate::spec().view);
    while let Ok(cb) = rx.try_recv() {
        app.runtime_mut().update(|s, tx| cb(s, tx));
    }
    *state = std::mem::take(app.state_mut());
}

#[test]
fn migration_faulted_write_preserves_legacy_login_and_retries_on_restart() {
    let dir = temp_dir("mig-fault");
    let prefs_path = dir.join("prefs.json");
    let creds = FaultyCredentials::new();
    let legacy = sample_session("https://abs.example.test", "alice", "legacy-secret-token");
    creds.seed(
        APP_ID,
        &legacy.username,
        &serde_json::to_vec(&legacy).unwrap(),
    );
    creds.inner.lock().unwrap().fail_writes = true;

    let first = load_with(
        Prefs::at(&prefs_path),
        Arc::new(creds.clone()),
        LibraryDb::default(),
    );
    assert!(first.settings.server_sources.is_empty());
    assert!(first.sessions.is_empty());
    assert!(
        !first.storage.startup_credential_errors.is_empty(),
        "migration failure must surface credential warning"
    );
    assert!(
        creds.get_bytes(APP_ID).is_some(),
        "legacy credential must remain intact when replacement write fails"
    );
    assert_eq!(creds.keys(), vec![APP_ID.to_owned()]);

    // Clear fault and restart: old login is recovered and migrated cleanly.
    creds.inner.lock().unwrap().fail_writes = false;
    let second = load_with(
        Prefs::at(&prefs_path),
        Arc::new(creds.clone()),
        LibraryDb::default(),
    );
    assert_eq!(second.settings.server_sources.len(), 1);
    let srv = &second.settings.server_sources[0];
    assert_eq!(srv.server, "https://abs.example.test");
    assert_eq!(srv.username, "alice");
    assert_eq!(
        second.sessions.get(&srv.id).map(|s| s.token.as_str()),
        Some("legacy-secret-token")
    );
    assert!(second.storage.startup_credential_errors.is_empty());
    assert!(
        creds.get_bytes(APP_ID).is_none(),
        "legacy key deleted only after verified replacement and prefs save"
    );
    assert_eq!(creds.keys(), vec![server_credential_key(&srv.id)]);

    // Restart again: migrated source loads cleanly from its per-source key.
    let third = load_with(
        Prefs::at(&prefs_path),
        Arc::new(creds),
        LibraryDb::default(),
    );
    assert_eq!(third.settings.server_sources.len(), 1);
    assert_eq!(
        third.sessions.get(&srv.id).map(|s| s.token.as_str()),
        Some("legacy-secret-token")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn migration_readback_mismatch_and_nonpersistent_prefs_keep_legacy_login() {
    // 1. Corrupt readback: replacement write is rejected and legacy APP_ID stays intact.
    let dir = temp_dir("mig-readback");
    let prefs_path = dir.join("prefs.json");
    let creds = FaultyCredentials::new();
    let legacy = sample_session("https://abs.example.test", "alice", "tok-1");
    creds.seed(
        APP_ID,
        &legacy.username,
        &serde_json::to_vec(&legacy).unwrap(),
    );
    creds.inner.lock().unwrap().corrupt_readback = true;

    let loaded = load_with(
        Prefs::at(&prefs_path),
        Arc::new(creds.clone()),
        LibraryDb::default(),
    );
    assert!(loaded.settings.server_sources.is_empty());
    assert!(loaded.sessions.is_empty());
    assert!(!loaded.storage.startup_credential_errors.is_empty());
    assert_eq!(
        creds.get_bytes(APP_ID).as_deref(),
        Some(serde_json::to_vec(&legacy).unwrap().as_slice())
    );

    // 2. Non-persistent prefs: cleans up orphan replacement key and keeps legacy APP_ID.
    creds.inner.lock().unwrap().corrupt_readback = false;
    let mem_loaded = load_with(
        Prefs::memory(),
        Arc::new(creds.clone()),
        LibraryDb::default(),
    );
    assert!(mem_loaded.settings.server_sources.is_empty());
    assert!(!mem_loaded.storage.startup_credential_errors.is_empty());
    assert_eq!(creds.keys(), vec![APP_ID.to_owned()]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn racing_credential_save_with_removal_never_restores_secret_or_warning() {
    let dir = temp_dir("cred-race");
    let prefs_path = dir.join("prefs.json");
    let db_path = dir.join("library_index.json");
    let creds = FaultyCredentials::new();
    let (ui_tx, ui_rx) = mpsc::channel();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let gate_armed = Arc::new(AtomicBool::new(true));
    let gate_armed_hook = gate_armed.clone();
    let release_rx_hook = release_rx.clone();

    let hook: Arc<dyn Fn(&str, u64) + Send + Sync> = Arc::new(move |_src, rev| {
        if rev == 1 && gate_armed_hook.swap(false, Ordering::AcqRel) {
            let _ = entered_tx.send(());
            let _ = release_rx_hook.lock().unwrap().recv();
        }
    });

    let mut state = State::default();
    state.attach_storage_for_test(
        Prefs::at(&prefs_path),
        db_path,
        Arc::new(creds.clone()),
        Some(hook),
    );
    state.storage.test_ui = Some(ui_tx);
    state.server_sources.push(ServerSourceConfig {
        media_type: "book".into(),
        auth_kind: crate::sources::ServerAuthKind::Password,
        user_context: None,
        id: "srv-1".into(),
        name: "ABS".into(),
        server: "https://abs.example.test".into(),
        username: "alice".into(),
        library_id: Some("lib-1".into()),
        library_name: Some("Books".into()),
        enabled: true,
    });

    // Rev 1: start saving credential, which blocks on the hook before locking slot.
    let session = sample_session("https://abs.example.test", "alice", "stale-token");
    state.save_server_credential("srv-1", Some(session));
    entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();

    // While rev 1 is delayed in flight, remove the source (dispatches rev 2 delete).
    let mut app = TestApp::phone(state, crate::spec().view);
    app.runtime_mut()
        .update(|s, tx| s.remove_source("srv-1", tx));
    let mut state = std::mem::take(app.state_mut());
    state.wait_credentials_for_test("srv-1");

    // Now release rev 1! Even if rev 1 would have failed or written, it must be skipped.
    release_tx.send(()).unwrap();
    std::thread::sleep(Duration::from_millis(40));
    state.wait_credentials_for_test("srv-1");
    drain_test_ui(&ui_rx, &mut state);

    assert!(
        creds.get_bytes(&server_credential_key("srv-1")).is_none(),
        "stale save must never write credential after source removal"
    );
    assert!(
        state.credential_errors.is_empty(),
        "stale save must not reinsert credential error after removal"
    );

    // Also test out-of-order UI delivery when rev 1 failed BEFORE rev 2 delete ran.
    let dir2 = temp_dir("cred-race-ui");
    let creds2 = FaultyCredentials::new();
    creds2.inner.lock().unwrap().fail_writes = true;
    let (ui_tx2, ui_rx2) = mpsc::channel();
    let mut state2 = State::default();
    state2.attach_storage_for_test(
        Prefs::at(dir2.join("prefs.json")),
        dir2.join("library_index.json"),
        Arc::new(creds2.clone()),
        None,
    );
    state2.storage.test_ui = Some(ui_tx2);
    state2.server_sources.push(ServerSourceConfig {
        media_type: "book".into(),
        auth_kind: crate::sources::ServerAuthKind::Password,
        user_context: None,
        id: "srv-1".into(),
        name: "ABS".into(),
        server: "https://abs.example.test".into(),
        username: "alice".into(),
        library_id: None,
        library_name: None,
        enabled: true,
    });
    state2.save_server_credential("srv-1", Some(sample_session("https://abs", "alice", "t1")));
    state2.wait_credentials_for_test("srv-1");
    // Rev 1 callback is now queued in ui_rx2 with warn=true. Now remove source (rev 2).
    let mut app2 = TestApp::phone(state2, crate::spec().view);
    app2.runtime_mut()
        .update(|s, tx| s.remove_source("srv-1", tx));
    let mut state2 = std::mem::take(app2.state_mut());
    state2.wait_credentials_for_test("srv-1");
    // Drain both callbacks (rev 1 then rev 2) -> rev 1 is stale (rev 1 != current 2), removed!
    drain_test_ui(&ui_rx2, &mut state2);
    assert!(state2.credential_errors.is_empty());
    assert!(creds2.get_bytes(&server_credential_key("srv-1")).is_none());

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}

#[test]
fn secret_service_unavailable_warning_survives_navigation() {
    let dir = temp_dir("dbus-warn");
    let prefs_path = dir.join("prefs.json");
    let mut prefs = Prefs::at(&prefs_path);
    let mut settings = Settings::default();
    settings.server_sources.push(ServerSourceConfig {
        media_type: "book".into(),
        auth_kind: crate::sources::ServerAuthKind::Password,
        user_context: None,
        id: "srv-1".into(),
        name: "ABS".into(),
        server: "https://abs.example.test".into(),
        username: "alice".into(),
        library_id: Some("lib-1".into()),
        library_name: Some("Books".into()),
        enabled: true,
    });
    prefs.set("settings", &settings).unwrap();

    let creds = FaultyCredentials::new();
    creds.inner.lock().unwrap().read_error = Some(CredentialError::Failed(
        "org.freedesktop.DBus.Error.ServiceUnknown: The name is not activatable".into(),
    ));

    let loaded = load_with(
        Prefs::at(&prefs_path),
        Arc::new(creds),
        LibraryDb::default(),
    );
    assert!(loaded.storage.startup_credential_errors.contains("srv-1"));

    let mut state = State::default();
    state.apply_storage(loaded.storage, loaded.settings);
    state.onboarding.open = false;
    state.select_tab(AppTab::Settings);

    let mut app = TestApp::phone(state, crate::spec().view);
    app.settle();
    app.key("credential-failure-warning");

    // Navigate Settings -> Home -> Library -> BookDetail -> Settings; warning survives.

    // Also verify onboarding Welcome renders the warning when migration/keyring failed at boot.
    let mut onboard = State::default();
    onboard
        .credential_errors
        .insert("dev.rune.openaudible".into());
    let mut onboard_app = TestApp::phone(onboard, crate::spec().view);
    onboard_app.settle();
    onboard_app.key("credential-failure-warning");
    app.runtime_mut().update(|s, _| s.select_tab(AppTab::Home));
    app.settle();
    app.runtime_mut()
        .update(|s, _| s.select_tab(AppTab::Library));
    app.settle();
    app.runtime_mut().update(|s, _| {
        s.open_route(Route::Collection(crate::model::CollectionKind::Series(
            "S".into(),
        )))
    });
    app.settle();
    app.runtime_mut()
        .update(|s, _| s.select_tab(AppTab::Settings));
    app.settle();
    app.key("credential-failure-warning");

    let _ = std::fs::remove_dir_all(&dir);
}

// Verbatim 0.1.15 (commit 41c0f50) serialization schemas for genuine upgrade + rollback proof.
mod v0115 {
    use crate::i18n::LanguageMode;
    use crate::local::LocalSourceConfig;
    use crate::sources::LocalProgress;
    use serde::{Deserialize, Serialize};
    use std::collections::HashMap;
    #[derive(Clone, Debug, Deserialize, Serialize)]
    pub struct ServerSourceConfig {
        pub id: String,
        pub name: String,
        pub server: String,
        pub username: String,
        pub library_id: Option<String>,
        pub library_name: Option<String>,
        pub enabled: bool,
    }
    use crate::playable::FileStamp;
    use crate::state::ThemeMode;

    #[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
    pub enum SortBy {
        #[default]
        RecentActivity,
        ReleaseNewest,
        ReleaseOldest,
        DurationShort,
        DurationLong,
        TitleAsc,
        TitleDesc,
        AuthorAsc,
        AuthorDesc,
        Narrator,
    }

    #[derive(Clone, Debug, Deserialize, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct AuthSession {
        pub server: String,
        pub username: String,
        pub token: String,
    }

    #[derive(Clone, Debug, Deserialize, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Bookmark {
        pub library_item_id: String,
        pub time: f64,
        pub title: String,
        #[serde(default)]
        pub note: String,
    }

    #[derive(Clone, Debug, Deserialize, Serialize)]
    pub struct SavedBookmark {
        pub server: String,
        pub username: String,
        pub bookmark: Bookmark,
    }

    #[derive(Clone, Debug, Deserialize, Serialize)]
    pub struct CustomList {
        pub id: String,
        pub name: String,
        #[serde(default)]
        pub book_ids: Vec<String>,
    }

    #[derive(Clone, Debug, Default, Deserialize, Serialize)]
    #[serde(default)]
    pub struct ListeningStats {
        pub total_minutes: u64,
        pub streak_days: u32,
        pub sessions: u32,
    }

    #[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
    pub struct Point {
        pub seconds: f64,
        pub finished: bool,
    }

    #[derive(Clone, Serialize, Deserialize)]
    pub struct Entry {
        pub title: String,
        pub duration: f64,
        pub local: Point,
        pub baseline: Point,
        pub pending: bool,
        pub mark: Option<bool>,
    }

    #[derive(Clone, Default, Serialize, Deserialize)]
    pub struct SavedPositions {
        pub disabled: bool,
        pub last_book: Option<String>,
        pub books: HashMap<String, Entry>,
    }

    #[derive(Deserialize, Serialize)]
    #[serde(default)]
    pub struct Settings {
        pub theme: ThemeMode,
        #[serde(default)]
        pub wallpaper_colors: bool,
        #[serde(default)]
        pub mobile_downloads: bool,
        pub positions: SavedPositions,
        pub language: LanguageMode,
        pub auto_update: bool,
        pub skipped_update: Option<String>,
        pub rate: Option<f32>,
        pub skip: Option<(u32, u32)>,
        pub grid_mode: bool,
        pub series_cards: bool,
        pub author_cards: bool,
        pub genre_cards: bool,
        pub collection_cards: bool,
        pub search_cards: bool,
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
                theme: ThemeMode::System,
                wallpaper_colors: false,
                mobile_downloads: false,
                positions: SavedPositions::default(),
                language: LanguageMode::System,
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
                sort_by: SortBy::RecentActivity,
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

    #[derive(Clone, Debug, Deserialize, Serialize)]
    pub struct Book {
        pub id: String,
        pub source_id: String,
        pub source_name: String,
        pub source_kind: crate::sources::SourceKind,
        pub remote_id: Option<String>,
        pub title: String,
        pub author: String,
        pub narrator: String,
        pub description: String,
        pub series: String,
        pub genres: Vec<String>,
        pub year: String,
        pub language: String,
        pub duration: f64,
        pub has_cover: bool,
        pub chapter_count: usize,
        pub chapters: Vec<crate::model::Chapter>,
        pub position: f64,
        pub finished: bool,
        pub added_at: u64,
    }

    #[derive(Clone, Debug, Serialize, Deserialize)]
    pub struct TrackFile {
        pub content_url: String,
        pub start_offset: f64,
        pub duration: f64,
        pub mime_type: String,
        pub size: u64,
        pub file: String,
        pub complete: bool,
    }

    #[derive(Clone, Debug, Serialize, Deserialize)]
    pub struct Manifest {
        pub book: Book,
        pub tracks: Vec<TrackFile>,
        pub pinned: bool,
        pub last_used_ms: u64,
    }
}

fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir_recursive(&src_path, &dst_path);
        } else {
            std::fs::copy(&src_path, &dst_path).unwrap();
        }
    }
}

#[test]
fn genuine_0115_profile_upgrades_and_rolls_back_on_copies() {
    assert_eq!(crate::sources::STORAGE_APP_ID, "dev.rune.openaudible");
    assert_eq!(crate::library_db::APP_ID, "dev.rune.openaudible");
    assert_eq!(
        server_credential_key("srv-1"),
        "dev.rune.openaudible.server.srv-1"
    );

    let root = temp_dir("0115-upgrade");
    let baseline = root.join("baseline-0115");
    let upgrade_copy = root.join("upgrade-copy");

    // Populate genuine 0.1.15 profile layout under baseline-0115.
    let cfg_dir = baseline.join("config").join(APP_ID);
    let data_dir = baseline.join("data").join(APP_ID);
    let cache_dir = baseline.join("cache").join(APP_ID);
    std::fs::create_dir_all(&cfg_dir).unwrap();
    std::fs::create_dir_all(data_dir.join("downloads")).unwrap();
    std::fs::create_dir_all(cache_dir.join("saf-audio")).unwrap();

    let mut books_map = HashMap::new();
    books_map.insert(
        "srv-1:item-42".to_owned(),
        v0115::Entry {
            title: "Solaris".into(),
            duration: 3600.0,
            local: v0115::Point {
                seconds: 420.5,
                finished: false,
            },
            baseline: v0115::Point {
                seconds: 400.0,
                finished: false,
            },
            pending: true,
            mark: None,
        },
    );
    let mut local_progress = HashMap::new();
    local_progress.insert(
        "local-1:b1".to_owned(),
        LocalProgress {
            ebook_location: Default::default(),
            ebook_progress: Default::default(),
            last_read_at: Default::default(),
            position: 115.0,
            finished: false,
            updated_at: 1_700_000_000_000,
        },
    );
    let mut prefs_0115 = Prefs::at(cfg_dir.join("prefs.json"));
    let settings_0115 = v0115::Settings {
        theme: ThemeMode::Dark,
        mobile_downloads: true,
        positions: v0115::SavedPositions {
            disabled: false,
            last_book: Some("srv-1:item-42".into()),
            books: books_map,
        },
        language: LanguageMode::German,
        rate: Some(1.25),
        skip: Some((15, 30)),
        grid_mode: true,
        sort_by: v0115::SortBy::RecentActivity,
        queue: vec!["srv-1:item-42".into()],
        favorites: vec!["local-1:b1".into()],
        custom_lists: vec![v0115::CustomList {
            id: "list-1".into(),
            name: "Sci-Fi".into(),
            book_ids: vec!["srv-1:item-42".into(), "local-1:b1".into()],
        }],
        stats: v0115::ListeningStats {
            total_minutes: 125,
            streak_days: 3,
            sessions: 7,
        },
        local_bookmarks: vec![v0115::Bookmark {
            library_item_id: "local-1:b1".into(),
            time: 90.0,
            title: "Chapter 2".into(),
            note: "Listen again".into(),
        }],
        live_bookmarks: vec![v0115::SavedBookmark {
            server: "https://abs.example.test".into(),
            username: "alice".into(),
            bookmark: v0115::Bookmark {
                library_item_id: "item-42".into(),
                time: 42.0,
                title: "Opening".into(),
                note: String::new(),
            },
        }],
        local_sources: vec![LocalSourceConfig {
            id: "local-1".into(),
            name: "Local".into(),
            path: "/tmp/audiobooks".into(),
            grouping: GroupingMode::Auto,
            enabled: true,
        }],
        server_sources: vec![v0115::ServerSourceConfig {
            id: "srv-1".into(),
            name: "Home ABS".into(),
            server: "https://abs.example.test".into(),
            username: "alice".into(),
            library_id: Some("lib-1".into()),
            library_name: Some("Audiobooks".into()),
            enabled: true,
        }],
        local_progress,
        ..Default::default()
    };
    prefs_0115.set("settings", &settings_0115).unwrap();

    // Genuine 0.1.15 library_index.json
    let mut db_sources = HashMap::new();
    db_sources.insert(
        "local-1".to_owned(),
        vec![PersistedBook {
            ebook: Default::default(),
            id: "local-1:b1".into(),
            source_id: "local-1".into(),
            title: "Dune".into(),
            subtitle: String::new(),
            author: "Frank Herbert".into(),
            narrator: "Scott Brick".into(),
            description: String::new(),
            series: String::new(),
            genres: vec!["Sci-Fi".into()],
            year: "1965".into(),
            language: "en".into(),
            duration: 1800.0,
            added_at: 1_700_000_000,
            cover_path: None,
            cover_uri: None,
            has_embedded_cover: false,
            fingerprint: 12345,
            metadata_complete: true,
            tracks: vec![PersistedTrack {
                path: "/tmp/audiobooks/dune/01.mp3".into(),
                uri: None,
                title: "01.mp3".into(),
                start_offset: 0.0,
                duration: 1800.0,
                file_size: Some(64),
                modified_ms: Some(1_700_000_000_000),
                playable: Some(true),
            }],
            chapters: vec![PersistedChapter {
                id: 0,
                title: "Part 1".into(),
                start: 0.0,
                end: 1800.0,
            }],
        }],
    );
    crate::library_db::save_db_to(
        &data_dir.join("library_index.json"),
        &LibraryDb {
            version: 1,
            sources: db_sources,
        },
    )
    .unwrap();

    // Genuine 0.1.15 downloaded book manifest (`000.mp3`, no `part_size`/`generation`/`ebook_only`)
    let hash = "srv-1:item-42"
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
    let book_dir = data_dir.join("downloads").join(format!("b-{hash:016x}"));
    std::fs::create_dir_all(&book_dir).unwrap();
    let payload = vec![0xAB_u8; 128];
    std::fs::write(book_dir.join("000.mp3"), &payload).unwrap();
    let manifest_0115 = v0115::Manifest {
        book: v0115::Book {
            id: "srv-1:item-42".into(),
            source_id: "srv-1".into(),
            source_name: "Home ABS".into(),
            source_kind: SourceKind::Server,
            remote_id: Some("item-42".into()),
            title: "Solaris".into(),
            author: "Stanislaw Lem".into(),
            narrator: String::new(),
            description: String::new(),
            series: String::new(),
            genres: Vec::new(),
            year: "1961".into(),
            language: "en".into(),
            duration: 3600.0,
            has_cover: false,
            chapter_count: 0,
            chapters: Vec::new(),
            position: 420.5,
            finished: false,
            added_at: 10,
        },
        tracks: vec![v0115::TrackFile {
            content_url: "/api/items/item-42/file/1".into(),
            start_offset: 0.0,
            duration: 3600.0,
            mime_type: "audio/mpeg".into(),
            size: 128,
            file: "000.mp3".into(),
            complete: true,
        }],
        pinned: true,
        last_used_ms: 1_700_000_000_000,
    };
    std::fs::write(
        book_dir.join("manifest.json"),
        serde_json::to_vec(&manifest_0115).unwrap(),
    )
    .unwrap();
    std::fs::write(cache_dir.join("saf-audio").join("cached.mp3"), b"audio").unwrap();

    // Credential saved under 0.1.15 AuthSession schema (without `isAdmin`).
    let creds = FaultyCredentials::new();
    let cred_0115 = v0115::AuthSession {
        server: "https://abs.example.test".into(),
        username: "alice".into(),
        token: "tok-0115".into(),
    };
    creds.seed(
        &server_credential_key("srv-1"),
        &cred_0115.username,
        &serde_json::to_vec(&cred_0115).unwrap(),
    );

    // Work strictly on a copy; preserve untouched 0.1.15 baseline.
    copy_dir_recursive(&baseline, &upgrade_copy);
    let baseline_prefs_before = std::fs::read(cfg_dir.join("prefs.json")).unwrap();

    let up_cfg = upgrade_copy.join("config").join(APP_ID);
    let up_data = upgrade_copy.join("data").join(APP_ID);
    let up_cache = upgrade_copy.join("cache").join(APP_ID);

    let loaded_db = load_db_from(&up_data.join("library_index.json"));
    let loaded = load_with(
        Prefs::at(up_cfg.join("prefs.json")),
        Arc::new(creds.clone()),
        loaded_db,
    );
    assert_eq!(loaded.settings.server_sources.len(), 1);
    assert_eq!(loaded.settings.local_sources.len(), 1);
    assert_eq!(
        loaded.sessions.get("srv-1").map(|s| s.token.as_str()),
        Some("tok-0115")
    );
    assert_eq!(loaded.library_db.sources["local-1"].len(), 1);
    assert_eq!(loaded.library_db.sources["local-1"][0].title, "Dune");

    let store = Store::at(up_data.join("downloads"));
    store.load();
    assert_eq!(
        store.cached_track("srv-1:item-42", 0),
        Some(
            up_data
                .join("downloads")
                .join(format!("b-{hash:016x}"))
                .join("000.mp3")
        )
    );
    assert!(up_cache.join("saf-audio").join("cached.mp3").exists());

    let mut state = State::default();
    state.apply_storage(loaded.storage, loaded.settings);
    state.set_library_db_path_for_test(up_data.join("library_index.json"));
    state.server_sessions = loaded.sessions;
    assert_eq!(state.theme_mode, ThemeMode::Dark);
    assert_eq!(state.language_mode, LanguageMode::German);
    assert_eq!(state.default_rate, 1.25);
    assert_eq!(state.stats.total_millis, 125 * 60_000);
    assert_eq!(state.queue, vec!["srv-1:item-42"]);
    assert_eq!(state.favorites, vec!["local-1:b1"]);
    assert_eq!(state.custom_lists.len(), 1);
    assert_eq!(state.bookmarks.len(), 1);
    assert!(!state.bookmarks[0].id.is_empty());
    assert_eq!(state.local_progress["local-1:b1"].position, 115.0);

    // Mutate state on upgraded build (update local progress & close cleanly).
    state.record_local_progress("local-1:b1", 250.0, false);
    state.on_close();

    // Rollback on a copy: verbatim 0.1.15 schemas must still read settings, credentials, index, and downloads!
    let rollback_copy = root.join("rollback-copy");
    copy_dir_recursive(&upgrade_copy, &rollback_copy);
    let rb_prefs = Prefs::at(rollback_copy.join("config").join(APP_ID).join("prefs.json"));
    let rb_settings: v0115::Settings = rb_prefs
        .get("settings")
        .expect("0.1.15 reads upgraded prefs");
    assert_eq!(rb_settings.server_sources.len(), 1);
    assert_eq!(rb_settings.local_sources.len(), 1);
    assert_eq!(rb_settings.local_progress["local-1:b1"].position, 250.0);
    assert_eq!(
        rb_settings.positions.books["srv-1:item-42"].local.seconds,
        420.5
    );
    assert_eq!(rb_settings.stats.total_minutes, 125);
    assert_eq!(rb_settings.custom_lists[0].name, "Sci-Fi");
    assert_eq!(rb_settings.local_bookmarks[0].note, "Listen again");

    let rb_cred: v0115::AuthSession = serde_json::from_slice(
        &creds
            .get_bytes(&server_credential_key("srv-1"))
            .expect("credential still present"),
    )
    .expect("0.1.15 parses AuthSession");
    assert_eq!(rb_cred.token, "tok-0115");

    let rb_db = load_db_from(
        &rollback_copy
            .join("data")
            .join(APP_ID)
            .join("library_index.json"),
    );
    assert_eq!(rb_db.sources["local-1"].len(), 1);

    let rb_manifest: v0115::Manifest = serde_json::from_slice(
        &std::fs::read(
            rollback_copy
                .join("data")
                .join(APP_ID)
                .join("downloads")
                .join(format!("b-{hash:016x}"))
                .join("manifest.json"),
        )
        .unwrap(),
    )
    .expect("0.1.15 parses manifest");
    assert_eq!(rb_manifest.tracks[0].file, "000.mp3");
    assert!(rb_manifest.tracks[0].complete);

    // Untouched 0.1.15 original remained byte-identical.
    assert_eq!(
        std::fs::read(cfg_dir.join("prefs.json")).unwrap(),
        baseline_prefs_before
    );
    let _ = std::fs::remove_dir_all(&root);
}

fn large_library_state(dir: &std::path::Path, count: usize) -> State {
    let mut state = State::default();
    state.attach_storage_for_test(
        Prefs::at(dir.join("prefs.json")),
        dir.join("library_index.json"),
        Arc::new(FaultyCredentials::new()),
        None,
    );
    state.onboarding.open = false;
    state.local_sources.push(LocalSourceConfig {
        id: "local-1".into(),
        name: "Large".into(),
        path: "/tmp/large".into(),
        grouping: GroupingMode::Auto,
        enabled: true,
    });
    state.server_sources.push(ServerSourceConfig {
        media_type: "book".into(),
        auth_kind: crate::sources::ServerAuthKind::Password,
        user_context: None,
        id: "srv-1".into(),
        name: "ABS".into(),
        server: "https://abs.example.test".into(),
        username: "alice".into(),
        library_id: Some("lib-1".into()),
        library_name: Some("Books".into()),
        enabled: true,
    });
    let mut local_books = Vec::with_capacity(count);
    for i in 0..count {
        let id = format!("local-1:book-{i:04}");
        state.scanned_books.insert(
            id.clone(),
            PersistedBook {
                ebook: Default::default(),
                id: id.clone(),
                source_id: "local-1".into(),
                title: format!("Book {i}"),
                subtitle: String::new(),
                author: "Author".into(),
                narrator: "Narrator".into(),
                description: "Long description ".repeat(10),
                series: "Series".into(),
                genres: vec!["Fiction".into()],
                year: "2024".into(),
                language: "en".into(),
                duration: 3600.0,
                added_at: i as u64,
                cover_path: None,
                cover_uri: None,
                has_embedded_cover: false,
                fingerprint: 1000 + i as u64,
                metadata_complete: true,
                tracks: vec![PersistedTrack {
                    path: format!("/tmp/large/book-{i:04}/01.mp3"),
                    uri: None,
                    title: "01.mp3".into(),
                    start_offset: 0.0,
                    duration: 3600.0,
                    file_size: Some(1_000_000),
                    modified_ms: Some(1_700_000_000_000),
                    playable: Some(true),
                }],
                chapters: vec![PersistedChapter {
                    id: 0,
                    title: "Ch 1".into(),
                    start: 0.0,
                    end: 3600.0,
                }],
            }
            .into_scanned(),
        );
        state.local_progress.insert(
            id.clone(),
            LocalProgress {
                ebook_location: Default::default(),
                ebook_progress: Default::default(),
                last_read_at: Default::default(),
                position: 10.0,
                finished: false,
                updated_at: 1_700_000_000_000,
            },
        );
        local_books.push(crate::sources::book_from_scanned(
            &state.scanned_books[&id],
            "Large",
            state.local_progress.get(&id),
        ));
    }
    state.source_books.insert("local-1".into(), local_books);
    let mut srv_book = crate::model::demo_books().remove(0);
    srv_book.id = "srv-1:target".into();
    srv_book.source_id = "srv-1".into();
    srv_book.source_kind = SourceKind::Server;
    srv_book.remote_id = Some("target".into());
    srv_book.duration = 7200.0;
    srv_book.position = 0.0;
    state
        .source_books
        .insert("srv-1".into(), vec![srv_book.clone()]);
    state.rebuild_merged_catalog();
    state.custom_lists.push(CustomList {
        id: "list-1".into(),
        name: "Big List".into(),
        book_ids: (0..count).map(|i| format!("local-1:book-{i:04}")).collect(),
    });
    state.player.load_demo(srv_book, 0.0, false);
    state
}

#[test]
fn ten_background_transitions_avoid_index_and_prefs_rewrites_and_restore_final_seek() {
    let dir = temp_dir("bg-writes");
    let mut state = large_library_state(&dir, 400);
    state.save_library_db();
    state.mark_prefs_dirty();
    state.on_close();

    // Wait briefly if background save_library_db is settling, then snapshot baseline counters.
    let start_wait = Instant::now();
    while state.storage_write_counts().2 == 0 && start_wait.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let baseline_counts = state.storage_write_counts();
    assert_eq!(baseline_counts.2, 1, "initial index written once");
    assert_eq!(baseline_counts.0, 1, "initial prefs written once");
    let index_mtime_before = std::fs::metadata(dir.join("library_index.json"))
        .unwrap()
        .modified()
        .unwrap();
    let prefs_size = std::fs::metadata(dir.join("prefs.json")).unwrap().len();
    let index_size = std::fs::metadata(dir.join("library_index.json"))
        .unwrap()
        .len();

    // 1. Ten background transitions on an unchanged library: zero writes, sub-millisecond latency.
    let t0 = Instant::now();
    for _ in 0..10 {
        state.on_visibility(false);
        state.on_visibility(true);
    }
    let unchanged_elapsed = t0.elapsed();
    let after_unchanged = state.storage_write_counts();
    assert_eq!(
        after_unchanged, baseline_counts,
        "ten unchanged background transitions must produce zero prefs/progress/index writes"
    );
    assert_eq!(
        std::fs::metadata(dir.join("library_index.json"))
            .unwrap()
            .modified()
            .unwrap(),
        index_mtime_before
    );

    // 2. Ten background transitions where ONLY seek progress changes each time.
    let t1 = Instant::now();
    for step in 1..=10 {
        state.player.seek(100.0 + f64::from(step) * 25.0);
        state.on_visibility(false);
        state.on_visibility(true);
    }
    state.player.seek(432.5);
    state.on_visibility(false);
    let progress_elapsed = t1.elapsed();

    let after_seeks = state.storage_write_counts();
    assert_eq!(
        after_seeks.2, baseline_counts.2,
        "progress-only backgrounding must never rewrite library_index.json (index_size={index_size})"
    );
    assert_eq!(
        after_seeks.0, baseline_counts.0,
        "progress-only backgrounding must never rewrite full prefs.json (prefs_size={prefs_size})"
    );
    assert!(
        after_seeks.1 > baseline_counts.1 && after_seeks.1 <= baseline_counts.1 + 11,
        "expected small dirty progress writes only, got {:?}",
        after_seeks
    );
    let progress_size = std::fs::metadata(dir.join("progress.json")).unwrap().len();
    assert!(
        progress_size * 20 < prefs_size && progress_size * 50 < index_size,
        "progress.json ({progress_size} B) must stay tiny compared to prefs ({prefs_size} B) and index ({index_size} B); unchanged={unchanged_elapsed:?}, seeks={progress_elapsed:?}"
    );
    eprintln!(
        "measure: index={}B prefs={}B progress={}B | unchanged10=({:?}, writes={:?}) | seek10+1=({:?}, writes={:?})",
        index_size,
        prefs_size,
        progress_size,
        unchanged_elapsed,
        (
            after_unchanged.0 - baseline_counts.0,
            after_unchanged.1 - baseline_counts.1,
            after_unchanged.2 - baseline_counts.2
        ),
        progress_elapsed,
        (
            after_seeks.0 - baseline_counts.0,
            after_seeks.1 - baseline_counts.1,
            after_seeks.2 - baseline_counts.2
        ),
    );

    // 3. Forced exit (drop without on_close), then relaunch: final seek 432.5 must be restored.
    drop(state);
    let restarted = load_with(
        Prefs::at(dir.join("prefs.json")),
        Arc::new(FaultyCredentials::new()),
        load_db_from(&dir.join("library_index.json")),
    );
    assert_eq!(
        restarted.settings.positions.books["srv-1:target"]
            .local
            .seconds,
        432.5
    );
    assert_eq!(
        restarted.settings.positions.last_book.as_deref(),
        Some("srv-1:target")
    );

    // Measure check summary stays fast (< 2s even under debug assertions).
    assert!(unchanged_elapsed < Duration::from_secs(1));
    assert!(progress_elapsed < Duration::from_secs(2));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn close_coordinates_with_pending_background_saves_and_folds_progress() {
    let dir = temp_dir("close-coord");
    let mut state = large_library_state(&dir, 40);
    state.set_theme(ThemeMode::Light);
    state.save_library_db();
    state.player.seek(321.25);
    state.on_visibility(false);
    let reopened = load_with(
        Prefs::at(dir.join("prefs.json")),
        Arc::new(FaultyCredentials::new()),
        load_db_from(&dir.join("library_index.json")),
    );
    assert_eq!(
        reopened.settings.positions.books["srv-1:target"]
            .local
            .seconds,
        321.25
    );
    state.player.seek(323.5);
    state.on_visibility(false);
    assert!(dir.join("progress.json").exists());

    // Immediately close while background saves may still be running.
    state.set_theme(ThemeMode::Dark);
    state.on_close();
    assert!(
        !dir.join("progress.json").exists(),
        "clean close folds dirty progress into prefs.json and removes progress.json"
    );
    let reopened = Prefs::at(dir.join("prefs.json"));
    let saved: Settings = reopened.get("settings").unwrap();
    assert_eq!(saved.theme, ThemeMode::Dark);
    assert_eq!(saved.positions.books["srv-1:target"].local.seconds, 323.5);
    let db = load_db_from(&dir.join("library_index.json"));
    assert_eq!(db.sources["local-1"].len(), 40);

    let _ = std::fs::remove_dir_all(&dir);
}
