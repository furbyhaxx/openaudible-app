use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use hobel::test::{By, TestApp};
use hobel::{App, Key, Mods};
use hobel_kit::SheetDetent;
use open_audible::api::Client;
use open_audible::i18n::LanguageMode;
use open_audible::local::{GroupingMode, LocalSourceConfig, scan_directory};
use open_audible::model::{
    AppTab, BookFilter, CollectionKind, FacetKind, LibrarySubTab, Route, SleepTimer, SortBy,
    fmt_hms, fmt_remaining, fold_text,
};
use open_audible::sources::{LocalProgress, SourceKind};
use open_audible::state::shortcuts::play_link;
use open_audible::state::{ActiveDialog, OnboardingStep, PlayerPanel};
use open_audible::{State, spec};

#[test]
fn scoped_api_key_uses_the_server_identity_and_rejects_invalid_credentials() {
    let Ok(key) = std::env::var("OPENAUDIBLE_TEST_API_KEY") else {
        return;
    };
    let server = std::env::var("OPENAUDIBLE_TEST_SERVER").unwrap();
    pollster::block_on(async {
        let account = Client::new(&server)
            .unwrap()
            .login_with_key(key)
            .await
            .unwrap();
        assert_eq!(
            account.session.username,
            std::env::var("OPENAUDIBLE_TEST_KEY_OWNER").unwrap()
        );
        assert!(
            !Client::authorized(&account.session)
                .unwrap()
                .fetch_libraries()
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            Client::new(&server)
                .unwrap()
                .login_with_key("invalid".into())
                .await
                .is_err()
        );
    });
}

fn phone(scene: &str) -> TestApp<State> {
    let mut state = State::default();
    state.scene(scene);
    TestApp::phone(state, spec().view)
}

#[test]
fn scenes_render_with_accessible_phone_controls() {
    let snap_dir = std::env::var("OPENAUDIBLE_SNAP_DIR").ok();
    if let Some(dir) = &snap_dir {
        fs::create_dir_all(dir).unwrap();
    }
    let phone_scenes = [
        ("home", "hero-resume", "phone-home.png"),
        ("home-de", "home-series-section", "phone-home-de.png"),
        (
            "library-listen",
            "listening-stats-card",
            "phone-library-listen.png",
        ),
        (
            "library-books",
            "library-action-strip",
            "phone-library-books.png",
        ),
        ("library-grid", "library-grid", "phone-library-grid.png"),
        ("library-lists", "new-list-btn", "phone-library-lists.png"),
        ("now-playing", "now-position", "phone-now-playing.png"),
        ("chapters-queue", "tab-chapters", "phone-chapters-queue.png"),
        ("car-mode", "car-play", "phone-car-mode.png"),
        ("sort-sheet", "sort-opt-0", "phone-sort-sheet.png"),
        ("detail", "detail-play", "phone-detail.png"),
        ("settings", "settings-refresh", "phone-settings.png"),
        (
            "onboarding-welcome",
            "onboard-local",
            "phone-onboarding-welcome.png",
        ),
        (
            "onboarding-local",
            "scan-add-local",
            "phone-onboarding-local.png",
        ),
        (
            "onboarding-server",
            "sign-in",
            "phone-onboarding-server.png",
        ),
        (
            "onboarding-ready",
            "start-listening",
            "phone-onboarding-ready.png",
        ),
        (
            "sources-settings",
            "settings-add-local",
            "phone-settings-sources.png",
        ),
    ];
    for (scene, key, filename) in phone_scenes {
        let mut app = phone(scene);
        app.settle();
        app.key(key);
        app.assert_a11y_guidelines();
        assert_eq!(app.render_rgba().unwrap().0, 780);
        if let Some(dir) = &snap_dir {
            let bytes = app.render_png_bytes().unwrap();
            fs::write(format!("{dir}/{filename}"), bytes).unwrap();
        }
    }

    for (scene, key, filename) in [
        (
            "library-books",
            "library-action-strip",
            "desktop-library.png",
        ),
        ("now-playing", "now-position", "desktop-now-playing.png"),
        (
            "onboarding-welcome",
            "onboard-local",
            "desktop-onboarding-welcome.png",
        ),
        (
            "sources-settings",
            "settings-add-local",
            "desktop-settings-sources.png",
        ),
    ] {
        let mut state = State::default();
        state.scene(scene);
        let mut desktop = TestApp::new((1280.0, 800.0), state, spec().view).scale(1.0);
        desktop.settle();
        desktop.key(key);
        let (width, height, _) = desktop.render_rgba().unwrap();
        assert_eq!((width, height), (1280, 800));
        if let Some(dir) = &snap_dir {
            let bytes = desktop.render_png_bytes().unwrap();
            fs::write(format!("{dir}/{filename}"), bytes).unwrap();
        }
    }

    let mut light_state = State::default();
    light_state.scene("home");
    light_state.theme_mode = open_audible::state::ThemeMode::Light;
    let mut light_home = TestApp::phone(light_state, spec().view);
    light_home.settle();
    light_home.key("hero-resume");
    light_home.assert_a11y_guidelines();
}

#[test]
fn onboarding_wizard_flow_and_server_keyboard_clearance() {
    // First launch opens Welcome with accessible choice cards.
    let mut app = TestApp::phone(State::default(), spec().view);
    app.settle();
    assert_eq!(app.state().onboarding.step, OnboardingStep::Welcome);
    app.key("onboard-local");
    app.key("onboard-server");
    app.key("use-demo");
    app.assert_a11y_guidelines();

    // Navigate into Add Local Folder -> verify grouping buttons -> back.
    app.tap_key("onboard-local");
    app.settle();
    assert_eq!(app.state().onboarding.step, OnboardingStep::AddLocal);
    app.key("browse-local-folder");
    app.key("local-folder-path");
    app.key("scan-add-local");
    app.assert_a11y_guidelines();
    app.tap_key("grouping-Per Folder");
    app.settle();
    assert_eq!(
        app.state().onboarding.local_grouping,
        GroupingMode::PerDirectory
    );
    app.tap_key("onboard-back");
    app.settle();
    assert_eq!(app.state().onboarding.step, OnboardingStep::Welcome);

    // Navigate into Add Server -> verify a11y + 320pt keyboard clearance on Password.
    let mut kbd_state = State::default();
    kbd_state.scene("onboarding-server");
    let mut connect_kbd = TestApp::phone(kbd_state, spec().view).keyboard_inset(320.0);
    connect_kbd.settle();
    connect_kbd.tap_key("password");
    connect_kbd.settle();
    let pw_rect = connect_kbd.key("password").rect;
    assert!(
        pw_rect[1] + pw_rect[3] <= 844.0 - 320.0,
        "password input {pw_rect:?} should remain visible above 320pt keyboard"
    );

    // Demo launch from Welcome enters the library cleanly.
    app.tap_key("use-demo");
    app.settle();
    assert!(app.state().is_library_ready());
    app.key("hero-resume");
}

