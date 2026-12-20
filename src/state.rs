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

#[path = "state_browse.rs"]
mod browse;
#[path = "state_covers.rs"]
mod covers;
#[path = "state_downloads.rs"]
pub mod download_manager;
#[path = "state_library.rs"]
mod library;
#[path = "state_network.rs"]
mod network;
#[path = "state_onboarding.rs"]
mod onboarding;
#[path = "state_progress.rs"]
mod progress;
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

pub use browse::{BrowseState, SearchLimit};
pub use onboarding::{OnboardingState, OnboardingStep};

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
    AddToList(Vec<String>),
    NewList(Vec<String>),
    RenameList(String),
}

pub(crate) enum RowAction {
    Play(String),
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
    pub network_status: NetworkStatus,
    pub updater: crate::updater::UpdaterState,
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
    cover_demand: std::cell::RefCell<Vec<String>>,
    cover_seen: std::cell::RefCell<HashSet<String>>,
    cover_wake: Option<Waker>,
    detail_cache: HashMap<String, Book>,
    detail_order: VecDeque<String>,
    source_requests: HashMap<String, u64>,
    source_sequence: u64,
    pub credential_errors: HashSet<String>,
    connection_seq: u64,
    detail_seq: u64,
    play_seq: u64,
    toast_seq: u64,
    toast_due: f64,
    listen_accum_secs: f64,
    /// Wall clock and playback position at the last listening-time sample.
    last_listen_clock: Option<(f64, f64)>,
    demo_scene: bool,
    storage: storage::Storage,
    progress: progress::ProgressSync,
    _net_sub: Option<NetSub>,
    pending_link: Option<shortcuts::PendingLink>,
    shortcuts_dirty: bool,
    published_shortcuts: Vec<(String, String)>,
    shown_position: (u64, u64),
    /// Minutes the sleep timer showed last, so its chip repaints as they pass.
    shown_timer_minutes: Option<u64>,
    share_fallback: std::rc::Rc<std::cell::Cell<bool>>,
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
            network_status: NetworkStatus::unknown(),
            updater: crate::updater::UpdaterState::new(true),
            theme_mode: ThemeMode::System,
            wallpaper_colors: false,
            language_mode: LanguageMode::System,
            default_rate: 1.0,
            player,
            downloads: download_manager::Downloads::new(store),
            #[cfg(target_arch = "wasm32")]
            browser_storage: Default::default(),
            player_panel: PlayerPanel::Main,
            bookmarks: Vec::new(),
            toast_msg: None,
            detail_loading: None,
            play_loading: None,
            handle: None,
            swipe_rows: HashMap::new(),
            swipe_lru: VecDeque::new(),
            row_action: None,
            local_progress: HashMap::new(),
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
            cover_demand: std::cell::RefCell::new(Vec::new()),
            cover_seen: std::cell::RefCell::new(HashSet::new()),
            cover_wake: None,
            detail_cache: HashMap::new(),
            detail_order: VecDeque::new(),
            source_requests: HashMap::new(),
            source_sequence: 0,
            credential_errors: HashSet::new(),
            connection_seq: 0,
            detail_seq: 0,
            play_seq: 0,
            toast_seq: 0,
            toast_due: 0.0,
            listen_accum_secs: 0.0,
            last_listen_clock: None,
            demo_scene: false,
            storage: storage::Storage::default(),
            progress: progress::ProgressSync::default(),
            _net_sub: None,
            pending_link: None,
            shortcuts_dirty: true,
            published_shortcuts: Vec::new(),
            shown_position: (0, 0),
            shown_timer_minutes: None,
            share_fallback: Default::default(),
        }
    }
}

fn initial_nav() -> TabNav<AppTab, Route> {
    TabNav::new(AppTab::Home, AppTab::ALL.map(|tab| (tab, Route::Root)))
}

impl State {
    pub fn setup(&mut self, wake: Waker) {
        self.images = ImageCache::new(wake.clone());
        self.cover_wake = Some(wake);
    }

    pub fn on_visibility(&mut self, visible: bool) {
        // A hidden app may have played on without a poll: take the audible position first.
        self.player.sync_clock();
        if visible {
            self.update_book_position();
            self.check_current_position();
        } else {
            self.flush_storage();
        }
    }

