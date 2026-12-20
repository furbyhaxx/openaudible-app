use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use hobel::connectivity::{NetworkStatus, Subscription as NetSub};
use hobel::{
    AppHandle, AudioRouteDevice, FolderHandle, Image, ImageCache, Key, KeyEvent, Pixels, TextEdit,
    Tx, Waker,
};
use hobel_kit::{BottomSheetState, PullToRefreshState, SheetDetent, SwipeActionState, TabNav};
use serde::{Deserialize, Serialize};

use crate::i18n::LanguageMode;
use crate::local::{LocalSourceConfig, ScannedBook};
use crate::model::{
    AppTab, AuthSession, Book, BookFilter, Bookmark, CollectionKind, CustomList, LibrarySubTab,
    ListeningStats, Route, SortBy, demo_books,
};
use crate::player::PlaybackController;
use crate::sources::{LocalProgress, ServerSourceConfig, SourceStatus};

#[path = "state_admin.rs"]
pub mod admin;
#[cfg(any(test, target_os = "android"))]
#[path = "state_android_auto.rs"]
pub mod android_auto;
#[cfg(target_os = "android")]
#[path = "state_android_auto_jni.rs"]
mod android_auto_jni;
#[path = "state_podcasts.rs"]
mod podcasts;
pub use podcasts::{PodcastState, SubscribePodcastState};
#[path = "state_bookmarks.rs"]
mod bookmarks;
#[path = "state_browse.rs"]
mod browse;
#[path = "state_covers.rs"]
mod covers;
#[path = "state_downloads.rs"]
pub mod download_manager;
#[path = "state_events.rs"]
mod events;
#[path = "state_library.rs"]
mod library;
#[path = "state_network.rs"]
mod network;
#[path = "state_oidc.rs"]
mod oidc;
#[path = "state_onboarding.rs"]
mod onboarding;
#[path = "state_progress.rs"]
mod progress;
#[path = "state_reader.rs"]
pub mod reader_state;
pub use reader_state::{ReaderDoc, ReaderLoadStatus, ReaderPanel, ReaderState};
#[path = "state_receiver.rs"]
mod receiver;
#[path = "state_remote_lists.rs"]
mod remote_lists;
#[path = "state_sessions.rs"]
mod sessions;
pub use remote_lists::{
    RemoteList, RemoteListConflict, RemoteListDialog, RemoteListItem, RemoteListKind,
    RemoteListsState,
};

pub use events::EventStatus;
#[path = "state_shares.rs"]
mod shares;
#[path = "state_shortcuts.rs"]
pub mod shortcuts;
#[path = "state_sources.rs"]
mod sources;
#[path = "state_storage.rs"]
mod storage;
#[path = "state_updater.rs"]
mod updater;
#[cfg(target_arch = "wasm32")]
#[path = "state_web_downloads.rs"]
mod web_downloads;