#[test]
fn library_subtabs_sort_multiselect_and_drilldowns() {
    let mut app = phone("home");
    app.tap_key("Library");
    app.settle();
    assert_eq!(*app.state().nav.active_tab(), AppTab::Library);
    assert_eq!(app.state().library_subtab, LibrarySubTab::Listen);

    app.tap_key("subtab-Lists");
    app.settle();
    assert_eq!(app.state().library_subtab, LibrarySubTab::Lists);
    app.tap_key("list-series");
    app.settle();
    assert!(app.state().nav.active_stack().can_pop());
    app.tap_key("group-0");
    app.settle();
    app.key("collection-view");
    app.press_back();
    app.settle();
    app.press_back();
    app.settle();
    assert!(!app.state().nav.active_stack().can_pop());

    app.tap_key("subtab-Audiobooks");
    app.settle();
    assert_eq!(app.state().library_subtab, LibrarySubTab::Audiobooks);
    app.tap_key("Finished");
    app.settle();
    assert_eq!(app.state().filter, BookFilter::Finished);
    assert!(app.find_key("book-silver").is_some());
    assert!(app.find_key("book-lantern").is_none());
    app.tap_key("Finished");
    app.settle();
    assert_eq!(app.state().filter, BookFilter::All);

    app.tap_key("open-sort");
    app.settle();
    assert_eq!(app.state().active_dialog, Some(ActiveDialog::Sort));
    app.tap_key("sort-opt-9");
    app.settle();
    assert_eq!(app.state().sort_by, SortBy::TitleAsc);
    assert_eq!(app.state().active_dialog, None);

    app.tap_key("toggle-grid");
    app.settle();
    assert!(app.state().grid_mode);
    app.key("library-grid");
    app.tap_key("toggle-grid");
    app.settle();
    assert!(!app.state().grid_mode);

    app.tap_key("toggle-select");
    app.settle();
    assert!(app.state().select_mode);
    app.tap_key("select-atlas");
    app.settle();
    assert!(app.state().selected_books.contains("atlas"));
    app.tap_key("bulk-queue");
    app.settle();
    assert!(!app.state().select_mode);
    assert!(app.state().queue.contains(&"atlas".to_string()));

    app.tap_key("book-menu-moths");
    app.settle();
    assert!(matches!(
        app.state().active_dialog,
        Some(ActiveDialog::BookMenu(_))
    ));
    app.tap_key("bm-play-next");
    app.settle();
    assert_eq!(app.state().queue.first().map(String::as_str), Some("moths"));

    app.tap_key("subtab-Lists");
    app.settle();
    assert_eq!(app.state().library_subtab, LibrarySubTab::Lists);
    app.tap_key("list-favorites");
    app.settle();
    app.key("collection-view");
    app.press_back();
    app.settle();

    app.tap_key("Search");
    app.settle();
    app.tap_key("search-input");
    app.type_text("eleanor");
    app.key("book-lantern");
    assert!(app.find_key("book-silver").is_none());
    app.press_key(Key::Escape);

    app.tap_key("Profile");
    app.settle();
    app.key("settings-refresh");
    app.tap_key("Home");
    app.settle();
    app.key("hero-resume");
    app.key("home-series-section");
    app.tap_key("home-series-0");
    app.settle();
    assert!(matches!(
        app.state().nav.active_stack().current(),
        Route::Collection(CollectionKind::Series(_))
    ));
    app.key("collection-view");
    app.press_back();
    app.settle();
    app.tap_key("all-series");
    app.settle();
    assert_eq!(app.state().nav.active_stack().current(), &Route::Series);
    app.tap_key("toggle-series-cards");
    app.settle();
    assert!(app.state().series_cards);
    app.key("browse-group-cards");
    app.press_back();
    app.settle();
}

#[test]
fn scan_progress_banner_renders_during_background_enrichment() {
    let mut state = State::default();
    state.scene("home");
    state.local_sources.push(LocalSourceConfig {
        id: "local-1".into(),
        name: "SD Card".into(),
        path: "/storage/Audiobooks".into(),
        grouping: GroupingMode::Auto,
        enabled: true,
    });
    state.source_statuses.insert(
        "local-1".into(),
        open_audible::sources::SourceStatus::Enriching {
            completed: 12,
            total: 45,
        },
    );
    let mut app = TestApp::phone(state, spec().view);
    app.settle();
    let banner = app.key("scan-progress-banner");
    assert!(
        banner
            .label
            .as_deref()
            .is_some_and(|l| l.contains("12") && l.contains("45")),
        "expected progress counts in banner label, got {:?}",
        banner.label
    );
    app.assert_a11y_guidelines();
}

#[test]
fn localization_switches_between_english_and_german() {
    let mut app = phone("home");
    app.settle();
    assert_eq!(
        app.key("all-series").label.as_deref(),
        Some("View all series")
    );

    app.runtime_mut()
        .update(|s, _| s.set_language(LanguageMode::German));
    app.settle();
    assert_eq!(
        app.key("all-series").label.as_deref(),
        Some("Alle Serien anzeigen")
    );
    assert_eq!(app.key("Library").label.as_deref(), Some("Bibliothek"));
    app.assert_a11y_guidelines();

    app.runtime_mut()
        .update(|s, _| s.set_language(LanguageMode::English));
    app.settle();
    assert_eq!(app.key("Library").label.as_deref(), Some("Library"));
}

