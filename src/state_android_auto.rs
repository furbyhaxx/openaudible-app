//! Android Auto `MediaBrowserService` state bridge, session projection, transport command
//! routing, reconnect recovery and error mapping.

#[path = "state_android_auto_catalog.rs"]
mod catalog;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use hobel::{AppHandle, Tx};
use serde::Serialize;

use super::State;
use super::download_manager::DownloadStatus;
#[cfg(not(target_arch = "wasm32"))]
use super::storage;
use crate::model::SortBy;
use crate::player::RATES;
use crate::sources::{SourceKind, SourceStatus};
#[cfg(not(target_arch = "wasm32"))]
use crate::{model::Book, player::normalize_rate, sources::book_from_scanned};

pub use catalog::{
    AUTO_AUTHORS_LIST_ID, AUTO_CHAPTERS_ID, AUTO_DOWNLOADED_ID, AUTO_FAVORITES_ID, AUTO_QUEUE_ID,
    AUTO_ROOT_ID, AUTO_SERIES_LIST_ID, AUTO_TAB_CONTINUE, AUTO_TAB_LIBRARY, AUTO_TAB_LISTS,
    AUTO_TAB_RECENT, AutoBrowseItem, AutoCatalogSnapshot, AutoMediaId, AutoQueueEntry,
    AutoQueueTarget, browse_children_from, build_queue, search_items_from,
};

pub const ACTION_SKIP_BACK: &str = "oa.action.skip_back";
pub const ACTION_SKIP_FORWARD: &str = "oa.action.skip_forward";
pub const ACTION_CYCLE_RATE: &str = "oa.action.cycle_rate";
pub const ACTION_BOOKMARK: &str = "oa.action.bookmark";