    pub fn on_close(&mut self) {
        self.flush_storage();
        self.apply_update_on_close();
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
        self.stats = ListeningStats::default();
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
        if self.stats.total_minutes == 0 {
            self.stats = ListeningStats {
                total_minutes: 842,
                streak_days: 14,
                sessions: 29,
            };
        }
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
            return Some(image.pixels());
        }
        // Record on-demand cover requests for visible books so scrolled rows load their artwork
        // without eagerly thrashing or evicting currently displayed covers.
        if !self.covers_inflight.contains(id)
            && !self.covers_missing.contains(id)
            && self.book(id).is_some_and(|b| b.has_cover)
        {
            let mut demand = self.cover_demand.borrow_mut();
            let was_empty = demand.is_empty();
            if demand.len() < 32 && !demand.iter().any(|existing| existing == id) {
                demand.push(id.to_owned());
                if was_empty && let Some(wake) = &self.cover_wake {
                    wake();
                }
            }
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
            PlayerPanel::Overflow | PlayerPanel::AudioOutput => {
                self.panel_sheet
                    .open_with(SheetDetent::Fraction(0.58), &[0.58]);
            }
            _ => {
                self.panel_sheet.close();
            }
        }
    }

    pub fn toggle_play(&mut self, tx: &mut Tx) {
        self.cancel_play_request();
        if self.player.error.is_some()
            && let Some(id) = self.player.book().map(|book| book.id.clone())
        {
            self.play_book(&id, Some(self.player.position()), tx);
            return;
        }
        if !self.player.is_playing() {
            self.resume_playback(tx);
            return;
        }
        self.player.pause();
        self.last_listen_clock = None;
        self.playback_changed(tx);
    }

    pub fn resume_playback(&mut self, tx: &mut Tx) {
        self.cancel_play_request();
        if let Some(book) = self.player.book()
            && self.check_before_play(&book.id.clone(), None)
        {
            return;
        }
        self.resume_checked(tx);
    }

    fn resume_checked(&mut self, tx: &mut Tx) {
        self.player.play(tx.clock());
        if self.player.is_playing() {
            self.last_listen_clock = Some((tx.clock(), self.player.position()));
            self.stats.sessions = self.stats.sessions.saturating_add(1);
            if self.stats.streak_days == 0 {
                self.stats.streak_days = 1;
            }
        } else {
            self.last_listen_clock = None;
        }
        self.playback_changed(tx);
    }

    /// Space plays or pauses, Left and Right skip back and forward. Only keys no focused
    /// control took arrive here, and only without modifiers.
    pub fn on_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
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
                self.player.skip_back();
                self.playback_changed(tx);
            }
            Key::Right => {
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
        self.update_book_position();
        self.sync_progress(tx.clock(), true);
        self.attach_active_artwork();
        self.commit_queue_start(tx);
        self.shortcuts_dirty = true;
        #[cfg(not(target_arch = "wasm32"))]
        self.cache_around_playback();
        if let Some(due) = self.player.next_wake(tx.clock(), tx.window_visible()) {
            tx.wake_at(due);
        }
    }

    /// Hands the active book the cover the library already holds, whichever source started
    /// it. A cover that arrives later reaches the player through `store_cover`.
    fn attach_active_artwork(&mut self) {
        let Some(id) = self.player.missing_artwork().map(str::to_owned) else {
            return;
        };
        let key = self.library_id(&id).to_owned();
        let index = self
            .cover_index
            .get(&id)
            .or_else(|| self.cover_index.get(&key));
        if let Some(&(_, _, ref bytes)) = index.and_then(|&index| self.covers.get(index)) {
            let bytes = bytes.clone();
            self.player.set_artwork(&id, &bytes);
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
            Some(RowAction::Bookmark(id)) => self.add_bookmark(&id, tx),
            None => {}
        }
        let mut changed = self.poll_playback(now, tx);
        self.poll_progress(now);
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
        if self.poll_search(now, tx) {
            changed = true;
        }
        self.poll_reveal(tx);
        self.sync_shortcuts();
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
        let tick = self.player.poll_tick(now);
        self.commit_queue_start(tx);
        if !was_playing
            && self.player.is_playing()
            && let Some(id) = self.player.book().map(|book| book.id.clone())
            && self.check_before_play(&id, None)
        {
            self.player.pause();
            return true;
        }
        let mut changed = tick.status;
        if !had_error && let Some(err) = self.player.error.clone() {
            self.toast(err, tx);
            changed = true;
        }
        if let Some(track) = self.player.take_failed_track() {
            self.verify_failed_track(track);
        }
        if self.player.is_playing() {
            if let Some((last_clock, last_position)) = self.last_listen_clock {
                self.listen_accum_secs += crate::player::listened_secs(
                    now - last_clock,
                    self.player.position() - last_position,
                    self.player.rate,
                );
                if self.listen_accum_secs >= 60.0 {
                    let mins = (self.listen_accum_secs / 60.0).floor() as u64;
                    self.listen_accum_secs -= mins as f64 * 60.0;
                    self.stats.total_minutes = self.stats.total_minutes.saturating_add(mins);
                    if self.stats.streak_days == 0 {
                        self.stats.streak_days = 1;
                    }
                    self.save_preferences();
                    changed = true;
                }
            }
            self.last_listen_clock = Some((now, self.player.position()));
        } else {
            self.last_listen_clock = None;
        }
        if tick.status || tick.second || changed {
            if was_playing != self.player.is_playing() {
                self.update_book_position();
            }
            self.sync_progress(now, was_playing && !self.player.is_playing());
            if was_playing && !tick.slept && self.player.just_finished() {
                if let Some(next_id) = self.queue.first().cloned()
                    && self.book(&next_id).is_some()
                {
                    self.play_queued(&next_id, true, tx);
                    changed = true;
                }
            }
            let shown = self.position_view();
            if shown != self.shown_position {
                self.shown_position = shown;
                changed = true;
            }
        }
        let timer_minutes = self
            .player
            .sleep_timer_remaining()
            .map(|left| (left / 60.0).ceil() as u64);
        if timer_minutes != self.shown_timer_minutes {
            self.shown_timer_minutes = timer_minutes;
            changed = true;
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.cache_around_playback();
        if let Some(due) = self.player.next_wake(now, tx.window_visible()) {
            tx.wake_at(due);
        }
        changed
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
        self.last_listen_clock = None;
        self.listen_accum_secs = 0.0;
        if let Some(saved) = self.before_demo.take() {
            self.queue = saved.queue;
            self.favorites = saved.favorites;
            self.custom_lists = saved.custom_lists;
            self.stats = saved.stats;
            self.bookmarks = saved.local_bookmarks;
        }
        self.rebuild_merged_catalog();
        if !self.has_configured_sources() {
            self.open_onboarding_welcome();
        }
    }

    fn reset_library(&mut self) {
        self.queue_start = None;
        self.server_copies.clear();
        self.connection_seq += 1;
        self.source_requests.clear();
        self.detail_seq += 1;
        self.play_seq += 1;
        self.pending_link = None;
        self.nav = initial_nav();
        self.books = Arc::default();
        self.book_index.clear();
        self.covers.clear();
        self.cover_index.clear();
        self.covers_inflight.clear();
        self.covers_missing.clear();
        self.cover_demand.borrow_mut().clear();
        self.cover_seen.borrow_mut().clear();
        self.detail_cache.clear();
        self.detail_order.clear();
        self.swipe_rows.clear();
        self.swipe_lru.clear();
        self.detail_loading = None;
        self.play_loading = None;
        self.search = TextEdit::new("");
        self.browse = BrowseState::default();
        self.filter = BookFilter::All;
        self.source_filter = None;
        self.select_mode = false;
        self.selected_books.clear();
        self.active_dialog = None;
        self.player.stop();
        self.panel_sheet.close();
        self.sheet.close();
        self.clip_toast_until = 0.0;
        self.clip_editing = None;
        self.last_clip_id = None;
        self.list_undo = None;
        self.car_notice_open = false;
        self.detail_desc_expanded = false;
        self.refresh.complete();
        self.bookmarks.clear();
    }
}