#[test]
fn playback_controls_car_mode_queue_clips_and_sheet_drag() {
    let mut app = phone("home");
    app.tap_key("open-now-playing");
    app.settle();
    assert_eq!(app.state().sheet.detent(), SheetDetent::Full);

    app.tap_key("now-speed");
    app.settle();
    app.tap_key("rate-1.5");
    app.settle();
    assert!((app.state().player.rate - 1.5).abs() < 0.001);
    app.tap_key("rate-inc");
    app.settle();
    assert!((app.state().player.rate - 1.55).abs() < 0.001);
    // Drag down the compact Speed sheet to dismiss it back to Main.
    let handle = app.key("sheet-handle").rect;
    let from = (handle[0] + handle[2] / 2.0, handle[1] + handle[3] / 2.0);
    app.drag(from, (from.0, from.1 + 260.0), 14);
    app.settle();
    assert_eq!(app.state().player_panel, PlayerPanel::Main);

    let position = app.state().player.position();
    app.tap_key("now-back");
    assert_eq!(app.state().player.position(), position - 15.0);
    app.tap_key("now-forward");
    assert_eq!(app.state().player.position(), position + 15.0);

    app.tap_key("now-chapters");
    app.settle();
    app.tap_key("jump-chapter-1");
    assert_eq!(app.state().player.chapter_index(), Some(1));
    app.tap_key("tab-up-next");
    app.settle();
    assert_eq!(app.state().player_panel, PlayerPanel::UpNext);
    app.tap_key("panel-done");
    app.settle();

    app.tap_key("now-sleep");
    app.settle();
    app.tap_key("timer-End of chapter");
    app.settle();
    assert_eq!(app.state().player.sleep_timer(), SleepTimer::END_OF_CHAPTER);

    app.tap_key("now-sleep");
    app.settle();
    app.tap_key("sleep-hours-inc");
    app.tap_key("timer-apply-custom");
    app.settle();
    assert_eq!(app.state().player.sleep_timer(), SleepTimer::Minutes(80));

    app.tap_key("now-sleep");
    app.settle();
    app.tap_key("timer-apply-chapters");
    app.settle();
    assert_eq!(
        app.state().player.sleep_timer(),
        SleepTimer::EndOfChapters(2)
    );

    app.tap_key("now-sleep");
    app.settle();
    app.tap_key("timer-End of book");
    app.settle();
    assert_eq!(app.state().player.sleep_timer(), SleepTimer::EndOfBook);

    // Quick clip shows the white "Clip saved / Edit" snackbar over Now Playing.
    let before_clips = app.state().bookmarks.len();
    app.tap_key("now-quick-clip");
    app.settle();
    assert_eq!(app.state().bookmarks.len(), before_clips + 1);
    app.key("clip-saved-snackbar");
    app.tap_key("clip-saved-edit");
    app.settle();
    assert_eq!(app.state().player_panel, PlayerPanel::Bookmarks);
    app.tap_key("clip-title-input");
    app.type_text("Favorite quote");
    app.tap_key("save-bookmark");
    app.settle();
    app.tap_key("panel-done");
    app.settle();

    // Car Mode shows the safety notice on first entry, then exposes the giant Play/Skip/Clip page.
    app.tap_key("now-car-mode");
    app.settle();
    assert_eq!(app.state().player_panel, PlayerPanel::CarMode);
    assert!(app.state().car_notice_open);
    app.tap_key("car-safety-accept");
    app.settle();
    assert!(!app.state().car_notice_open);
    app.key("car-play");
    app.tap_key("car-exit");
    app.settle();
    assert_eq!(app.state().player_panel, PlayerPanel::Main);

    // Collapse the full-screen Now Playing page back to the main shell.
    app.tap_key("now-collapse");
    app.settle();
    assert_eq!(app.state().sheet.detent(), SheetDetent::Closed);
}

#[test]
fn demo_playback_advances_only_while_playing_and_stops_at_chapter_end() {
    let mut app = TestApp::from_app(App::new(spec()).init(|| {
        let mut s = State::default();
        s.scene("now-playing");
        s
    }));
    let position = app.state().player.position();
    app.advance(1.1);
    assert_eq!(app.state().player.position(), position);
    app.tap_key("now-play");
    app.advance(1.1);
    assert!(app.state().player.position() >= position + 1.0);
    let end = app.state().player.book().unwrap().chapters[2].end;
    app.runtime_mut().update(|s, tx| {
        s.player.seek(end - 0.3);
        s.player
            .set_sleep_timer(SleepTimer::END_OF_CHAPTER, tx.clock());
    });
    app.advance(1.1);
    assert!(!app.state().player.is_playing());
    assert_eq!(app.state().player.position(), end);
    assert_eq!(app.state().player.sleep_timer(), SleepTimer::Off);
}

#[test]
fn clock_sleep_timer_survives_the_queue_moving_on_and_then_stops_playback() {
    let mut app = running("library");
    let (id, next, duration) = {
        let books = &app.state().books;
        (books[0].id.clone(), books[1].id.clone(), books[0].duration)
    };
    let (play, queued) = (id.clone(), next.clone());
    app.runtime_mut().update(move |s, tx| {
        s.queue = vec![queued];
        s.play_book(&play, Some(duration - 4.0), tx);
        s.player.set_sleep_timer(SleepTimer::Minutes(1), tx.clock());
    });
    app.advance(6.0);
    assert_eq!(
        app.state().player.book().unwrap().id,
        next,
        "the queue started the next book"
    );
    assert!(app.state().player.is_playing());
    assert_eq!(app.state().player.sleep_timer(), SleepTimer::Minutes(1));

    app.advance(55.0);
    assert!(
        !app.state().player.is_playing(),
        "the timer stops the queued book"
    );
    assert_eq!(app.state().player.sleep_timer(), SleepTimer::Off);
}

#[test]
fn end_of_book_sleep_timer_stops_instead_of_starting_the_queue() {
    let mut app = running("library");
    let (id, next, duration) = {
        let books = &app.state().books;
        (books[0].id.clone(), books[1].id.clone(), books[0].duration)
    };
    let (play, queued) = (id.clone(), next);
    app.runtime_mut().update(move |s, tx| {
        s.queue = vec![queued];
        s.play_book(&play, Some(duration - 4.0), tx);
        s.player.set_sleep_timer(SleepTimer::EndOfBook, tx.clock());
    });
    app.advance(8.0);
    assert!(!app.state().player.is_playing());
    assert_eq!(app.state().player.book().unwrap().id, id);
    assert_eq!(app.state().queue.len(), 1, "the queue keeps its next book");
}