const COLD_PLAY_PATIENCE: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoErrorCode {
    AppError,
    AuthExpired,
    NotSupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoErrorResolution {
    None,
    OpenApp,
    OpenAppSignIn,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AutoError {
    pub code: AutoErrorCode,
    pub message: String,
    pub resolution: AutoErrorResolution,
    pub resolution_label: Option<String>,
}

impl AutoError {
    fn open_app(message: impl Into<String>) -> Self {
        Self {
            code: AutoErrorCode::AppError,
            message: message.into(),
            resolution: AutoErrorResolution::OpenApp,
            resolution_label: Some(crate::t!("auto.open_app_action").into()),
        }
    }

    fn sign_in(message: impl Into<String>) -> Self {
        Self {
            code: AutoErrorCode::AuthExpired,
            message: message.into(),
            resolution: AutoErrorResolution::OpenAppSignIn,
            resolution_label: Some(crate::t!("auto.sign_in_action").into()),
        }
    }

    fn not_supported(message: impl Into<String>) -> Self {
        Self {
            code: AutoErrorCode::NotSupported,
            message: message.into(),
            resolution: AutoErrorResolution::None,
            resolution_label: None,
        }
    }

    fn app(message: impl Into<String>) -> Self {
        Self {
            code: AutoErrorCode::AppError,
            message: message.into(),
            resolution: AutoErrorResolution::None,
            resolution_label: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AutoSessionSnapshot {
    pub attached: bool,
    pub hobel_session_active: bool,
    pub has_sources: bool,
    pub online: bool,
    pub book_id: Option<String>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: i64,
    pub has_cover: bool,
    pub playing: bool,
    pub loading: bool,
    pub position_ms: i64,
    pub rate: f32,
    pub skip_back_secs: u32,
    pub skip_fwd_secs: u32,
    pub skip_back_label: String,
    pub skip_fwd_label: String,
    pub rate_label: String,
    pub bookmark_label: String,
    pub error: Option<AutoError>,
    pub queue_title: String,
    pub queue: Vec<AutoQueueEntry>,
    pub active_queue_id: i64,
}

impl Default for AutoSessionSnapshot {
    fn default() -> Self {
        Self {
            attached: false,
            hobel_session_active: false,
            has_sources: false,
            online: true,
            book_id: None,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            duration_ms: -1,
            has_cover: false,
            playing: false,
            loading: false,
            position_ms: 0,
            rate: 1.0,
            skip_back_secs: 15,
            skip_fwd_secs: 30,
            skip_back_label: crate::tf!("auto.skip_back_short", "seconds" => 15),
            skip_fwd_label: crate::tf!("auto.skip_fwd_short", "seconds" => 30),
            rate_label: crate::tf!("auto.speed_label", "rate" => 1.0),
            bookmark_label: crate::t!("book.save_clip").into(),
            error: None,
            queue_title: String::new(),
            queue: Vec::new(),
            active_queue_id: -1,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum AutoCommand {
    Play,
    Pause,
    TogglePlayPause,
    Stop,
    NextChapter,
    PrevChapter,
    SeekToMs(i64),
    SeekBySecs(f64),
    PlayFromMediaId(String),
    PrepareFromMediaId(String),
    PlayFromSearch(String),
    PrepareFromSearch(String),
    SkipToQueueItem(i64),
    SetPlaybackSpeed(f32),
    CustomAction(String),
    ClientConnected,
}

impl AutoCommand {
    pub fn from_bridge_call(kind: i32, arg: Option<String>, value: f64) -> Option<Self> {
        match kind {
            0 => Some(Self::Play),
            1 => Some(Self::Pause),
            2 => Some(Self::TogglePlayPause),
            3 => Some(Self::Stop),
            4 => Some(Self::NextChapter),
            5 => Some(Self::PrevChapter),
            6 => Some(Self::SeekToMs(value.round() as i64)),
            7 => Some(Self::SeekBySecs(value)),
            8 => Some(Self::PlayFromMediaId(arg?)),
            9 => Some(Self::PrepareFromMediaId(arg?)),
            10 => Some(Self::PlayFromSearch(arg.unwrap_or_default())),
            11 => Some(Self::PrepareFromSearch(arg.unwrap_or_default())),
            12 => Some(Self::SkipToQueueItem(value.round() as i64)),
            13 => Some(Self::SetPlaybackSpeed(value as f32)),
            14 => Some(Self::CustomAction(arg?)),
            15 => Some(Self::ClientConnected),
            _ => None,
        }
    }
}

#[derive(Default)]
struct SharedAutoState {
    handle: Option<AppHandle<State>>,
    catalog: AutoCatalogSnapshot,
    session: AutoSessionSnapshot,
    queue_targets: Vec<(i64, AutoQueueTarget)>,
    covers: HashMap<String, Arc<[u8]>>,
    cover_revisions: HashMap<String, String>,
    explicit_error: Option<AutoError>,
    pending_cold_play: Option<(String, Instant)>,
    cold_hydrated: bool,
    listener: Option<Arc<dyn Fn(bool, bool) + Send + Sync>>,
    last_catalog_sig: Option<CatalogSig>,
    last_session_sig: Option<SessionSig>,
}

#[derive(PartialEq)]
struct CatalogSig {
    books_ptr: usize,
    books_len: usize,
    queue_len: usize,
    favorites_len: usize,
    lists_len: usize,
    sort_by: SortBy,
    online: bool,
    has_sources: bool,
    demo_mode: bool,
    active_book_id: Option<String>,
    active_chapters: usize,
    on_device_len: usize,
    downloading_len: usize,
    signed_out_len: usize,
}

#[derive(PartialEq)]
struct SessionSig {
    attached: bool,
    hobel_session_active: bool,
    has_sources: bool,
    online: bool,
    book_id: Option<String>,
    playing: bool,
    loading: bool,
    chapter_index: Option<usize>,
    position_ms: i64,
    rate_bits: u32,
    skip: (u32, u32),
    has_cover: bool,
    error: Option<AutoError>,
    queue_len: usize,
    active_queue_id: i64,
}

static SHARED: LazyLock<Mutex<SharedAutoState>> =
    LazyLock::new(|| Mutex::new(SharedAutoState::default()));

fn shared() -> MutexGuard<'static, SharedAutoState> {
    SHARED.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(any(target_os = "android", test))]
#[cfg(target_os = "android")]
pub(crate) fn set_change_listener(listener: Arc<dyn Fn(bool, bool) + Send + Sync>) {
    shared().listener = Some(listener);
}

fn notify_listener(listener: Option<Arc<dyn Fn(bool, bool) + Send + Sync>>, cat: bool, play: bool) {
    if (cat || play)
        && let Some(cb) = listener
    {
        cb(cat, play);
    }
}

pub fn attach_app(handle: AppHandle<State>) {
    let mut guard = shared();
    guard.handle = Some(handle);
    if matches!(
        guard.explicit_error.as_ref().map(|e| e.resolution),
        Some(AutoErrorResolution::OpenApp)
    ) {
        guard.explicit_error = None;
    }
}

pub fn detach_app() {
    let mut guard = shared();
    guard.handle = None;
    guard.session.attached = false;
    guard.session.hobel_session_active = false;
    guard.session.playing = false;
    guard.session.loading = false;
    guard.last_session_sig = None;
    let listener = guard.listener.clone();
    drop(guard);
    notify_listener(listener, false, true);
}

pub fn store_cover(id: &str, bytes: Arc<[u8]>) {
    let mut guard = shared();
    if guard
        .covers
        .get(id)
        .is_some_and(|cur| Arc::ptr_eq(cur, &bytes))
    {
        return;
    }
    if guard.covers.len() > 256 {
        let active_id = guard.session.book_id.clone();
        guard
            .covers
            .retain(|k, _| active_id.as_deref() == Some(k.as_str()));
    }
    guard.covers.insert(id.to_owned(), bytes);
}

#[cfg(not(target_arch = "wasm32"))]
pub fn cover_bytes(book_id: &str) -> Option<Vec<u8>> {
    let (mem, cache_rev) = {
        let guard = shared();
        let mem = guard.covers.get(book_id).map(|b| b.as_ref().to_vec());
        let rev = guard.cover_revisions.get(book_id).cloned();
        (mem, rev)
    };
    if mem.is_some() {
        return mem;
    }
    if let Some(key) = cache_rev
        && let Some(bytes) = crate::library_db::read_cached_cover(&key)
    {
        return Some(bytes);
    }
    crate::library_db::read_cached_cover(book_id)
}

#[cfg(target_arch = "wasm32")]
pub fn cover_bytes(_book_id: &str) -> Option<Vec<u8>> {
    None
}

/// Loads persisted catalog/settings from disk when Android Auto binds before `HobelView` starts.
#[cfg(not(target_arch = "wasm32"))]
pub fn ensure_cold_hydrated() {
    {
        let mut guard = shared();
        if guard.handle.is_some() || guard.cold_hydrated {
            return;
        }
        guard.cold_hydrated = true;
    }
    std::thread::Builder::new()
        .name("aa-cold-hydrate".into())
        .spawn(|| {
            let loaded = storage::load();
            let store = crate::downloads::Store::open_default();
            store.load();
            let mut books: Vec<Book> = Vec::new();
            let mut on_device_ids = HashSet::new();
            let mut cover_revisions = HashMap::new();
            let mut signed_out_sources = HashSet::new();
            let mut seen_ids = HashSet::new();

            for src in &loaded.settings.local_sources {
                if !src.enabled {
                    continue;
                }
                if let Some(persisted) = loaded.library_db.sources.get(&src.id) {
                    for item in persisted {
                        let scanned = item.clone().into_scanned();
                        cover_revisions.insert(
                            scanned.id.clone(),
                            format!("{}:{}", scanned.id, scanned.cover_revision()),
                        );
                        let mut book = book_from_scanned(
                            &scanned,
                            &src.name,
                            loaded.settings.local_progress.get(&scanned.id),
                        );
                        if !book.ebook_only && seen_ids.insert(book.id.clone()) {
                            if let Some((pos, fin)) =
                                loaded.settings.positions.saved_point(&book.id)
                            {
                                book.position = pos;
                                book.finished = fin;
                            }
                            on_device_ids.insert(book.id.clone());
                            books.push(book);
                        }
                    }
                }
            }

            for src in &loaded.settings.server_sources {
                if src.enabled && !loaded.sessions.contains_key(&src.id) {
                    signed_out_sources.insert(src.id.clone());
                }
            }

            for manifest in store.manifests() {
                if manifest.complete() && seen_ids.insert(manifest.book.id.clone()) {
                    let mut book = manifest.book;
                    if let Some((pos, fin)) = loaded.settings.positions.saved_point(&book.id) {
                        book.position = pos;
                        book.finished = fin;
                    }
                    on_device_ids.insert(book.id.clone());
                    books.push(book);
                }
            }

            let has_sources = !loaded.settings.local_sources.is_empty()
                || !loaded.settings.server_sources.is_empty();
            let skip = loaded
                .settings
                .skip
                .filter(|(b, f)| (5..=120).contains(b) && (5..=120).contains(f))
                .unwrap_or((15, 30));
            let rate = loaded.settings.rate.map(normalize_rate).unwrap_or(1.0);

            let mut guard = shared();
            if guard.handle.is_some() {
                return;
            }
            guard.cover_revisions = cover_revisions;
            guard.catalog = AutoCatalogSnapshot {
                books: Arc::new(books),
                queue_ids: loaded.settings.queue,
                favorite_ids: loaded.settings.favorites,
                custom_lists: loaded.settings.custom_lists,
                sort_by: loaded.settings.sort_by,
                online: hobel::connectivity::current().online(),
                has_sources,
                demo_mode: false,
                on_device_ids,
                downloading_ids: HashSet::new(),
                signed_out_sources,
                active_book: None,
                detail_chapters: HashMap::new(),
            };
            guard.session.has_sources = has_sources;
            guard.session.online = guard.catalog.online;
            guard.session.rate = rate;
            guard.session.skip_back_secs = skip.0;
            guard.session.skip_fwd_secs = skip.1;
            guard.session.skip_back_label = crate::tf!("auto.skip_back_short", "seconds" => skip.0);
            guard.session.skip_fwd_label = crate::tf!("auto.skip_fwd_short", "seconds" => skip.1);
            guard.session.rate_label = format_rate_label(rate);
            let listener = guard.listener.clone();
            drop(guard);
            notify_listener(listener, true, true);
        })
        .ok();
}

pub fn session_snapshot() -> AutoSessionSnapshot {
    shared().session.clone()
}

pub fn browse_children(parent_id: &str) -> Vec<AutoBrowseItem> {
    let guard = shared();
    browse_children_from(&guard.catalog, guard.session.book_id.as_deref(), parent_id)
}

pub fn search_items(query: &str) -> Vec<AutoBrowseItem> {
    let guard = shared();
    search_items_from(&guard.catalog, query)
}

pub fn dispatch_command(cmd: AutoCommand) {
    let handle = {
        let mut guard = shared();
        if let Some(handle) = guard.handle.clone() {
            Some(handle)
        } else {
            apply_detached_command(&mut guard, cmd);
            return;
        }
    };
    if let Some(handle) = handle {
        handle.update_if(move |state, tx| {
            state.handle_auto_command(cmd, tx);
            true
        });
    }
}

fn apply_detached_command(guard: &mut SharedAutoState, cmd: AutoCommand) {
    match cmd {
        AutoCommand::ClientConnected => {
            guard.session.online = hobel::connectivity::current().online();
            let listener = guard.listener.clone();
            notify_listener(listener, false, true);
        }
        AutoCommand::Pause | AutoCommand::Stop => {
            guard.explicit_error = None;
            guard.session.error = None;
            let listener = guard.listener.clone();
            notify_listener(listener, false, true);
        }
        AutoCommand::PlayFromMediaId(raw_id) | AutoCommand::PrepareFromMediaId(raw_id) => {
            if let Some(AutoMediaId::Book(id) | AutoMediaId::Chapter { book_id: id, .. }) =
                AutoMediaId::parse(&raw_id)
            {
                guard.pending_cold_play = Some((id, Instant::now() + COLD_PLAY_PATIENCE));
            }
            let err = if !guard.catalog.has_sources {
                AutoError::open_app(crate::t!("auto.no_sources"))
            } else {
                AutoError::open_app(crate::t!("auto.open_app_to_play"))
            };
            guard.explicit_error = Some(err.clone());
            guard.session.error = Some(err);
            let listener = guard.listener.clone();
            notify_listener(listener, false, true);
        }
        AutoCommand::Play
        | AutoCommand::TogglePlayPause
        | AutoCommand::PlayFromSearch(_)
        | AutoCommand::PrepareFromSearch(_)
        | AutoCommand::NextChapter
        | AutoCommand::PrevChapter
        | AutoCommand::SeekToMs(_)
        | AutoCommand::SeekBySecs(_)
        | AutoCommand::SkipToQueueItem(_)
        | AutoCommand::SetPlaybackSpeed(_)
        | AutoCommand::CustomAction(_) => {
            let err = if !guard.catalog.has_sources {
                AutoError::open_app(crate::t!("auto.no_sources"))
            } else {
                AutoError::open_app(crate::t!("auto.open_app_to_play"))
            };
            guard.explicit_error = Some(err.clone());
            guard.session.error = Some(err);
            let listener = guard.listener.clone();
            notify_listener(listener, false, true);
        }
    }
}

fn format_rate_label(rate: f32) -> String {
    let rounded = (rate * 100.0).round() / 100.0;
    let formatted = if (rounded * 10.0).fract().abs() < 0.01 {
        format!("{rounded:.1}")
    } else {
        format!("{rounded:.2}")
    };
    crate::tf!("auto.speed_label", "rate" => formatted)
}

impl State {
    pub(crate) fn sync_android_auto(&mut self) {
        if let Some((book_id, _deadline)) = {
            let mut guard = shared();
            if guard
                .pending_cold_play
                .as_ref()
                .is_some_and(|(_, d)| Instant::now() <= *d)
                && self.is_library_ready()
            {
                let target = guard.pending_cold_play.as_ref().map(|(id, _)| id.clone());
                if target.as_deref().is_some_and(|id| self.book(id).is_some()) {
                    guard.pending_cold_play.take()
                } else {
                    None
                }
            } else {
                if guard
                    .pending_cold_play
                    .as_ref()
                    .is_some_and(|(_, d)| Instant::now() > *d)
                {
                    guard.pending_cold_play = None;
                }
                None
            }
        } && let Some(handle) = self.handle.clone()
        {
            handle.update_if(move |state, tx| {
                state.auto_play_book(&book_id, None, tx);
                true
            });
        }

        let online = self.network_status.online();
        let has_sources = self.has_configured_sources() || self.demo_mode;
        let active_book = self.player.book().cloned();
        let active_book_id = active_book.as_ref().map(|b| b.id.clone());
        let active_chapters = active_book.as_ref().map_or(0, |b| b.chapters.len());

        let mut on_device_ids = HashSet::new();
        let mut downloading_ids = HashSet::new();
        for book in self.books.iter() {
            match book.source_kind {
                SourceKind::Local => {
                    on_device_ids.insert(book.id.clone());
                }
                SourceKind::Server => match self.download_status(&book.id) {
                    DownloadStatus::Downloaded => {
                        on_device_ids.insert(book.id.clone());
                    }
                    DownloadStatus::Downloading(_)
                    | DownloadStatus::Preparing
                    | DownloadStatus::WaitingForWifi
                    | DownloadStatus::Queued => {
                        downloading_ids.insert(book.id.clone());
                    }
                    DownloadStatus::NotDownloaded
                    | DownloadStatus::Unavailable
                    | DownloadStatus::Failed => {}
                },
                SourceKind::Demo => {}
            }
        }

        let signed_out_sources: HashSet<String> = self
            .server_sources
            .iter()
            .filter(|s| s.enabled && !self.server_sessions.contains_key(&s.id))
            .map(|s| s.id.clone())
            .collect();

        let catalog_sig = CatalogSig {
            books_ptr: Arc::as_ptr(&self.books) as usize,
            books_len: self.books.len(),
            queue_len: self.queue.len(),
            favorites_len: self.favorites.len(),
            lists_len: self.custom_lists.len(),
            sort_by: self.sort_by,
            online,
            has_sources,
            demo_mode: self.demo_mode,
            active_book_id: active_book_id.clone(),
            active_chapters,
            on_device_len: on_device_ids.len(),
            downloading_len: downloading_ids.len(),
            signed_out_len: signed_out_sources.len(),
        };

        let chapter_index = self.player.chapter_index();
        let playing = self.player.is_playing();
        let loading = self.play_loading.is_some();
        let position_ms = (self.player.position().max(0.0) * 1000.0).round() as i64;
        let rate = self.player.rate;
        let skip = self.player.skip;
        let has_cover = active_book.as_ref().is_some_and(|b| {
            b.has_cover
                || self.has_loaded_cover(&b.id)
                || self.has_loaded_cover(self.library_id(&b.id))
        });

        let mut guard = shared();
        let catalog_changed = guard.last_catalog_sig.as_ref() != Some(&catalog_sig);
        if catalog_changed {
            let mut detail_chapters = HashMap::new();
            for (id, book) in &self.detail_cache {
                if !book.chapters.is_empty() {
                    detail_chapters.insert(id.clone(), book.chapters.clone());
                }
            }
            guard.catalog = AutoCatalogSnapshot {
                books: self.books.clone(),
                queue_ids: self.queue.clone(),
                favorite_ids: self.favorites.clone(),
                custom_lists: self.custom_lists.clone(),
                sort_by: self.sort_by,
                online,
                has_sources,
                demo_mode: self.demo_mode,
                on_device_ids,
                downloading_ids,
                signed_out_sources,
                active_book: active_book.clone(),
                detail_chapters,
            };
            guard.last_catalog_sig = Some(catalog_sig);
        }

        if let Some(err) = guard.explicit_error.as_ref() {
            if playing || loading {
                guard.explicit_error = None;
            } else if err.code == AutoErrorCode::AuthExpired
                && guard.catalog.signed_out_sources.is_empty()
            {
                guard.explicit_error = None;
            }
        }

        let effective_error = self
            .player
            .error
            .as_ref()
            .map(|msg| AutoError::app(msg.clone()))
            .or_else(|| guard.explicit_error.clone());

        let (queue_title, queue, queue_targets, active_queue_id) =
            build_queue(&guard.catalog, active_book.as_ref(), chapter_index);

        let attached = self.handle.is_some();
        let hobel_session_active = cfg!(target_os = "android") && attached && active_book.is_some();
        let session_sig = SessionSig {
            attached,
            hobel_session_active,
            has_sources,
            online,
            book_id: active_book_id.clone(),
            playing,
            loading,
            chapter_index,
            position_ms: if playing { 0 } else { position_ms },
            rate_bits: rate.to_bits(),
            skip,
            has_cover,
            error: effective_error.clone(),
            queue_len: queue.len(),
            active_queue_id,
        };

        let playback_changed =
            catalog_changed || guard.last_session_sig.as_ref() != Some(&session_sig);

        if playback_changed {
            let (title, artist, album, duration_ms) = if let Some(book) = active_book.as_ref() {
                let chapter_title = chapter_index
                    .and_then(|idx| book.chapters.get(idx))
                    .map(|ch| ch.title.clone());
                let subtitle = match chapter_title {
                    Some(ch) if !ch.trim().is_empty() => ch,
                    _ => book.author.clone(),
                };
                let duration = if book.duration > 0.0 {
                    (book.duration * 1000.0).round() as i64
                } else {
                    -1
                };
                (book.title.clone(), book.author.clone(), subtitle, duration)
            } else {
                (String::new(), String::new(), String::new(), -1)
            };

            guard.session = AutoSessionSnapshot {
                attached,
                hobel_session_active,
                has_sources,
                online,
                book_id: active_book_id,
                title,
                artist,
                album,
                duration_ms,
                has_cover,
                playing,
                loading,
                position_ms,
                rate,
                skip_back_secs: skip.0,
                skip_fwd_secs: skip.1,
                skip_back_label: crate::tf!("auto.skip_back_short", "seconds" => skip.0),
                skip_fwd_label: crate::tf!("auto.skip_fwd_short", "seconds" => skip.1),
                rate_label: format_rate_label(rate),
                bookmark_label: crate::t!("book.save_clip").into(),
                error: effective_error,
                queue_title,
                queue,
                active_queue_id,
            };
            guard.queue_targets = queue_targets;
            guard.last_session_sig = Some(session_sig);
        }

        let listener = guard.listener.clone();
        drop(guard);
        notify_listener(listener, catalog_changed, playback_changed);
    }

    pub(crate) fn set_auto_error(&mut self, err: Option<AutoError>) {
        let mut guard = shared();
        guard.explicit_error = err;
        guard.last_session_sig = None;
        drop(guard);
        self.sync_android_auto();
    }

    pub fn handle_auto_command(&mut self, cmd: AutoCommand, tx: &mut Tx) {
        match cmd {
            AutoCommand::ClientConnected => {
                let online = hobel::connectivity::current();
                if online != self.network_status {
                    self.network_status = online;
                }
                if online.online() {
                    let errored: Vec<String> = self
                        .server_sources
                        .iter()
                        .filter(|s| {
                            s.enabled
                                && matches!(
                                    self.source_statuses.get(&s.id),
                                    Some(SourceStatus::Error(_))
                                )
                        })
                        .map(|s| s.id.clone())
                        .collect();
                    for id in errored {
                        self.refresh_server_source(&id, tx);
                    }
                    self.flush_progress();
                }
                {
                    let mut guard = shared();
                    guard.explicit_error = None;
                    guard.last_session_sig = None;
                }
                self.sync_android_auto();
                return;
            }
            AutoCommand::Play => {
                shared().explicit_error = None;
                if self.player.error.is_some()
                    && let Some(id) = self.player.book().map(|b| b.id.clone())
                {
                    self.auto_play_book(&id, Some(self.player.position()), tx);
                } else if self.player.book().is_some() {
                    self.resume_playback(tx);
                } else if let Some(id) = self.first_resumable_book_id() {
                    self.auto_play_book(&id, None, tx);
                } else {
                    let err = if self.has_configured_sources() || self.demo_mode {
                        AutoError::app(crate::t!("auto.no_resume_book"))
                    } else {
                        AutoError::open_app(crate::t!("auto.no_sources"))
                    };
                    self.set_auto_error(Some(err));
                    return;
                }
            }
            AutoCommand::Pause => {
                shared().explicit_error = None;
                if self.player.is_playing() {
                    self.toggle_play(tx);
                }
            }
            AutoCommand::TogglePlayPause => {
                shared().explicit_error = None;
                if self.player.book().is_some() {
                    self.toggle_play(tx);
                } else if let Some(id) = self.first_resumable_book_id() {
                    self.auto_play_book(&id, None, tx);
                } else {
                    self.set_auto_error(Some(AutoError::open_app(crate::t!("auto.no_sources"))));
                    return;
                }
            }
            AutoCommand::Stop => {
                shared().explicit_error = None;
                self.cancel_play_request();
                self.sync_and_account_listening(tx.clock());
                self.update_book_position();
                self.sync_progress(tx.clock(), true);
                self.close_active_session(tx.clock());
                self.player.stop();
            }
            AutoCommand::NextChapter => {
                shared().explicit_error = None;
                if let Some(next) = self.player.chapter_index().map(|i| i + 1)
                    && self
                        .player
                        .book()
                        .is_some_and(|b| b.chapters.get(next).is_some())
                {
                    self.player.jump_to_chapter(next);
                    self.playback_changed(tx);
                }
            }
            AutoCommand::PrevChapter => {
                shared().explicit_error = None;
                if self.player.book().is_some() {
                    let prev = self.player.chapter_index().unwrap_or(0).saturating_sub(1);
                    self.player.jump_to_chapter(prev);
                    self.playback_changed(tx);
                }
            }
            AutoCommand::SeekToMs(ms) => {
                shared().explicit_error = None;
                self.player.seek((ms.max(0) as f64) / 1000.0);
                self.playback_changed(tx);
            }
            AutoCommand::SeekBySecs(delta) => {
                shared().explicit_error = None;
                self.player.sync_clock();
                self.player.seek(self.player.position() + delta);
                self.playback_changed(tx);
            }
            AutoCommand::PlayFromMediaId(raw_id) => {
                shared().explicit_error = None;
                match AutoMediaId::parse(&raw_id) {
                    Some(AutoMediaId::Book(id)) => self.auto_play_book(&id, None, tx),
                    Some(AutoMediaId::Chapter { book_id, index }) => {
                        let start = self
                            .book(&book_id)
                            .and_then(|b| b.chapters.get(index))
                            .map(|c| c.start);
                        self.auto_play_book(&book_id, start, tx);
                    }
                    _ => {
                        self.set_auto_error(Some(AutoError::not_supported(crate::t!(
                            "book.not_found"
                        ))));
                        return;
                    }
                }
            }
            AutoCommand::PrepareFromMediaId(raw_id) => {
                shared().explicit_error = None;
                match AutoMediaId::parse(&raw_id) {
                    Some(AutoMediaId::Book(id) | AutoMediaId::Chapter { book_id: id, .. }) => {
                        if let Some(err) = self.validate_auto_play(&id) {
                            self.set_auto_error(Some(err));
                            return;
                        }
                        self.request_detail(id, tx);
                    }
                    _ => {
                        self.set_auto_error(Some(AutoError::not_supported(crate::t!(
                            "book.not_found"
                        ))));
                        return;
                    }
                }
            }
            AutoCommand::PlayFromSearch(query) => {
                shared().explicit_error = None;
                if query.trim().is_empty() {
                    if let Some(id) = self.first_resumable_book_id() {
                        self.auto_play_book(&id, None, tx);
                    } else {
                        self.set_auto_error(Some(AutoError::open_app(crate::t!(
                            "auto.no_sources"
                        ))));
                        return;
                    }
                } else {
                    let catalog = shared().catalog.clone();
                    let matches = search_items_from(&catalog, &query);
                    if let Some(first) = matches.first()
                        && let Some(AutoMediaId::Book(id)) = AutoMediaId::parse(&first.media_id)
                    {
                        self.auto_play_book(&id, None, tx);
                    } else {
                        self.set_auto_error(Some(AutoError::app(crate::t!(
                            "auto.no_search_results"
                        ))));
                        return;
                    }
                }
            }
            AutoCommand::PrepareFromSearch(query) => {
                shared().explicit_error = None;
                if !query.trim().is_empty() {
                    let catalog = shared().catalog.clone();
                    let matches = search_items_from(&catalog, &query);
                    if let Some(first) = matches.first()
                        && let Some(AutoMediaId::Book(id)) = AutoMediaId::parse(&first.media_id)
                    {
                        if let Some(err) = self.validate_auto_play(&id) {
                            self.set_auto_error(Some(err));
                            return;
                        }
                        self.request_detail(id, tx);
                    } else {
                        self.set_auto_error(Some(AutoError::app(crate::t!(
                            "auto.no_search_results"
                        ))));
                        return;
                    }
                }
            }
            AutoCommand::SkipToQueueItem(queue_id) => {
                shared().explicit_error = None;
                let target = shared()
                    .queue_targets
                    .iter()
                    .find(|(id, _)| *id == queue_id)
                    .map(|(_, t)| t.clone());
                match target {
                    Some(AutoQueueTarget::Book(id)) => self.auto_play_book(&id, None, tx),
                    Some(AutoQueueTarget::Chapter { book_id, index }) => {
                        let start = self
                            .book(&book_id)
                            .and_then(|b| b.chapters.get(index))
                            .map(|c| c.start);
                        self.auto_play_book(&book_id, start, tx);
                    }
                    None => {}
                }
            }
            AutoCommand::SetPlaybackSpeed(rate) => {
                shared().explicit_error = None;
                self.player.set_rate(rate);
                self.playback_changed(tx);
            }
            AutoCommand::CustomAction(action) => {
                shared().explicit_error = None;
                match action.as_str() {
                    ACTION_SKIP_BACK => {
                        self.player.skip_back();
                        self.playback_changed(tx);
                    }
                    ACTION_SKIP_FORWARD => {
                        self.player.skip_forward();
                        self.playback_changed(tx);
                    }
                    ACTION_CYCLE_RATE => {
                        let cur = self.player.rate;
                        let next = RATES
                            .iter()
                            .copied()
                            .find(|&r| r > cur + 0.01)
                            .unwrap_or(RATES[0]);
                        self.player.set_rate(next);
                        self.playback_changed(tx);
                    }
                    ACTION_BOOKMARK => {
                        if let Some(id) = self.player.book().map(|b| b.id.clone()) {
                            self.add_bookmark(&id, tx);
                        }
                    }
                    _ => {}
                }
            }
        }
        self.sync_android_auto();
    }

    fn first_resumable_book_id(&self) -> Option<String> {
        self.player
            .book()
            .filter(|b| !b.ebook_only)
            .map(|b| b.id.clone())
            .or_else(|| {
                self.continue_listening()
                    .into_iter()
                    .map(|i| &self.books[i])
                    .find(|b| !b.ebook_only)
                    .map(|b| b.id.clone())
            })
            .or_else(|| {
                self.books
                    .iter()
                    .find(|b| !b.ebook_only)
                    .map(|b| b.id.clone())
            })
    }

    fn validate_auto_play(&self, id: &str) -> Option<AutoError> {
        let Some(book) = self.book(id) else {
            return Some(AutoError::not_supported(crate::t!("book.not_found")));
        };
        if book.ebook_only {
            return Some(AutoError::not_supported(crate::t!("book.ebook_only")));
        }
        if book.source_kind == SourceKind::Server && !self.on_device(book) {
            if !self.network_status.online() {
                return Some(AutoError::app(crate::t!("toast.not_downloaded_offline")));
            }
            if self.client_for(&book.source_id).is_none() {
                return Some(AutoError::sign_in(crate::t!("toast.sign_in_to_play")));
            }
        }
        None
    }

    pub(crate) fn auto_play_book(&mut self, id: &str, at: Option<f64>, tx: &mut Tx) {
        if let Some(err) = self.validate_auto_play(id) {
            self.set_auto_error(Some(err));
            return;
        }
        self.play_book(id, at, tx);
        self.sync_android_auto();
    }

    #[cfg(target_os = "android")]
    pub(crate) fn report_auto_play_failure(&mut self, message: &str, auth_error: bool) {
        let err = if auth_error {
            AutoError::sign_in(message)
        } else {
            AutoError::app(message)
        };
        self.set_auto_error(Some(err));
    }
}

#[cfg(test)]
#[path = "state_android_auto_tests.rs"]
mod tests;