pub use bookmarks::ClipSyncBadge;
pub use browse::{BrowseState, SearchLimit};
pub use onboarding::{OnboardingState, OnboardingStep};
pub use shares::{ShareConfirm, ShareExpiryOption, SharesState};
pub use sources::{CatalogIssue, CatalogStatus};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemeMode {
    pub fn dark(self, system: bool) -> bool {
        match self {
            Self::System => system,
            Self::Dark => true,
            Self::Light => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlayerPanel {
    #[default]
    Main,
    Rate,
    Sleep,
    Chapters,
    UpNext,
    Bookmarks,
    AudioOutput,
    Overflow,
    CarMode,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActiveDialog {
    Sort,
    Filter,
    BookMenu(String),
    ResetProgress(String),
    AddToList(Vec<String>),
    NewList(Vec<String>),
    RenameList(String),
    ShareBook(String),
    OpenShareLink,
}

pub(crate) enum RowAction {
    Play(String),
    Read(String),
    Bookmark(String),
}

pub struct State {
    pub onboarding: OnboardingState,
    pub demo_mode: bool,
    pub local_sources: Vec<LocalSourceConfig>,
    pub server_sources: Vec<ServerSourceConfig>,
    pub source_statuses: HashMap<String, SourceStatus>,
    pub source_filter: Option<String>,
    pub nav: TabNav<AppTab, Route>,
    pub sheet: BottomSheetState,
    pub panel_sheet: BottomSheetState,
    pub refresh: PullToRefreshState,
    pub books: Arc<Vec<Book>>,
    pub search: TextEdit,
    pub browse: BrowseState,
    pub filter: BookFilter,
    pub sort_by: SortBy,
    pub library_subtab: LibrarySubTab,
    pub grid_mode: bool,
    pub series_cards: bool,
    pub author_cards: bool,
    pub narrator_cards: bool,
    pub genre_cards: bool,
    pub collection_cards: bool,
    pub search_cards: bool,
    pub unplayable_files: HashMap<String, crate::playable::FileStamp>,
    pub select_mode: bool,
    pub selected_books: HashSet<String>,
    pub queue: Vec<String>,
    queue_start: Option<(String, Option<f64>)>,
    before_demo: Option<Box<storage::Settings>>,
    pub favorites: Vec<String>,
    pub custom_lists: Vec<CustomList>,
    pub remote_lists: RemoteListsState,
    pub stats: ListeningStats,
    pub active_dialog: Option<ActiveDialog>,
    pub list_name_input: TextEdit,
    pub clip_title_input: TextEdit,
    pub clip_note_input: TextEdit,
    pub sleep_custom_hours: u32,
    pub sleep_custom_minutes: u32,
    pub sleep_custom_chapters: u32,
    pub full_book_scrubber: bool,
    pub clips_sort_newest: bool,
    pub clips_composer_open: bool,
    pub car_notice_seen: bool,
    pub car_notice_open: bool,
    pub detail_desc_expanded: bool,
    pub clip_toast_until: f64,
    pub clip_editing: Option<String>,
    pub last_clip_id: Option<String>,
    pub(crate) list_undo: Option<library::ListUndo>,
    next_item_id: u64,
    car_keep_awake: bool,
    pub audio_routes: Vec<AudioRouteDevice>,
    pub audio_routes_loading: bool,
    pub receiver: receiver::ReceiverState,
    pub network_status: NetworkStatus,
    pub updater: crate::updater::UpdaterState,
    pub admin: admin::AdminState,
    pub reader_prefs: crate::reader::ReaderPrefs,
    pub reader: ReaderState,
    pub theme_mode: ThemeMode,
    /// Use the Android 12+ wallpaper palette instead of the OpenAudible colours.
    pub wallpaper_colors: bool,
    pub language_mode: LanguageMode,
    pub default_rate: f32,
    pub player: PlaybackController,
    pub downloads: download_manager::Downloads,
    #[cfg(target_arch = "wasm32")]
    browser_storage: web_downloads::BrowserStorage,
    pub player_panel: PlayerPanel,
    pub bookmarks: Vec<Bookmark>,
    pub toast_msg: Option<(u64, String)>,
    pub detail_loading: Option<String>,
    pub play_loading: Option<String>,
    pub(crate) swipe_rows: HashMap<String, SwipeActionState>,
    pub(crate) swipe_lru: VecDeque<String>,
    pub(crate) row_action: Option<RowAction>,
    pub(crate) local_progress: HashMap<String, LocalProgress>,
    pub(crate) local_timelines: HashMap<String, Vec<crate::playable::TrackSpan>>,
    pub(crate) scanned_books: HashMap<String, ScannedBook>,
    pub(crate) folder_handles: HashMap<String, FolderHandle>,
    pub(crate) server_sessions: HashMap<String, AuthSession>,
    pub(crate) source_books: HashMap<String, Vec<Book>>,
    /// Server copies of local books, keyed by the local book id: hidden from the library and
    /// played when the local files are gone.
    pub(crate) server_copies: HashMap<String, Book>,
    book_index: HashMap<String, usize>,
    handle: Option<AppHandle<Self>>,
    images: ImageCache,
    covers: VecDeque<(String, Image, Arc<[u8]>)>,
    cover_index: HashMap<String, usize>,
    covers_inflight: HashSet<String>,
    covers_missing: HashSet<String>,
    pub(crate) covers_stale: HashSet<String>,
    pub(crate) covers_retry_after: HashMap<String, u64>,
    pub(crate) cover_epoch: u64,
    pub(crate) cover_epochs: HashMap<String, u64>,
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) cover_cache_dir: Option<std::path::PathBuf>,
    cover_demand: std::cell::RefCell<Vec<String>>,
    cover_seen: std::cell::RefCell<HashSet<String>>,
    cover_wake: Option<Waker>,
    detail_cache: HashMap<String, Book>,
    detail_order: VecDeque<String>,
    source_requests: HashMap<String, u64>,
    source_sequence: u64,
    pub(crate) stale_server_sources: HashSet<String>,
    pub(crate) server_catalog_counts: HashMap<String, usize>,
    pub(crate) last_online_catalog_count: Option<usize>,
    pub credential_errors: HashSet<String>,
    connection_seq: u64,
    detail_seq: u64,
    play_seq: u64,
    play_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    toast_seq: u64,
    toast_due: f64,
    stats_clock: crate::stats::StatsClock,
    listen_tracker: crate::stats::ListenTracker,
    last_mono_clock: f64,
    next_stats_day_check: f64,
    demo_scene: bool,
    storage: storage::Storage,
    progress: progress::ProgressSync,
    pub podcasts: podcasts::PodcastState,
    sessions: sessions::SessionSync,
    events: events::EventSync,
    bookmark_sync: bookmarks::BookmarkSync,
    _net_sub: Option<NetSub>,
    pending_link: Option<shortcuts::PendingLink>,
    shortcuts_dirty: bool,
    published_shortcuts: Vec<(String, String)>,
    shown_position: (u64, u64),
    /// Minutes the sleep timer showed last, so its chip repaints as they pass.
    shown_timer_minutes: Option<u64>,
    share_fallback: std::rc::Rc<std::cell::Cell<bool>>,
    pub shares: SharesState,
}

impl Default for State {
    fn default() -> Self {
        let store = crate::downloads::Store::open_default();
        let mut player = PlaybackController::default();
        player.files = store.clone();
        Self {
            onboarding: OnboardingState::default(),
            demo_mode: false,
            local_sources: Vec::new(),
            server_sources: Vec::new(),
            source_statuses: HashMap::new(),
            source_filter: None,
            nav: initial_nav(),
            sheet: BottomSheetState::default(),
            panel_sheet: BottomSheetState::default(),
            refresh: PullToRefreshState::default(),
            books: Arc::default(),
            search: TextEdit::new(""),
            browse: BrowseState::default(),
            filter: BookFilter::All,
            sort_by: SortBy::RecentActivity,
            library_subtab: LibrarySubTab::Listen,
            grid_mode: false,
            series_cards: false,
            author_cards: false,
            narrator_cards: false,
            genre_cards: false,
            collection_cards: false,
            search_cards: false,
            unplayable_files: HashMap::new(),
            select_mode: false,
            selected_books: HashSet::new(),
            queue: Vec::new(),
            queue_start: None,
            before_demo: None,
            favorites: Vec::new(),
            custom_lists: Vec::new(),
            remote_lists: RemoteListsState::default(),
            stats: ListeningStats::default(),
            active_dialog: None,
            list_name_input: TextEdit::new(""),
            clip_title_input: TextEdit::new(""),
            clip_note_input: TextEdit::new(""),
            sleep_custom_hours: 0,
            sleep_custom_minutes: 20,
            sleep_custom_chapters: 2,
            full_book_scrubber: false,
            clips_sort_newest: true,
            clips_composer_open: false,
            car_notice_seen: false,
            car_notice_open: false,
            detail_desc_expanded: false,
            clip_toast_until: 0.0,
            clip_editing: None,
            last_clip_id: None,
            list_undo: None,
            next_item_id: 0,
            car_keep_awake: false,
            audio_routes: Vec::new(),
            audio_routes_loading: false,
            receiver: receiver::ReceiverState::default(),
            network_status: NetworkStatus::unknown(),
            updater: crate::updater::UpdaterState::new(true),
            admin: admin::AdminState::default(),
            theme_mode: ThemeMode::System,
            wallpaper_colors: false,
            language_mode: LanguageMode::System,
            default_rate: 1.0,
            player,
            downloads: download_manager::Downloads::new(store),
            #[cfg(target_arch = "wasm32")]
            browser_storage: Default::default(),
            player_panel: PlayerPanel::Main,
            reader_prefs: crate::reader::ReaderPrefs::default(),
            reader: ReaderState::default(),
            bookmarks: Vec::new(),
            toast_msg: None,
            detail_loading: None,
            play_loading: None,
            handle: None,
            swipe_rows: HashMap::new(),
            swipe_lru: VecDeque::new(),
            row_action: None,
            local_progress: HashMap::new(),
            local_timelines: HashMap::new(),
            scanned_books: HashMap::new(),
            folder_handles: HashMap::new(),
            server_sessions: HashMap::new(),
            source_books: HashMap::new(),
            server_copies: HashMap::new(),
            book_index: HashMap::new(),
            images: ImageCache::new(Arc::new(|| {})),
            covers: VecDeque::new(),
            cover_index: HashMap::new(),
            covers_inflight: HashSet::new(),
            covers_missing: HashSet::new(),
            covers_stale: HashSet::new(),
            covers_retry_after: HashMap::new(),
            cover_epoch: 0,
            cover_epochs: HashMap::new(),
            #[cfg(all(test, not(target_arch = "wasm32")))]
            cover_cache_dir: None,
            cover_demand: std::cell::RefCell::new(Vec::new()),
            cover_seen: std::cell::RefCell::new(HashSet::new()),
            cover_wake: None,
            detail_cache: HashMap::new(),
            detail_order: VecDeque::new(),
            source_requests: HashMap::new(),
            source_sequence: 0,
            stale_server_sources: HashSet::new(),
            server_catalog_counts: HashMap::new(),
            last_online_catalog_count: None,
            credential_errors: HashSet::new(),
            connection_seq: 0,
            detail_seq: 0,
            play_seq: 0,
            play_cancel: None,
            toast_seq: 0,
            toast_due: 0.0,
            stats_clock: crate::stats::StatsClock::system(),
            listen_tracker: crate::stats::ListenTracker::default(),
            last_mono_clock: 0.0,
            next_stats_day_check: 0.0,
            demo_scene: false,
            storage: storage::Storage::default(),
            progress: progress::ProgressSync::default(),
            podcasts: podcasts::PodcastState::default(),
            sessions: sessions::SessionSync::default(),
            events: events::EventSync::default(),
            bookmark_sync: bookmarks::BookmarkSync::default(),
            _net_sub: None,
            pending_link: None,
            shortcuts_dirty: true,
            published_shortcuts: Vec::new(),
            shown_position: (0, 0),
            shown_timer_minutes: None,
            share_fallback: Default::default(),
            shares: SharesState::default(),
        }
    }
}

fn initial_nav() -> TabNav<AppTab, Route> {
    TabNav::new(AppTab::Home, AppTab::ALL.map(|tab| (tab, Route::Root)))
}

impl State {
    pub fn setup(&mut self, wake: Waker) {
        self.images = ImageCache::new(wake.clone());
        self.cover_wake = Some(wake.clone());
        self.player.set_wake_if_unset(wake);
    }

    pub fn on_visibility(&mut self, visible: bool) {
        // A hidden app may have played on without a poll: take the audible position first.
        self.player.sync_clock();
        if visible {
            self.next_stats_day_check = 0.0;
            self.refresh_stats_day(self.last_mono_clock);
            self.update_book_position();
            self.check_current_position();
            self.pump_sessions();
        } else {
            self.save_reader_progress_if_due(self.last_mono_clock, true);
            self.flush_storage();
        }
    }

    pub fn on_close(&mut self) {
        self.stop_all_events();
        self.player.sync_clock();
        self.save_reader_progress_if_due(self.last_mono_clock, true);
        self.reset_receiver();
        self.finish_sessions_on_close();
        self.apply_update_on_close();
        #[cfg(target_os = "android")]
        android_auto::detach_app();
    }

    pub fn is_library_ready(&self) -> bool {
        !self.onboarding.open && (self.has_configured_sources() || self.demo_mode)
    }

    pub fn scene(&mut self, scene: &str) {
        self.demo_scene = true;
        self.theme_mode = ThemeMode::Dark;
        self.language_mode = if scene == "home-de" {
            LanguageMode::German
        } else {
            LanguageMode::English
        };
        crate::i18n::sync_locale(self.language_mode, &[]);
        if self.apply_onboarding_scene(scene) {
            return;
        }
        self.use_demo();
        match scene {
            "library" | "library-listen" => {
                self.select_tab(AppTab::Library);
                self.library_subtab = LibrarySubTab::Listen;
            }
            "library-books" => {
                self.select_tab(AppTab::Library);
                self.library_subtab = LibrarySubTab::Audiobooks;
                self.grid_mode = false;
            }
            "library-grid" => {
                self.select_tab(AppTab::Library);
                self.library_subtab = LibrarySubTab::Audiobooks;
                self.grid_mode = true;
            }
            "library-lists" => {
                self.select_tab(AppTab::Library);
                self.library_subtab = LibrarySubTab::Lists;
            }
            "sort-sheet" => {
                self.select_tab(AppTab::Library);
                self.library_subtab = LibrarySubTab::Audiobooks;
                self.grid_mode = false;
                self.active_dialog = Some(ActiveDialog::Sort);
            }
            "settings" => {
                self.select_tab(AppTab::Settings);
            }
            "detail" => {
                self.select_tab(AppTab::Library);
                self.nav.push(Route::BookDetail(self.books[0].id.clone()));
            }
            "now-playing" => self.open_player(),
            "chapters-queue" => {
                self.open_player();
                self.player_panel = PlayerPanel::Chapters;
            }
            "car-mode" => {
                self.open_player();
                self.player_panel = PlayerPanel::CarMode;
            }
            _ => {}
        }
    }

    pub fn use_demo(&mut self) {
        if self.demo_mode {
            return;
        }
        self.before_demo = Some(Box::new(self.snapshot_settings()));
        self.queue.clear();
        self.favorites.clear();
        self.custom_lists.clear();
        self.remote_lists.clear_runtime();
        self.stats = ListeningStats::default();
        self.listen_tracker.reset();
        self.reset_library();
        self.demo_mode = true;
        self.onboarding.open = false;
        self.onboarding.error = None;
        self.books = Arc::new(demo_books());
        self.rebuild_book_index();
        self.bookmarks = if self.storage.demo_bookmarks.is_empty() {
            vec![
                Bookmark {
                    id: "demo-clip-1".into(),
                    library_item_id: "lantern".into(),
                    time: 2910.0,
                    title: "Brass lantern clue".into(),
                    note: "Letter found inside the lighthouse keeper's locker.".into(),
                },
                Bookmark {
                    id: "demo-clip-2".into(),
                    library_item_id: "lantern".into(),
                    time: 7420.0,
                    title: "Storm warning".into(),
                    note: "Mention of the autumn ferry schedule.".into(),
                },
            ]
        } else {
            self.storage.demo_bookmarks.clone()
        };
        if self.favorites.is_empty() {
            self.favorites = vec!["lantern".into(), "silver".into()];
        }
        if self.queue.is_empty() {
            self.queue = vec!["wild".into(), "midnight".into(), "glass".into()];
        }
        if self.custom_lists.is_empty() {
            self.custom_lists = vec![
                CustomList {
                    id: "weekend".into(),
                    name: "Weekend Mysteries".into(),
                    book_ids: vec!["lantern".into(), "midnight".into(), "silver".into()],
                },
                CustomList {
                    id: "commute".into(),
                    name: "Short Commutes".into(),
                    book_ids: vec!["moths".into(), "atlas".into()],
                },
            ];
        }
        let wall = self.stats_clock.wall_ms(self.last_mono_clock);
        let today = wall.map(|ms| self.stats_clock.date_at(ms));
        self.stats = ListeningStats::demo(today, wall);
        self.player.load_demo(self.books[0].clone(), 0.0, false);
    }

    pub fn select_tab(&mut self, tab: AppTab) {
        self.select_mode = false;
        self.selected_books.clear();
        self.browse.highlight = None;
        self.nav.select_or_pop_to_root(tab);
    }

    pub fn open_book(&mut self, id: String, tx: &mut Tx) {
        self.active_dialog = None;
        if self.already_showing(&id) {
            return;
        }
        self.browse.highlight = None;
        self.detail_desc_expanded = false;
        self.nav.push(Route::BookDetail(id.clone()));
        self.request_detail(id, tx);
    }

    pub fn open_route(&mut self, route: Route) {
        self.active_dialog = None;
        self.select_mode = false;
        self.selected_books.clear();
        self.nav.push(route);
    }

    pub fn open_author(&mut self, author: String) {
        self.active_dialog = None;
        self.nav
            .push(Route::Collection(CollectionKind::Author(author)));
    }

    pub fn open_narrator(&mut self, narrator: String) {
        self.active_dialog = None;
        self.nav
            .push(Route::Collection(CollectionKind::Narrator(narrator)));
    }

    pub(crate) fn rebuild_book_index(&mut self) {
        self.shortcuts_dirty = true;
        self.book_index.clear();
        self.book_index.reserve(self.books.len());
        for (i, book) in self.books.iter().enumerate() {
            self.book_index.insert(book.id.clone(), i);
            if let Some(copy) = self.server_copies.get(&book.id) {
                self.book_index.insert(copy.id.clone(), i);
            }
        }
    }

    pub(crate) fn rebuild_cover_index(&mut self) {
        self.cover_index.clear();
        for (i, (key, _, _)) in self.covers.iter().enumerate() {
            self.cover_index.insert(key.clone(), i);
        }
    }

    pub fn book(&self, id: &str) -> Option<&Book> {
        self.detail_cache.get(id).or_else(|| {
            self.book_index
                .get(id)
                .and_then(|&idx| self.books.get(idx))
                .or_else(|| self.books.iter().find(|book| book.id == id))
        })
    }

    pub fn begin_cover_frame(&self) {
        self.cover_seen.borrow_mut().clear();
    }

    pub fn cover(&self, id: &str) -> Option<&Pixels> {
        {
            let mut seen = self.cover_seen.borrow_mut();
            if seen.len() < 128 {
                seen.insert(id.to_owned());
            }
        }
        if let Some(&idx) = self.cover_index.get(id)
            && let Some((_, image, _)) = self.covers.get(idx)
        {
            if self.covers_stale.contains(id)
                && !self.covers_inflight.contains(id)
                && !self.cover_backoff_active(id)
            {
                self.queue_cover_demand(id);
            }
            return Some(image.pixels());
        }
        // Record on-demand cover requests for visible books so scrolled rows load their artwork
        // without eagerly thrashing or evicting currently displayed covers.
        if !self.covers_inflight.contains(id)
            && !self.covers_missing.contains(id)
            && !self.cover_backoff_active(id)
            && (self.book(id).is_some_and(|b| b.has_cover)
                || self.podcasts.cover_target(id).is_some())
        {
            self.queue_cover_demand(id);
        }
        None
    }

    pub fn open_player(&mut self) {
        if self.player.book().is_some() {
            self.active_dialog = None;
            self.player_panel = PlayerPanel::Main;
            self.panel_sheet.close();
            self.sheet.open_with(SheetDetent::Full, &[1.0]);
        }
    }

    pub fn close_player(&mut self, tx: &mut Tx) {
        self.exit_car_mode(tx);
        self.player_panel = PlayerPanel::Main;
        self.panel_sheet.close();
        self.sheet.close();
    }

    pub fn request_car_mode(&mut self, tx: &mut Tx) {
        if self.player.book().is_none() {
            return;
        }
        self.enter_car_mode(tx);
        if !self.car_notice_seen {
            self.car_notice_open = true;
        }
    }

    pub fn accept_car_notice(&mut self) {
        self.car_notice_seen = true;
        self.car_notice_open = false;
    }

    pub fn enter_car_mode(&mut self, tx: &mut Tx) {
        if self.player.book().is_some() {
            self.panel_sheet.close();
            self.player_panel = PlayerPanel::CarMode;
            self.car_keep_awake = true;
            tx.set_keep_awake(true);
        }
    }

    pub fn exit_car_mode(&mut self, tx: &mut Tx) {
        if self.player_panel == PlayerPanel::CarMode {
            self.player_panel = PlayerPanel::Main;
        }
        self.car_notice_open = false;
        self.car_keep_awake = false;
        tx.set_keep_awake(false);
    }

    pub fn set_player_panel(&mut self, panel: PlayerPanel, tx: &mut Tx) {
        if self.player_panel == PlayerPanel::CarMode && panel != PlayerPanel::CarMode {
            self.car_notice_open = false;
            self.car_keep_awake = false;
            tx.set_keep_awake(false);
        }
        self.player_panel = panel;
        if panel == PlayerPanel::CarMode {
            self.car_keep_awake = true;
            tx.set_keep_awake(true);
        } else if panel == PlayerPanel::AudioOutput {
            self.refresh_audio_routes();
            self.refresh_receivers();
        } else if panel == PlayerPanel::Bookmarks {
            self.sync_bookmarks_for_active_book();
        }
        match panel {
            PlayerPanel::Rate => {
                self.panel_sheet
                    .open_with(SheetDetent::Fraction(0.36), &[0.36]);
            }
            PlayerPanel::Sleep => {
                self.panel_sheet
                    .open_with(SheetDetent::Fraction(0.9), &[0.9]);
            }
            PlayerPanel::AudioOutput => {
                self.panel_sheet
                    .open_with(SheetDetent::Fraction(0.78), &[0.78]);
            }
            PlayerPanel::Overflow => {
                self.panel_sheet
                    .open_with(SheetDetent::Fraction(0.9), &[0.9]);
            }
            _ => {
                self.panel_sheet.close();
            }
        }
    }

    pub fn toggle_play(&mut self, tx: &mut Tx) {
        self.cancel_play_request();
        if !self.player.is_playing() {
            self.resume_playback(tx);
            return;
        }
        self.player.sync_clock();
        self.account_listening_at(tx.clock(), true);
        self.player.pause();
        self.playback_changed(tx);
    }

    pub fn resume_playback(&mut self, tx: &mut Tx) {
        self.cancel_play_request();
        if self.player.error.is_some()
            && let Some(id) = self.player.book().map(|book| book.id.clone())
        {
            let target = self.player.retry_position();
            if self.book(&id).is_some() {
                self.play_book(&id, Some(target), tx);
            } else {
                self.player.retry(tx.clock());
                self.playback_changed(tx);
            }
            return;
        }
        if self.player.is_standby()
            && let Some(id) = self.player.book().map(|book| book.id.clone())
        {
            let pos = self.player.position();
            self.play_checked(&id, Some(pos), tx);
            return;
        }
        if let Some(book) = self.player.book()
            && self.check_before_play(&book.id.clone(), None)
        {
            return;
        }
        self.resume_checked(tx);
    }

    fn resume_checked(&mut self, tx: &mut Tx) {
        self.player.play(tx.clock());
        // Accounting and session tracking happen inside `playback_changed`.
        self.playback_changed(tx);
    }

    /// Space plays or pauses, Left and Right skip back and forward. Only keys no focused
    /// control took arrive here, and only without modifiers.
    pub fn on_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if self.reader_on_key(event, tx) {
            return true;
        }
        let mods = event.mods;
        if mods.shift
            || mods.ctrl
            || mods.alt
            || mods.cmd
            || mods.logo
            || self.player.book().is_none()
        {
            return false;
        }
        match &event.key {
            Key::Text(text) if text == " " => self.toggle_play(tx),
            Key::Left => {
                self.sync_and_account_listening(tx.clock());
                self.player.skip_back();
                self.playback_changed(tx);
            }
            Key::Right => {
                self.sync_and_account_listening(tx.clock());
                self.player.skip_forward();
                self.playback_changed(tx);
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn swipe_state(&mut self, id: &str) -> &mut SwipeActionState {
        const MAX_ACTIVE_SWIPE_ROWS: usize = 48;
        self.swipe_lru.retain(|entry| entry != id);
        if self.swipe_lru.len() == MAX_ACTIVE_SWIPE_ROWS
            && let Some(oldest) = self.swipe_lru.pop_front()
        {
            self.swipe_rows.remove(&oldest);
        }
        self.swipe_lru.push_back(id.to_owned());
        self.swipe_rows.entry(id.to_owned()).or_default()
    }

    pub fn playback_changed(&mut self, tx: &mut Tx) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((book_id, track_idx, reason)) = self.player.take_failed_cached() {
            self.invalidate_downloaded_track(&book_id, track_idx, &reason);
        }
        if let Some(failed) = self.player.take_failed_local() {
            let _ = self.player.take_failed_track();
            if !self.handle_failed_local(failed, tx)
                && let Some(err) = self.player.error.clone()
            {
                self.toast(err, tx);
            }
        }
        self.last_mono_clock = tx.clock();
        self.account_listening_at(tx.clock(), true);
        if self.player.is_playing() {
            self.ensure_session_for_loaded(tx.clock());
        }
        self.sample_listening(tx.clock());
        self.update_book_position();
        self.sync_progress(tx.clock(), true);
        self.sync_active_session(tx.clock(), true);
        self.attach_active_artwork();
        self.flush_remote_commands(tx);
        self.commit_queue_start(tx);
        self.commit_remote_queue_start();
        self.shortcuts_dirty = true;
        #[cfg(not(target_arch = "wasm32"))]
        self.cache_around_playback();
        if let Some(due) = self.player.next_wake(tx.clock(), tx.window_visible()) {
            tx.wake_at(due);
        }
        #[cfg(target_os = "android")]
        self.sync_android_auto();
    }

    /// Hands the active book the cover the library already holds, whichever source started
    /// it. A cover that arrives later reaches the player through `store_cover`.
    pub(crate) fn attach_active_artwork(&mut self) {
        let Some(id) = self.player.missing_artwork().map(str::to_owned) else {
            return;
        };
        let key = self.library_id(&id).to_owned();
        let copy_id = self.server_copies.get(&key).map(|c| c.id.clone());
        let index = self
            .cover_index
            .get(&id)
            .or_else(|| self.cover_index.get(&key))
            .or_else(|| copy_id.as_deref().and_then(|c| self.cover_index.get(c)));
        if let Some(&(_, _, ref bytes)) = index.and_then(|&index| self.covers.get(index)) {
            let bytes = bytes.clone();
            self.player.set_artwork(&id, &bytes);
            return;
        }
        if self.covers_inflight.contains(&id) || self.covers_missing.contains(&id) {
            return;
        }
        let Some(book) = self.player.book().filter(|b| b.id == id).cloned() else {
            return;
        };
        if !book.has_cover {
            return;
        }
        match book.source_kind {
            crate::sources::SourceKind::Local => self.fetch_local_covers(vec![id]),
            crate::sources::SourceKind::Server => {
                if let Some(remote_id) = book.remote_id {
                    self.fetch_server_covers(vec![(id, book.source_id, remote_id)]);
                }
            }
            crate::sources::SourceKind::Demo => {}
        }
    }

    pub(crate) fn sync_active_player_metadata(&mut self, source_id: Option<&str>) {
        let Some(active) = self.player.book().cloned() else {
            return;
        };
        if let Some(sid) = source_id
            && active.source_id != sid
            && !self
                .server_copies
                .get(&active.id)
                .is_some_and(|copy| copy.source_id == sid)
        {
            return;
        }
        let updated = self
            .detail_cache
            .get(&active.id)
            .cloned()
            .or_else(|| {
                self.source_books
                    .get(&active.source_id)
                    .and_then(|books| books.iter().find(|b| b.id == active.id).cloned())
            })
            .or_else(|| self.book(&active.id).cloned());
        if let Some(updated) = updated {
            self.player.refresh_book_metadata(&updated);
        }
    }

    pub fn toast(&mut self, title: impl Into<String>, tx: &mut Tx) {
        self.toast_seq += 1;
        self.list_undo = None;
        self.toast_msg = Some((self.toast_seq, title.into()));
        self.toast_due = tx.clock() + 3.0;
        tx.wake_at(self.toast_due);
    }

    pub fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let action = self.row_action.take();
        if self.player_panel != PlayerPanel::CarMode && self.car_keep_awake {
            self.car_keep_awake = false;
            tx.set_keep_awake(false);
        }
        let action_changed = action.is_some();
        match action {
            Some(RowAction::Play(id)) => self.play_book(&id, None, tx),
            Some(RowAction::Read(id)) => self.open_reader(id, tx),
            Some(RowAction::Bookmark(id)) => self.add_bookmark(&id, tx),
            None => {}
        }
        self.last_mono_clock = now;
        let mut changed = self.poll_playback(now, tx);
        if now >= self.next_stats_day_check {
            self.next_stats_day_check = now + 30.0;
            if self.refresh_stats_day(now) {
                changed = true;
            }
        }
        changed |= self.poll_events(now, tx);
        self.poll_progress(now);
        self.poll_sessions(now);
        self.poll_bookmarks(now);
        if self.toast_msg.is_some() && now >= self.toast_due {
            self.toast_msg = None;
            self.list_undo = None;
            changed = true;
        }
        if self.clip_toast_until > 0.0 && now >= self.clip_toast_until {
            self.clip_toast_until = 0.0;
            changed = true;
        }
        if self.poll_updater(now, tx) {
            changed = true;
        }
        if self.poll_pending_link(tx) {
            changed = true;
        }
        if self.poll_onboarding(now, tx) {
            changed = true;
        }
        if self.poll_search(now, tx) {
            changed = true;
        }
        self.poll_reveal(tx);
        self.sync_shortcuts();
        self.poll_covers(now, tx);
        self.flush_cover_demand();
        changed || action_changed
    }

    /// What the view shows of the position. The now-playing sheet shows seconds; elsewhere
    /// the position only shows as minutes left and progress bars, which a second rarely moves.
    fn position_view(&self) -> (u64, u64) {
        let position = self.player.position().max(0.0);
        if self.sheet.detent() != SheetDetent::Closed {
            return (position.floor() as u64, u64::MAX);
        }
        let Some(book) = self.player.book() else {
            return (0, 0);
        };
        let minutes_left = ((book.duration - position).max(0.0) / 60.0).ceil() as u64;
        let permille = if book.duration > 0.0 {
            (position / book.duration * 1000.0) as u64
        } else {
            0
        };
        (minutes_left, permille)
    }

    fn poll_playback(&mut self, now: f64, tx: &mut Tx) -> bool {
        let was_playing = self.player.is_playing();
        let had_error = self.player.error.is_some();
        self.flush_remote_commands(tx);
        let receiver_changed = self.poll_receiver(now, tx);
        let tick = self.player.poll_tick(now);
        self.commit_queue_start(tx);
        self.commit_remote_queue_start();
        if !was_playing
            && self.player.is_playing()
            && !tick.focus_resume
            && let Some(id) = self.player.book().map(|book| book.id.clone())
            && self.check_before_play(&id, None)
        {
            self.player.pause();
            self.listen_tracker.clear_sample();
            return true;
        }
        let mut changed = tick.status | receiver_changed;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((book_id, track_idx, reason)) = self.player.take_failed_cached() {
            self.invalidate_downloaded_track(&book_id, track_idx, &reason);
            changed = true;
        }
        let mut recovered = false;
        if let Some(failed) = self.player.take_failed_local() {
            let _ = self.player.take_failed_track();
            recovered = self.handle_failed_local(failed, tx);
            changed = true;
        }
        if !recovered
            && !had_error
            && let Some(err) = self.player.error_message().map(str::to_owned)
        {
            self.toast(err, tx);
            changed = true;
        }
        self.sample_listening(now);
        if self.account_listening_at(now, true) {
            changed = true;
        }
        if tick.sought || tick.status || tick.second || changed {
            if was_playing != self.player.is_playing() {
                self.update_book_position();
            }
            let paused_now = was_playing && !self.player.is_playing();
            let checkpoint = paused_now || tick.sought;
            self.sync_progress(now, checkpoint);
            if paused_now && self.player.just_finished() {
                self.close_active_session(now);
            } else {
                self.sync_active_session(now, checkpoint);
            }
            if was_playing && !tick.slept && self.player.just_finished() {
                if let Some(next_id) = self.next_remote_queued_id() {
                    self.play_remote_queued(&next_id, tx);
                    changed = true;
                } else if let Some(next_id) = self.queue.first().cloned()
                    && self.book(&next_id).is_some()
                {
                    self.play_queued(&next_id, true, tx);
                    changed = true;
                }
            }
        } else {
            self.sync_active_session(now, false);
        }
        if tick.status || tick.second || changed {
            let shown = self.position_view();
            if shown != self.shown_position {
                self.shown_position = shown;
                changed = true;
            }
        }
        let timer_minutes = self.player.sleep_timer_remaining().map(|left| {
            if left <= crate::player::SLEEP_NEAR_EXPIRY_SECS {
                (left.max(0.0).ceil() as u64).min(60)
            } else {
                60 + (left / 60.0).ceil() as u64
            }
        });
        if timer_minutes != self.shown_timer_minutes {
            self.shown_timer_minutes = timer_minutes;
            changed = true;
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.cache_around_playback();
        if let Some(due) = self.player.next_wake(now, tx.window_visible()) {
            tx.wake_at(due);
        }
        #[cfg(target_os = "android")]
        if changed || tick.second {
            self.sync_android_auto();
        }
        changed
    }

    pub(super) fn sample_listening(&mut self, now: f64) -> bool {
        let delta = self.player.take_listened(now);
        self.record_session_listening(delta, now)
    }

    /// Copies the player's position into the library. Reaching the end marks the book
    /// finished; a replay never clears that, only "Mark as unfinished" does.
    pub(crate) fn update_book_position(&mut self) {
        let Some(book) = self.player.book() else {
            return;
        };
        let id = self.library_id(&book.id).to_owned();
        let (played, source) = (book.id.clone(), book.source_id.clone());
        let position = self.player.position();
        let reached = crate::model::reached_end(position, book.duration);
        self.write_through_position(&played, &source, position, reached);
        if let Some(&idx) = self.book_index.get(&id)
            && let Some(book) = Arc::make_mut(&mut self.books).get_mut(idx)
        {
            if (book.position - position).abs() >= 0.5 {
                book.last_listened_at = crate::model::now_ms();
            }
            book.position = position;
            book.finished |= reached;
        }
        if let Some(book) = self.detail_cache.get_mut(&id) {
            book.position = position;
            book.finished |= reached;
        }
    }

    /// The library entry for a book id: the local book when `id` is its hidden server copy.
    pub(crate) fn library_id<'a>(&'a self, id: &'a str) -> &'a str {
        self.server_copies
            .iter()
            .find(|(_, copy)| copy.id == id)
            .map_or(id, |(local, _)| local.as_str())
    }

    /// Whether the player holds this book or, for a local book, its server copy.
    pub fn is_loaded(&self, id: &str) -> bool {
        self.player
            .book()
            .is_some_and(|book| self.library_id(&book.id) == self.library_id(id))
    }

    /// Whether the library shows this book as finished.
    pub(crate) fn is_finished(&self, id: &str) -> bool {
        self.book(self.library_id(id))
            .is_some_and(|book| book.finished)
    }

    pub fn leave_demo(&mut self) {
        if !self.demo_mode {
            return;
        }
        self.reset_library();
        self.demo_mode = false;
        self.listen_tracker.reset();
        if let Some(saved) = self.before_demo.take() {
            self.queue = saved.queue;
            self.favorites = saved.favorites;
            self.custom_lists = saved.custom_lists;
            self.remote_lists.apply_persisted(saved.remote_lists);
            self.stats = saved.stats;
            self.bookmarks = saved.local_bookmarks;
            self.apply_saved_bookmarks(saved.bookmark_sync);
        }
        self.refresh_stats_day(self.last_mono_clock);
        self.rebuild_merged_catalog();
        if !self.has_configured_sources() {
            self.open_onboarding_welcome();
        }
    }

    fn reset_library(&mut self) {
        self.stop_all_events();
        self.queue_start = None;
        self.server_copies.clear();
        self.connection_seq += 1;
        self.source_requests.clear();
        self.stale_server_sources.clear();
        self.detail_seq += 1;
        self.cancel_play_request();
        self.pending_link = None;
        self.nav = initial_nav();
        self.books = Arc::default();
        self.book_index.clear();
        self.covers.clear();
        self.cover_index.clear();
        self.covers_inflight.clear();
        self.covers_missing.clear();
        self.covers_stale.clear();
        self.covers_retry_after.clear();
        self.cover_epochs.clear();
        self.cover_demand.borrow_mut().clear();
        self.cover_seen.borrow_mut().clear();
        self.detail_cache.clear();
        self.detail_order.clear();
        self.swipe_rows.clear();
        self.swipe_lru.clear();
        self.detail_loading = None;
        self.search = TextEdit::new("");
        self.browse = BrowseState::default();
        self.filter = BookFilter::All;
        self.source_filter = None;
        self.select_mode = false;
        self.selected_books.clear();
        self.active_dialog = None;
        self.remote_lists.clear_ui();
        self.close_active_session(self.player.last_clock());
        self.reset_receiver();
        self.player.stop();
        self.panel_sheet.close();
        self.sheet.close();
        self.clip_toast_until = 0.0;
        self.clip_editing = None;
        self.last_clip_id = None;
        self.list_undo = None;
        self.car_notice_open = false;
        self.detail_desc_expanded = false;
        self.reader.reset();
        self.refresh.complete();
        self.reset_admin_transient();
        self.bookmarks.clear();
        self.reset_bookmark_sync_runtime();
    }

    pub(crate) fn sync_and_account_listening(&mut self, now: f64) {
        self.player.sync_clock();
        self.account_listening_at(now, true);
    }

    fn account_listening_at(&mut self, now: f64, allow_save: bool) -> bool {
        self.last_mono_clock = now;
        let active_book = self
            .player
            .book()
            .map(|book| (book.id.clone(), book.title.clone()));
        let book_ref = active_book
            .as_ref()
            .map(|(id, title)| (id.as_str(), title.as_str()));
        let outcome = self.listen_tracker.update(
            &mut self.stats,
            &self.stats_clock,
            now,
            book_ref,
            self.player.is_playing(),
            self.player.audio_started(),
            self.player.position(),
            self.player.rate,
        );
        if allow_save && outcome.should_save {
            self.save_preferences();
        }
        outcome.summary_changed
    }

    pub(crate) fn refresh_stats_day(&mut self, now: f64) -> bool {
        self.last_mono_clock = now;
        let Some(today) = self.stats_clock.today(now) else {
            return false;
        };
        self.stats.refresh_streaks(today)
    }

    pub(crate) fn flush_listening_on_close(&mut self) -> bool {
        if !self.player.is_playing() {
            return false;
        }
        let Some((id, title)) = self
            .player
            .book()
            .map(|book| (book.id.clone(), book.title.clone()))
        else {
            return false;
        };
        let position = self.player.position();
        let before = (
            self.stats.total_millis,
            self.stats.sessions,
            self.stats.streak_days,
        );
        self.listen_tracker.flush_without_mono(
            &mut self.stats,
            &self.stats_clock,
            &id,
            &title,
            position,
        );
        before
            != (
                self.stats.total_millis,
                self.stats.sessions,
                self.stats.streak_days,
            )
    }

    /// Current local calendar date used for listening statistics.
    pub fn stats_today(&self) -> Option<crate::stats::CalendarDate> {
        self.stats_clock.today(self.last_mono_clock)
    }

    /// Current listening streak in consecutive local calendar days as of today.
    pub fn current_streak_days(&self) -> u32 {
        match self.stats_today() {
            Some(today) => self.stats.streak_on(today),
            None => self.stats.streak_days,
        }
    }

    /// Whole seconds listened on this device today.
    pub fn today_listened_seconds(&self) -> u64 {
        self.stats_today()
            .map_or(0, |today| self.stats.day_seconds(today))
    }

    /// Replaces the wall-clock source used for listening stats (for controlled-clock tests).
    pub fn set_stats_clock_for_test(&mut self, clock: crate::stats::StatsClock) {
        self.stats_clock = clock;
        self.next_stats_day_check = 0.0;
        self.refresh_stats_day(self.last_mono_clock);
    }
}