#[test]
fn sleep_timer_expires_without_frames_when_only_the_watchdog_polls() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    let mut player = open_audible::player::PlaybackController::default();
    let wakes = Arc::new(AtomicUsize::new(0));
    let counter = wakes.clone();
    player.setup(Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    }));
    let book = open_audible::model::demo_books().remove(0);
    player.load_demo(book, 0.0, true);
    player.set_sleep_timer(SleepTimer::Minutes(1), 0.0);
    assert!(player.is_playing());

    // No frame ever polls (a locked screen); the watchdog thread must ask for it.
    let mut waited = 0;
    while wakes.load(Ordering::SeqCst) == 0 && waited < 40 {
        std::thread::sleep(Duration::from_millis(100));
        waited += 1;
    }
    assert!(
        wakes.load(Ordering::SeqCst) > 0,
        "the watchdog asked for a poll"
    );
    assert!(player.poll_tick(61.0).slept);
    assert!(!player.is_playing());
    assert_eq!(player.sleep_timer(), SleepTimer::Off);

    std::thread::sleep(Duration::from_millis(1200));
    let settled = wakes.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(
        wakes.load(Ordering::SeqCst),
        settled,
        "the watchdog stops with the timer"
    );
}

fn running(scene: &'static str) -> TestApp<State> {
    let mut app = TestApp::from_app(App::new(spec()).init(move || {
        let mut s = State::default();
        s.scene(scene);
        s
    }));
    app.settle();
    app
}

#[test]
fn books_heard_into_the_credits_stay_finished_through_a_replay() {
    let mut app = running("library");
    let (id, other, duration) = {
        let books = &app.state().books;
        (books[0].id.clone(), books[1].id.clone(), books[0].duration)
    };
    let finished = |app: &TestApp<State>, id: &str| app.state().book(id).unwrap().finished;
    assert!(!finished(&app, &id));

    // She stops during the closing song, a minute before the end.
    let play = id.clone();
    app.runtime_mut()
        .update(move |s, tx| s.play_book(&play, Some(duration - 61.0), tx));
    app.advance(1.0);
    app.runtime_mut().update(|s, tx| s.toggle_play(tx));
    assert!(
        finished(&app, &id),
        "stopping in the credits counts as heard"
    );

    // A replay starts from the beginning and keeps the book finished.
    let (play, next) = (id.clone(), other.clone());
    app.runtime_mut().update(move |s, tx| {
        s.play_book(&next, None, tx);
        s.play_book(&play, None, tx);
    });
    assert!(app.state().player.position() < 1.0);
    app.advance(5.0);
    let replayed = app.state().player.position();
    app.runtime_mut().update(|s, tx| s.toggle_play(tx));
    assert!(finished(&app, &id), "replaying does not clear finished");

    // Coming back to it continues the replay instead of starting over.
    let (play, next) = (id.clone(), other);
    app.runtime_mut().update(move |s, tx| {
        s.play_book(&next, None, tx);
        s.play_book(&play, None, tx);
    });
    assert!((app.state().player.position() - replayed).abs() < 1.0);

    // Only "Mark as unfinished" clears it.
    let mark = id.clone();
    app.runtime_mut()
        .update(move |s, tx| s.mark_finished(vec![mark.clone()], false, tx));
    assert!(!finished(&app, &id));
}

#[test]
fn playback_text_follows_the_clock_in_and_out_of_the_player() {
    let mut app = running("now-playing");
    app.tap_key("now-play");
    app.advance(3.2);
    let (start, _) = app.state().player.chapter_bounds().unwrap();
    let elapsed = fmt_hms(app.state().player.position() - start);
    assert!(
        app.find_text(&elapsed).is_some(),
        "Now Playing shows {elapsed}"
    );

    let mut app = running("home");
    app.tap_key("mini-play");
    app.advance(125.0);
    let book = app.state().player.book().unwrap();
    let left = fmt_remaining(book.duration - app.state().player.position());
    assert!(app.find_text(&left).is_some(), "mini player shows {left}");
}

#[test]
fn keyboard_controls_playback_when_no_control_takes_the_key() {
    let mut app = running("home");
    app.press_key(Key::Text(" ".into()));
    assert!(app.state().player.is_playing());
    app.press_key(Key::Text(" ".into()));
    assert!(!app.state().player.is_playing());
    let position = app.state().player.position();
    app.press_key(Key::Left);
    assert_eq!(app.state().player.position(), position - 15.0);
    app.press_key(Key::Right);
    assert_eq!(app.state().player.position(), position + 15.0);
    app.press_key_with_mods(
        Key::Left,
        Mods {
            cmd: true,
            ..Mods::default()
        },
    );
    assert_eq!(app.state().player.position(), position + 15.0);
}

#[test]
fn launcher_link_plays_the_book_and_opens_the_player() {
    let mut app = running("library");
    let id = app.state().books[3].id.clone();
    let loaded = app.state().player.book().map(|b| b.id.clone());
    assert_ne!(loaded.as_ref(), Some(&id));
    for link in ["openaudible://play?book=missing", "https://play?book=x"] {
        app.runtime_mut().update(|s, tx| s.open_link(link, tx));
        app.settle();
        assert_eq!(app.state().player.book().map(|b| b.id.clone()), loaded);
        assert_eq!(app.state().sheet.detent(), SheetDetent::Closed);
    }
    let link = play_link(&id);
    app.runtime_mut()
        .update(move |s, tx| s.open_link(&link, tx));
    app.settle();
    assert_eq!(app.state().player.book().map(|b| b.id.clone()), Some(id));
    assert!(app.state().player.is_playing());
    assert_eq!(app.state().sheet.detent(), SheetDetent::Full);
}

#[test]
fn book_credits_open_the_author_and_narrator() {
    let mut app = phone("detail");
    app.settle();
    let book = app.state().book(&app.state().books[0].id).unwrap().clone();
    let author = app.key("detail-author-link");
    let narrator = app.key("detail-narrator-link");
    assert_eq!(author.rect[1], narrator.rect[1], "credits line up");
    app.assert_a11y_guidelines();

    app.tap_key("detail-narrator-link");
    app.settle();
    assert_eq!(
        app.state().nav.active_stack().current(),
        &Route::Collection(CollectionKind::Narrator(book.narrator.trim().into()))
    );
}

#[test]
fn wallpaper_colors_switch_appears_with_a_material_you_palette() {
    let mut app = phone("settings");
    app.settle();
    assert!(app.find_key("settings-wallpaper-colors").is_none());

    let hex = |v| hobel::color::hex(v).unwrap();
    let light = hobel::DynamicPalette {
        primary: hex("#365b96"),
        secondary: hex("#444d66"),
        tertiary: hex("#78536b"),
        surface: hex("#fefbff"),
        on_surface: hex("#1a1b1f"),
        on_surface_variant: hex("#44474f"),
    };
    let dark = hobel::DynamicPalette {
        primary: hex("#a8c8ff"),
        surface: hex("#121316"),
        on_surface: hex("#e3e2e6"),
        on_surface_variant: hex("#c4c6d0"),
        ..light
    };
    app.set_dynamic_palette(Some([light, dark]));
    app.settle();
    for _ in 0..12 {
        if app
            .find_key("settings-wallpaper-colors")
            .is_some_and(|e| e.visible[3] >= e.rect[3])
        {
            break;
        }
        app.drag((195.0, 600.0), (195.0, 300.0), 40);
        app.settle();
    }
    app.click(By::key("settings-wallpaper-colors"));
    app.settle();
    assert!(app.state().wallpaper_colors);
    app.assert_a11y_guidelines();
    if let Ok(dir) = std::env::var("OPENAUDIBLE_SNAP_DIR") {
        fs::create_dir_all(&dir).unwrap();
        let bytes = app.render_png_bytes().unwrap();
        fs::write(format!("{dir}/phone-settings-wallpaper.png"), bytes).unwrap();
    }

    app.set_dynamic_palette(None);
    app.settle();
    assert!(app.find_key("settings-wallpaper-colors").is_none());
}

struct TempLib(PathBuf);

impl TempLib {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "oa-s2-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, rel: &str, bytes: &[u8]) {
        let full = self.0.join(rel);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, bytes).unwrap();
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempLib {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn wav_bytes(seconds: f64) -> Vec<u8> {
    let sample_rate: u32 = 8_000;
    let samples = (f64::from(sample_rate) * seconds).round() as u32;
    let data_bytes = samples * 2;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    out.resize(44 + data_bytes as usize, 0);
    out
}

#[test]
fn multisource_merge_filter_local_multitrack_playback_and_server_merge() {
    let lib_a = TempLib::new("episodes");
    lib_a.write("Radio Tales/001 - Midnight Express.wav", &wav_bytes(2.0));

    let lib_b = TempLib::new("books");
    lib_b.write(
        "Ada Writer/Starlight Saga/01 - Dawn/01.wav",
        &wav_bytes(2.0),
    );
    lib_b.write(
        "Ada Writer/Starlight Saga/01 - Dawn/02.wav",
        &wav_bytes(2.0),
    );
    lib_b.write(
        "Ada Writer/Starlight Saga/01 - Dawn/metadata.json",
        br#"{"title":"Dawn of Starlight","authors":["Ada Writer"],"narrators":["Sam Voice"]}"#,
    );

    let cfg_a = LocalSourceConfig {
        id: "local-1".into(),
        name: "Episodes Folder".into(),
        path: lib_a.path().to_string_lossy().into_owned(),
        grouping: GroupingMode::Auto,
        enabled: true,
    };
    let cfg_b = LocalSourceConfig {
        id: "local-2".into(),
        name: "Novels Folder".into(),
        path: lib_b.path().to_string_lossy().into_owned(),
        grouping: GroupingMode::Auto,
        enabled: true,
    };

    let scanned_a = scan_directory(&cfg_a).unwrap();
    let scanned_b = scan_directory(&cfg_b).unwrap();
    assert_eq!(scanned_a.len(), 1);
    assert_eq!(scanned_b.len(), 1);
    assert_eq!(scanned_b[0].tracks.len(), 2);

    let mut state = State::default();
    state.install_local_source(cfg_a.clone(), scanned_a.clone(), None);
    state.install_local_source(cfg_b.clone(), scanned_b.clone(), None);
    state.onboarding.open = false;
    state.select_tab(AppTab::Library);
    state.library_subtab = LibrarySubTab::Audiobooks;
    assert_eq!(state.books.len(), 2);

    let mut app = TestApp::phone(state, spec().view);
    app.settle();
    // Source filter pills appear because 2 sources are configured.
    app.key("source-filter-pills");
    app.key("src-filter-all");
    app.key("src-filter-local-1");
    app.key("src-filter-local-2");
    app.assert_a11y_guidelines();

    // Filter down to local-2 only.
    app.tap_key("src-filter-local-2");
    app.settle();
    assert_eq!(app.state().source_filter.as_deref(), Some("local-2"));
    assert_eq!(app.state().filtered_sorted_books().len(), 1);
    assert_eq!(
        app.state().books[app.state().filtered_sorted_books()[0]].title,
        "Dawn of Starlight"
    );

    // Clear filter -> both books visible again.
    app.tap_key("src-filter-all");
    app.settle();
    assert_eq!(app.state().filtered_sorted_books().len(), 2);

    // Play the 2-track local book, seek into track 2, verify position & persistence across reload.
    let multi_id = scanned_b[0].id.clone();
    let multi_id_play = multi_id.clone();
    app.runtime_mut().update(move |s, tx| {
        s.play_book(&multi_id_play, Some(0.5), tx);
        s.player.seek(2.5);
        s.playback_changed(tx);
    });
    assert_eq!(
        app.state().player.book().map(|b| b.id.as_str()),
        Some(multi_id.as_str())
    );
    assert!((app.state().player.position() - 2.5).abs() < 0.01);

    // Also verify `flush_storage()` persists local sources, settings, and playback progress
    // synchronously into `Prefs` and restores them cleanly on a fresh `State`.
    let prefs_dir = TempLib::new("prefs-persist");
    let prefs_path = prefs_dir.path().join("prefs.json");
    let mut persisted = State::default();
    persisted.attach_prefs_for_test(hobel::prefs::Prefs::at(&prefs_path));
    persisted.set_language(LanguageMode::German);
    persisted.record_local_progress(&multi_id, 2.5, false);
    persisted.install_local_source(cfg_a.clone(), scanned_a.clone(), None);
    persisted.on_close();
    let reopened = hobel::prefs::Prefs::at(&prefs_path);
    let raw: serde_json::Value = reopened.get("settings").expect("saved settings");
    assert_eq!(raw["language"], "German");
    assert_eq!(raw["local_sources"].as_array().map(Vec::len), Some(1));
    assert!(
        raw["local_progress"][&multi_id]["position"]
            .as_f64()
            .is_some_and(|p| (p - 2.5).abs() < 0.01)
    );

    // Simulate reload with persisted LocalProgress applied on rescan.
    let mut reloaded = State::default();
    reloaded.record_local_progress(&multi_id, 2.5, false);
    reloaded.install_local_source(cfg_a, scanned_a, None);
    reloaded.install_local_source(cfg_b, scanned_b, None);
    let restored = reloaded.book(&multi_id).expect("restored book");
    assert!((restored.position - 2.5).abs() < 0.01);
    assert_eq!(restored.source_kind, SourceKind::Local);

    // If live Audiobookshelf credentials are available, merge remote + local with zero ID collisions.
    require_live_configuration();
    if let Ok(password) = std::env::var("OPENAUDIBLE_TEST_PASSWORD")
        && !password.is_empty()
    {
        let server = std::env::var("OPENAUDIBLE_TEST_SERVER")
            .unwrap_or_else(|_| "http://127.0.0.1:13378".into());
        let username = std::env::var("OPENAUDIBLE_TEST_USERNAME").unwrap_or_else(|_| "dev".into());
        let (account, library, remote_books) = pollster::block_on(async {
            let account = Client::new(&server)
                .unwrap()
                .login(&username, &password)
                .await
                .unwrap();
            let client = Client::authorized(&account.session).unwrap();
            let libraries = client.fetch_libraries().await.unwrap();
            let library = libraries.into_iter().find(|l| test_library(l)).unwrap();
            let books = client.fetch_library_items(&library.id).await.unwrap();
            (account, library, books)
        });
        let remote_count = remote_books.len();
        assert!(remote_count > 0);
        let srv_id = reloaded.add_server_source_from_catalog(
            "Home ABS".into(),
            account,
            library,
            remote_books,
        );
        assert_eq!(reloaded.books.len(), 2 + remote_count);
        let unique_ids: std::collections::HashSet<&str> =
            reloaded.books.iter().map(|b| b.id.as_str()).collect();
        assert_eq!(unique_ids.len(), reloaded.books.len());
        assert!(
            reloaded
                .books
                .iter()
                .any(|b| b.source_id == srv_id && b.source_kind == SourceKind::Server)
        );
        let _ = LocalProgress::default();
    }
}

#[test]
fn update_ready_banner_and_settings_controls_render_cleanly() {
    use open_audible::updater::{ReleaseInfo, StagedUpdate, UpdateStatus};

    let mut state = State::default();
    state.scene("home");
    state.updater.staged = Some(StagedUpdate {
        release: ReleaseInfo {
            version: "0.9.0".into(),
            tag: "v0.9.0".into(),
            notes: "New release".into(),
            html_url: "https://github.com/furbyhaxx/openaudible-app/releases/tag/v0.9.0".into(),
            asset_name: "open-audible-arm64-v8a.apk".into(),
            download_url: "https://example.invalid/open-audible-arm64-v8a.apk".into(),
            asset_size: 1024,
            sha256: None,
        },
        path: "/tmp/nonexistent-update.apk".into(),
        permission_needed: false,
    });
    let mut app = TestApp::phone(state, spec().view);
    app.settle();
    app.key("update-ready-banner");
    app.key("home-install-update");
    app.assert_a11y_guidelines();

    app.tap_key("Profile");
    app.settle();
    app.key("settings-auto-update");
    app.key("settings-install-update");
    app.key("settings-skip-update");
    app.key("settings-check-updates");
    app.assert_a11y_guidelines();

    app.tap_key("Home");
    app.settle();
    app.tap_key("home-skip-update");
    app.settle();
    assert!(app.find_key("update-ready-banner").is_none());
    assert_eq!(
        app.state().updater.skipped_version.as_deref(),
        Some("0.9.0")
    );
    assert_eq!(app.state().updater.status, UpdateStatus::Idle);
    assert!(app.state().updater.staged.is_none());
}

#[test]
fn failed_check_keeps_update_controls_and_hints_follow_the_mode() {
    use open_audible::updater::{ReleaseInfo, StagedUpdate, UpdateStatus};

    let mut state = State::default();
    state.scene("home");
    state.updater.enabled = false;
    state.updater.status = UpdateStatus::Error("Update check failed".into());
    state.updater.staged = Some(StagedUpdate {
        release: ReleaseInfo {
            version: "0.9.0".into(),
            tag: "v0.9.0".into(),
            notes: String::new(),
            html_url: String::new(),
            asset_name: "open-audible-linux-x86_64".into(),
            download_url: "http://127.0.0.1:1/open-audible-linux-x86_64".into(),
            asset_size: 1024,
            sha256: None,
        },
        path: "/tmp/nonexistent-update".into(),
        permission_needed: false,
    });
    let mut app = TestApp::phone(state, spec().view);
    app.settle();
    app.key("update-ready-banner");
    app.key("home-install-update");
    app.key("home-skip-update");
    if cfg!(not(target_os = "android")) {
        assert!(app.find_text("does not install it").is_some());
        assert!(app.find_text("installs when you close").is_none());
    }

    app.tap_key("Profile");
    app.settle();
    app.key("settings-install-update");
    app.key("settings-skip-update");
    assert!(app.find_text("Update check failed").is_some());

    app.runtime_mut().update(|s, _| s.updater.enabled = true);
    app.settle();
    if cfg!(not(target_os = "android")) {
        assert!(app.find_text("installs when you close").is_some());
        assert!(app.find_text("does not install it").is_none());
    }
}

#[test]
fn automatic_update_check_waits_for_setup_to_finish() {
    let mut state = State::default();
    state.updater.enabled = true;
    state.updater.next_check_at = Some(0.0);
    let mut app = TestApp::phone(state, spec().view);
    app.settle();
    assert!(app.state().onboarding.open);
    app.runtime_mut().update(|s, tx| {
        assert!(!s.poll_updater(1.0, tx), "no check may start during setup");
    });
    let due = app
        .state()
        .updater
        .next_check_at
        .expect("check stays scheduled");
    assert!(
        due > 1.0 && due < 60.0,
        "check during setup must be postponed briefly: due at {due}"
    );
}

#[test]
fn large_series_collection_virtualizes_and_never_evicts_visible_covers() {
    use open_audible::model::{Book, CollectionKind, Route};
    use open_audible::sources::SourceKind;

    let mut state = State::default();
    state.scene("home");
    let mut books = Vec::with_capacity(200);
    for i in 0..200 {
        books.push(Book {
            id: format!("bibi-{i:03}"),
            source_id: "local-1".into(),
            source_name: "Kids".into(),
            source_kind: SourceKind::Local,
            remote_id: None,
            episode_id: None,
            title: format!("Episode {i:03}"),
            author: "Elfie Donnelly".into(),
            narrator: String::new(),
            authors: Vec::new(),
            narrators: Vec::new(),
            description: String::new(),
            series: format!("Bibi Blocksberg #{i}"),
            series_entries: Vec::new(),
            genres: vec!["Kids".into()],
            year: "2000".into(),
            language: String::new(),
            duration: 1800.0,
            has_cover: true,
            chapter_count: 1,
            chapters: Vec::new(),
            position: 0.0,
            finished: false,
            added_at: 1000 - i as u64,
            ebook_only: false,
            last_listened_at: 0,
            ebook_format: None,
            ebook_file: None,
            ebook_location: None,
            ebook_progress: 0.0,
            last_read_at: 0,
        });
    }
    state.books = std::sync::Arc::new(books);
    state.open_route(Route::Collection(CollectionKind::Series(
        "Bibi Blocksberg".into(),
    )));

    let mut app = TestApp::phone(state, spec().view);
    app.settle();
    app.key("collection-view");
    app.key("collection-book-rows");
    // Virtualization must mount only the visible rows (~10-20), never all 200 rows.
    assert!(
        app.find_key("book-bibi-000").is_some(),
        "first visible row should be mounted"
    );
    assert!(
        app.find_key("book-bibi-199").is_none(),
        "far offscreen row 199 must not be eagerly mounted"
    );
}

fn require_live_configuration() {
    if std::env::var_os("OPENAUDIBLE_REQUIRE_LIVE").is_some() {
        for key in [
            "OPENAUDIBLE_TEST_SERVER",
            "OPENAUDIBLE_TEST_USERNAME",
            "OPENAUDIBLE_TEST_PASSWORD",
        ] {
            assert!(
                std::env::var(key).is_ok_and(|s| !s.is_empty()),
                "missing {key}"
            );
        }
    }
}

fn test_library(library: &open_audible::model::Library) -> bool {
    library.media_type == "book"
        && std::env::var("OPENAUDIBLE_TEST_SERVER_LIBRARY")
            .ok()
            .is_none_or(|name| library.name == name)
}

#[test]
fn live_audiobookshelf_catalog_and_stream() {
    require_live_configuration();
    let server = std::env::var("OPENAUDIBLE_TEST_SERVER")
        .unwrap_or_else(|_| "http://127.0.0.1:13378".into());
    let username = std::env::var("OPENAUDIBLE_TEST_USERNAME").unwrap_or_else(|_| "dev".into());
    let Some(password) = std::env::var("OPENAUDIBLE_TEST_PASSWORD")
        .ok()
        .filter(|password| !password.is_empty())
    else {
        eprintln!("Set OPENAUDIBLE_TEST_PASSWORD to test the live Audiobookshelf service.");
        return;
    };
    pollster::block_on(async {
        let account = Client::new(&server)
            .unwrap()
            .login(&username, &password)
            .await
            .unwrap();
        assert_eq!(account.session.username, username);
        let client = Client::authorized(&account.session).unwrap();
        let libraries = client.fetch_libraries().await.unwrap();
        let library = libraries
            .iter()
            .find(|library| test_library(library))
            .unwrap();
        let books = client.fetch_library_items(&library.id).await.unwrap();
        assert!(!books.is_empty());
        let book = books.iter().find(|b| b.chapter_count > 0).unwrap();
        let detail = client.fetch_item_detail(&book.id).await.unwrap();
        assert!(!detail.chapters.is_empty());
        let session = client.start_play_session(&book.id).await.unwrap();
        assert!(!session.id.is_empty());
        assert!(
            session.audio_tracks[0]
                .content_url
                .starts_with("/api/items/")
        );
        assert!(session.audio_tracks[0].duration > 0.0);
        let cover = books.iter().find(|book| book.has_cover).unwrap();
        assert!(
            !client
                .fetch_cover_bytes(&cover.id)
                .await
                .unwrap()
                .is_empty()
        );
    });
}

#[test]
fn filter_sheet_combines_criteria_updates_counts_and_recovers_from_zero_matches() {
    let mut app = phone("library-books");
    app.settle();
    let total = app.state().filtered_sorted_books().len();
    assert!(total > 3);
    app.assert_a11y_guidelines();

    app.tap_key("filter-open");
    app.settle();
    assert_eq!(app.state().active_dialog, Some(ActiveDialog::Filter));
    app.assert_a11y_guidelines();
    app.tap_key("filter-progress-In Progress");
    app.settle();
    let started: Vec<String> = app
        .state()
        .books
        .iter()
        .filter(|book| book.in_progress())
        .map(|book| book.id.clone())
        .collect();
    assert_eq!(app.state().filter, BookFilter::InProgress);
    assert_eq!(app.state().filtered_sorted_books().len(), started.len());

    let (genre, _) = app
        .state()
        .facet_values(FacetKind::Genre)
        .into_iter()
        .next()
        .expect("a genre among the started books");
    app.tap_key(&format!("filter-genre-{}", fold_text(&genre)));
    app.settle();
    assert_eq!(
        app.state().browse.facets.get(FacetKind::Genre),
        Some(genre.as_str())
    );
    let expected: Vec<&String> = app
        .state()
        .books
        .iter()
        .filter(|book| book.in_progress() && book.genres.iter().any(|g| *g == genre))
        .map(|book| &book.id)
        .collect();
    let shown: Vec<String> = app
        .state()
        .filtered_sorted_books()
        .into_iter()
        .map(|index| app.state().books[index].id.clone())
        .collect();
    assert_eq!(shown.len(), expected.len());
    assert!(shown.iter().all(|id| expected.contains(&id)));
    assert_eq!(app.state().active_filter_count(), 2);

    app.tap_key("filter-sheet-show");
    app.settle();
    assert_eq!(app.state().active_dialog, None);
    app.key("filter-chips");
    app.assert_a11y_guidelines();

    app.tap_key("toggle-grid");
    app.settle();
    app.key("library-grid");
    app.tap_key("toggle-grid");
    app.settle();

    app.tap_key("filter-chip-genre");
    app.settle();
    assert_eq!(app.state().browse.facets.get(FacetKind::Genre), None);
    assert_eq!(app.state().filter, BookFilter::InProgress);
    assert_eq!(app.state().filtered_sorted_books().len(), started.len());

    app.state_mut()
        .browse
        .facets
        .set(FacetKind::Decade, Some("1900".into()));
    app.runtime_mut().invalidate();
    app.settle();
    assert!(app.state().filtered_sorted_books().is_empty());
    app.find_text("No titles match these filters")
        .expect("the zero-match state names the problem");
    app.tap_key("filter-clear-all");
    app.settle();
    assert_eq!(app.state().active_filter_count(), 0);
    assert_eq!(app.state().filtered_sorted_books().len(), total);
}

#[test]
fn show_in_library_reveals_the_book_and_keeps_the_back_stack_shallow() {
    let mut app = phone("detail");
    app.settle();
    let Route::BookDetail(id) = app.state().nav.current().clone() else {
        panic!("the detail scene shows a book");
    };
    {
        let state = app.state_mut();
        state.filter = if state.book(&id).unwrap().finished {
            BookFilter::Unplayed
        } else {
            BookFilter::Finished
        };
        state.library_subtab = LibrarySubTab::Lists;
    }
    app.settle();

    app.tap_key("detail-more");
    app.settle();
    assert!(
        app.find_key("bm-details").is_none(),
        "the menu must not offer the screen it is on"
    );
    app.press_back();
    app.settle();

    app.tap_key("detail-show-library");
    app.settle();
    assert_eq!(app.state().filter, BookFilter::All);
    assert_eq!(app.state().library_subtab, LibrarySubTab::Audiobooks);
    assert_eq!(*app.state().nav.active_tab(), AppTab::Library);
    assert!(!app.state().nav.active_stack().can_pop());
    assert_eq!(app.state().browse.highlight.as_deref(), Some(id.as_str()));
    app.key("library-highlight");
}

#[test]
fn see_all_links_open_unfiltered_listings_in_their_own_order() {
    let mut state = State::default();
    state.scene("home");
    let mut app = TestApp::new((390.0, 2600.0), state, spec().view);
    app.settle();
    app.state_mut().filter = BookFilter::Finished;
    app.tap_key("all-books");
    app.settle();
    assert_eq!(
        *app.state().nav.current(),
        Route::Collection(CollectionKind::RecentlyAdded)
    );
    assert_eq!(app.state().filter, BookFilter::Finished);
    app.key("collection-view");
    assert_eq!(app.state().recently_added(3).len(), 3);
    app.press_back();
    app.settle();
    assert!(!app.state().nav.active_stack().can_pop());
}

#[test]
fn recent_shelves_follow_listening_time_and_addition_time_independently() {
    let mut state = State::default();
    state.scene("home");
    {
        let books = std::sync::Arc::make_mut(&mut state.books);
        for book in books.iter_mut() {
            book.position = 0.0;
            book.finished = false;
            book.last_listened_at = 0;
        }
        books[3].position = 60.0;
        books[3].last_listened_at = 1_000;
        books[7].position = 60.0;
        books[7].last_listened_at = 9_000;
        books[5].position = 60.0;
        books[5].added_at = 1_000_000;
    }
    let continuing = state.continue_listening();
    assert_eq!(continuing, vec![7, 3, 5]);
    let newest = state.recently_added(2);
    assert_eq!(newest[0], 5);
    assert!(state.books[newest[1]].added_at < 1_000_000);
}

#[test]
fn search_reads_descriptions_and_stays_inside_the_chosen_source() {
    let mut state = State::default();
    state.scene("home");
    {
        let books = std::sync::Arc::make_mut(&mut state.books);
        for (book, source) in books.iter_mut().zip(["srv-a", "srv-b"].into_iter().cycle()) {
            book.source_id = source.into();
            book.description = "plain".into();
        }
        books[0].description = "A heron over the Müllerstraße".into();
        books[1].description = "Another heron, in the other library".into();
    }
    state.search = hobel::TextEdit::new("heron");
    assert_eq!(state.search_results().len(), 2);
    state.search = hobel::TextEdit::new("MULLERSTRASSE heron");
    assert_eq!(*state.search_results(), vec![0]);
    state.search = hobel::TextEdit::new("heron");
    state.set_search_source(Some("srv-b".into()));
    assert_eq!(*state.search_results(), vec![1]);
    state.set_search_source(None);
    assert_eq!(state.search_results().len(), 2);
}

#[test]
fn removing_a_source_needs_explicit_confirmation() {
    let mut app = phone("sources-settings");
    app.settle();
    assert!(
        app.find_key("src-signout-srv-1").is_none(),
        "no session, nothing to sign out of"
    );
    app.key("src-reconnect-srv-1");

    app.tap_key("src-remove-srv-1");
    app.settle();
    app.key("src-confirm-srv-1");
    app.assert_a11y_guidelines();
    assert_eq!(app.state().server_sources.len(), 1);

    app.tap_key("src-confirm-cancel-srv-1");
    app.settle();
    assert!(app.find_key("src-confirm-srv-1").is_none());
    assert_eq!(
        app.state().server_sources.len(),
        1,
        "cancel keeps the source"
    );

    app.tap_key("src-remove-srv-1");
    app.settle();
    app.tap_key("src-confirm-ok-srv-1");
    app.settle();
    assert!(app.state().server_sources.is_empty());
    assert_eq!(
        app.state().local_sources.len(),
        1,
        "only the confirmed source goes"
    );
}
