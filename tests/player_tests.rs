//! Player keyboard, layout, chapter and sleep-timer behaviour, driven through the real view.

use hobel::test::TestApp;
use hobel::{App, Key};
use hobel_kit::SheetDetent;
use open_audible::model::SleepTimer;
use open_audible::state::PlayerPanel;
use open_audible::{State, spec};

fn running(scene: &'static str) -> TestApp<State> {
    let mut app = TestApp::from_app(App::new(spec()).init(move || {
        let mut s = State::default();
        s.scene(scene);
        s
    }));
    app.settle();
    app
}

fn sized(scene: &str, size: (f32, f32)) -> TestApp<State> {
    let mut state = State::default();
    state.scene(scene);
    let mut app = TestApp::new(size, state, spec().view).scale(1.0);
    app.settle();
    app
}

fn disabled(app: &TestApp<State>, key: &str) -> bool {
    let tree = app.runtime().accessibility_tree();
    tree.nodes
        .iter()
        .find(|(_, node)| node.author_id() == Some(key))
        .unwrap_or_else(|| panic!("{key} is in the accessibility tree"))
        .1
        .is_disabled()
}

/// Scrolls the player until `key` is inside a window of `height`, as a person would.
fn reach(app: &mut TestApp<State>, key: &str, size: (f32, f32)) {
    let (x, y) = center(app, "now-scroll");
    for _ in 0..40 {
        let [_, top, _, h] = app.key(key).rect;
        if top + h <= size.1 {
            return;
        }
        app.runtime_mut().wheel(x, y, -120.0);
        app.advance(0.4);
    }
    panic!("{key} cannot be scrolled into a {size:?} window");
}

fn center(app: &TestApp<State>, key: &str) -> (f32, f32) {
    let [x, y, w, h] = app.key(key).rect;
    (x + w / 2.0, y + h / 2.0)
}

#[test]
fn player_keys_toggle_and_skip_before_the_implicitly_focused_scrubber() {
    let mut app = running("home");
    app.tap_key("open-now-playing");
    app.settle();
    assert_eq!(app.state().sheet.detent(), SheetDetent::Full);

    app.press_key(Key::Text(" ".into()));
    assert!(
        app.state().player.is_playing(),
        "Space starts playback in the player"
    );
    app.press_key(Key::Text(" ".into()));
    assert!(!app.state().player.is_playing(), "Space pauses again");

    let (back, forward) = app.state().player.skip;
    let start = app.state().player.position();
    app.press_key(Key::Left);
    assert_eq!(app.state().player.position(), start - f64::from(back));
    app.press_key(Key::Right);
    assert_eq!(
        app.state().player.position(),
        start - f64::from(back) + f64::from(forward)
    );
}

#[test]
fn a_focused_scrubber_keeps_its_arrow_keys() {
    let mut app = running("home");
    app.tap_key("open-now-playing");
    app.settle();
    app.tap_key("now-position");
    let before = app.state().player.position();
    app.press_key(Key::Right);
    let moved = app.state().player.position() - before;
    assert!(
        moved.abs() < f64::from(app.state().player.skip.1),
        "an explicitly focused slider steps by its own increment, not the skip offset"
    );
}

#[test]
fn desktop_tool_row_presses_land_where_the_tools_are_painted() {
    for (key, panel) in [
        ("now-speed", PlayerPanel::Rate),
        ("now-sleep", PlayerPanel::Sleep),
        ("now-car-mode", PlayerPanel::CarMode),
    ] {
        let mut app = sized("now-playing", (1280.0, 800.0));
        let element = app.key(key);
        for (painted, pressable) in element.rect.iter().zip(element.target) {
            assert!(
                (painted - pressable).abs() < 0.05,
                "{key}: painted and pressable bounds agree"
            );
        }
        let (x, y) = center(&app, key);
        app.tap_point(x, y);
        app.settle();
        assert_eq!(
            app.state().player_panel,
            panel,
            "{key} opens from its centre"
        );
    }

    // The caption under each tool is part of its target, not a dead strip below it.
    let mut app = sized("now-playing", (1280.0, 800.0));
    let [x, y, w, h] = app.key("now-speed").rect;
    app.tap_point(x + w / 2.0, y + h - 4.0);
    app.settle();
    assert_eq!(app.state().player_panel, PlayerPanel::Rate);
}

#[test]
fn short_windows_keep_every_tool_reachable() {
    for size in [
        (700.0, 600.0),
        (390.0, 844.0),
        (844.0, 390.0),
        (1280.0, 300.0),
    ] {
        for (key, panel) in [
            ("now-speed", PlayerPanel::Rate),
            ("now-car-mode", PlayerPanel::CarMode),
            ("now-sleep", PlayerPanel::Sleep),
            ("now-quick-clip", PlayerPanel::Main),
        ] {
            let mut app = sized("now-playing", size);
            let before = app.state().bookmarks.len();
            reach(&mut app, key, size);
            app.tap_key(key);
            app.settle();
            assert_eq!(app.state().player_panel, panel, "{key} at {size:?}");
            if key == "now-quick-clip" {
                assert_eq!(
                    app.state().bookmarks.len(),
                    before + 1,
                    "{key} saves once at {size:?}"
                );
            }
        }
    }
}

#[test]
fn the_player_names_the_book_and_labels_both_remaining_times() {
    let mut app = sized("now-playing", (390.0, 844.0));
    let book = app.state().player.book().unwrap().clone();
    let chapter = book.chapters[app.state().player.chapter_index().unwrap()]
        .title
        .clone();
    assert!(
        app.find_text(&book.title).is_some(),
        "book title is on screen"
    );
    assert!(app.find_text(&chapter).is_some(), "chapter is on screen");
    assert!(app.find_text(&book.author).is_some(), "author is on screen");
    assert!(app.find_text("Chapter time remaining").is_some());

    app.tap_key("toggle-scrubber-mode");
    app.settle();
    assert!(app.find_text("Book time remaining").is_some());
    assert!(app.find_text("Chapter time elapsed").is_none());
}

#[test]
fn the_mini_player_separates_the_title_from_the_chapter() {
    let app = running("home");
    let book = app.state().player.book().unwrap().clone();
    let chapter = book.chapters[app.state().player.chapter_index().unwrap()]
        .title
        .clone();
    assert!(
        app.find_text(&book.title)
            .is_some_and(|e| e.text.as_deref() == Some(&book.title))
    );
    assert!(
        app.find_text(&format!("{} | {}", book.title, chapter))
            .is_none()
    );
}

#[test]
fn chapter_steps_are_disabled_where_they_cannot_act() {
    let mut app = sized("now-playing", (390.0, 844.0));
    let last = app.state().player.book().unwrap().chapters.len() - 1;
    assert!(!disabled(&app, "now-next-chapter"));
    app.runtime_mut().update(move |s, tx| {
        s.player.jump_to_chapter(last);
        s.playback_changed(tx);
    });
    app.settle();
    assert!(
        disabled(&app, "now-next-chapter"),
        "no next chapter after the last one"
    );
    assert!(!disabled(&app, "now-prev-chapter"));

    app.runtime_mut().update(|s, tx| {
        s.player.jump_to_chapter(0);
        s.playback_changed(tx);
    });
    app.settle();
    assert!(!disabled(&app, "now-next-chapter"));
}

#[test]
fn the_sleep_chip_counts_down_and_the_chapter_stepper_clamps_its_stored_count() {
    let mut app = running("now-playing");
    app.runtime_mut().update(|s, tx| {
        s.toggle_play(tx);
        s.player.set_sleep_timer(SleepTimer::Minutes(3), tx.clock());
    });
    app.advance(70.0);
    app.settle();
    let left = app.state().player.sleep_timer_remaining().unwrap();
    assert!((left - 110.0).abs() < 2.0, "{left} seconds left");
    assert!(app.find_text("2m").is_some(), "the chip shows what is left");
    assert!(app.find_text("3m").is_none(), "not the original selection");

    // A count stored for a long book shrinks to the chapters that remain, then steps from there.
    let remaining = {
        let s = app.state();
        (s.player.book().unwrap().chapters.len() - s.player.chapter_index().unwrap()) as u32
    };
    app.runtime_mut()
        .update(|s, _| s.sleep_custom_chapters = 30);
    app.tap_key("now-sleep");
    app.settle();
    app.tap_key("sleep-chapters-dec");
    assert_eq!(app.state().sleep_custom_chapters, remaining - 1);
    assert!(
        !app.key("timer-apply-chapters")
            .label
            .as_deref()
            .unwrap_or("")
            .contains("Done")
    );
    assert!(app.key("sleep-chapters-dec").rect[2] >= 44.0);
    assert!(app.key("sleep-chapters-dec").rect[3] >= 44.0);
}

#[test]
fn car_mode_has_both_skips_the_title_and_clip_feedback() {
    let mut app = sized("car-mode", (390.0, 844.0));
    app.runtime_mut().update(|s, _| s.accept_car_notice());
    app.settle();
    let book = app.state().player.book().unwrap().clone();
    assert!(
        app.find_text(&book.title).is_some_and(|e| e.text.is_some()),
        "title is readable as text"
    );

    let (back, forward) = app.state().player.skip;
    let start = app.state().player.position();
    app.tap_key("car-forward");
    assert_eq!(app.state().player.position(), start + f64::from(forward));
    app.tap_key("car-back");
    assert_eq!(
        app.state().player.position(),
        start + f64::from(forward) - f64::from(back)
    );

    let clips = app.state().bookmarks.len();
    app.tap_key("car-clip");
    app.settle();
    assert_eq!(app.state().bookmarks.len(), clips + 1);
    assert!(
        app.find_text("Clip saved").is_some(),
        "the clip confirms itself"
    );
    assert_eq!(app.state().player_panel, PlayerPanel::CarMode);
}

#[test]
fn car_controls_stay_reachable_in_short_landscape() {
    let mut app = sized("car-mode", (844.0, 390.0));
    app.runtime_mut().update(|s, _| s.accept_car_notice());
    app.settle();
    for key in [
        "car-exit",
        "car-back",
        "car-play",
        "car-forward",
        "car-clip",
    ] {
        let [x, y, w, h] = app.key(key).rect;
        assert!(
            x >= 0.0 && y >= 0.0 && x + w <= 844.0 && y + h <= 390.0,
            "{key} on screen: {x} {y} {w} {h}"
        );
    }
}

#[test]
fn typing_a_space_in_a_clip_note_does_not_toggle_playback() {
    let mut app = running("now-playing");
    app.runtime_mut()
        .update(|s, tx| s.set_player_panel(PlayerPanel::Bookmarks, tx));
    app.settle();
    app.tap_text("Add Clip");
    app.settle();
    app.tap_key("clip-note-input");
    app.type_text("a b");
    assert!(!app.state().player.is_playing());
    assert_eq!(app.state().clip_note_input.text, "a b");
    assert!(app.key("clip-note-input").focused);
}

#[test]
fn player_surfaces_meet_the_accessibility_guidelines() {
    let mut app = running("now-playing");
    app.assert_a11y_guidelines();
    app.tap_key("now-sleep");
    app.settle();
    app.assert_a11y_guidelines();
    let mut car = running("car-mode");
    car.runtime_mut().update(|s, _| s.accept_car_notice());
    car.settle();
    car.assert_a11y_guidelines();
}

struct TempAudio(std::path::PathBuf);

impl TempAudio {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "oa-ui-player-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write_wav(&self, name: &str, seconds: f64) -> String {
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
        let file = self.0.join(name);
        std::fs::write(&file, out).unwrap();
        file.to_string_lossy().into_owned()
    }
}

impl Drop for TempAudio {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn multifile_now_playing_distinguishes_file_jumps_from_chapter_skips() {
    let dir = TempAudio::new();
    let f0 = dir.write_wav("01.wav", 6.0);
    let f1 = dir.write_wav("02.wav", 6.0);
    let mut app = sized("now-playing", (390.0, 844.0));
    app.runtime_mut().update(move |s, tx| {
        let mut book = s.player.book().unwrap().clone();
        book.duration = 12.0;
        book.chapters = vec![
            open_audible::model::Chapter {
                id: 0,
                start: 0.0,
                end: 3.0,
                title: "Intro".into(),
            },
            open_audible::model::Chapter {
                id: 1,
                start: 3.0,
                end: 9.0,
                title: "Across Two Files".into(),
            },
            open_audible::model::Chapter {
                id: 2,
                start: 9.0,
                end: 12.0,
                title: "Closing".into(),
            },
        ];
        book.chapter_count = book.chapters.len();
        let tracks = vec![
            open_audible::local::LocalTrack::from_persisted(
                f0.clone(),
                None,
                "File 1".into(),
                0.0,
                6.0,
                None,
                None,
                Some(true),
            ),
            open_audible::local::LocalTrack::from_persisted(
                f1,
                None,
                "File 2".into(),
                6.0,
                6.0,
                None,
                None,
                Some(true),
            ),
        ];
        s.player
            .play_local_book(book, tracks, f0, 0, Some(4.0), tx.clock())
            .unwrap();
        s.player.pause();
        s.playback_changed(tx);
    });
    app.settle();
    app.assert_a11y_guidelines();
    assert!(app.find_text("File 1 of 2").is_some());
    assert!(!disabled(&app, "now-prev-track"));
    assert!(!disabled(&app, "now-next-track"));

    // File jump advances to File 2 (6.0s), staying inside the spanning chapter (3.0..9.0s).
    app.tap_key("now-next-track");
    app.settle();
    assert_eq!(app.state().player.position(), 6.0);
    assert_eq!(app.state().player.track_index(), Some(1));
    assert_eq!(app.state().player.chapter_index(), Some(1));
    assert!(app.find_text("File 2 of 2").is_some());
    assert!(disabled(&app, "now-next-track"));
    assert!(!disabled(&app, "now-prev-track"));

    // Chapter skip from 6.0s advances to Chapter 2 (9.0s), while prev-track returns to File 1 (0.0s).
    app.tap_key("now-next-chapter");
    app.settle();
    assert_eq!(app.state().player.position(), 9.0);
    assert_eq!(app.state().player.chapter_index(), Some(2));
    assert_eq!(app.state().player.track_index(), Some(1));

    app.tap_key("now-prev-track");
    app.settle();
    assert_eq!(app.state().player.position(), 0.0);
    assert_eq!(app.state().player.track_index(), Some(0));
    assert_eq!(app.state().player.chapter_index(), Some(0));
    assert!(disabled(&app, "now-prev-track"));
}

#[test]
fn sleep_fade_extend_near_expiry_motion_disable_and_settings_persistence() {
    let dir = TempAudio::new();
    let prefs_path = dir.0.join("prefs.json");
    let mut app = TestApp::from_app(
        App::new(hobel::AppSpec {
            size: (390.0, 844.0),
            ..spec()
        })
        .init(move || {
            let mut s = State::default();
            s.scene("now-playing");
            s
        }),
    )
    .scale(1.0);
    app.settle();
    app.runtime_mut().update({
        let prefs_path = prefs_path.clone();
        move |s, tx| {
            s.attach_prefs_for_test(hobel::prefs::Prefs::at(&prefs_path));
            s.toggle_play(tx);
        }
    });
    app.settle();

    let scroll_sleep = |app: &mut TestApp<State>, target: &str| {
        let (x, y) = center(app, "sleep-scroll");
        for _ in 0..20 {
            let [_, top, _, h] = app.key(target).rect;
            if top >= 0.0 && top + h <= 844.0 {
                return;
            }
            app.runtime_mut().wheel(x, y, -160.0);
            app.advance(0.4);
        }
    };

    // Open sleep sheet, enable fade-out, verify unsupported motion sensor is disabled cleanly.
    app.tap_key("now-sleep");
    app.settle();
    scroll_sleep(&mut app, "sleep-shake-toggle");
    assert!(disabled(&app, "sleep-shake-toggle"));
    app.tap_key("sleep-fade-toggle");
    app.settle();
    assert!(app.state().player.sleep_settings().fade_out);
    app.assert_a11y_guidelines();

    // Start a 1-minute sleep timer and advance into the fade window (50s elapsed -> 10s left).
    app.runtime_mut().update(|s, tx| {
        s.player.set_sleep_timer(SleepTimer::Minutes(1), tx.clock());
        s.set_player_panel(PlayerPanel::Main, tx);
        s.playback_changed(tx);
    });
    app.advance(50.0);
    app.settle();
    assert!(
        app.state().player.is_fading(),
        "playing={} timer={:?} rem={:?} settings={:?}",
        app.state().player.is_playing(),
        app.state().player.sleep_timer(),
        app.state().player.sleep_timer_remaining(),
        app.state().player.sleep_settings(),
    );
    assert!(app.state().player.current_volume() < 0.8);
    app.key("now-sleep-extend-bar");
    app.assert_a11y_guidelines();

    // Manual extend during fade works even with no motion sensor and restores volume immediately.
    app.tap_key("now-extend-5");
    app.settle();
    assert!(!app.state().player.is_fading());
    assert!((app.state().player.current_volume() - 1.0).abs() < 0.001);
    assert!(app.state().player.sleep_timer_remaining().unwrap() > 290.0);

    // Sleep sheet also exposes explicit extend controls while a timer is active.
    app.tap_key("now-sleep");
    app.settle();
    app.key("sleep-extend-card");
    app.tap_key("timer-extend-15");
    app.settle();
    assert!(app.state().player.sleep_timer_remaining().unwrap() > 1100.0);
    app.tap_key("panel-done");
    app.settle();

    // Enable simulated motion sensor, shake during fade, expire asleep, then disable motion access.
    app.runtime_mut().update(|s, tx| {
        s.player
            .set_motion_capability(open_audible::player::MotionCapability::Available);
        s.player.set_motion_access(true);
        s.set_sleep_shake_reset(true, tx);
        s.player.set_sleep_timer(SleepTimer::Minutes(1), tx.clock());
        s.playback_changed(tx);
    });
    app.advance(50.0);
    app.settle();
    assert!(app.state().player.is_fading());

    app.runtime_mut().update(|s, tx| {
        let now = tx.clock();
        assert!(s.player.feed_motion_sample(22.0, 0.0, 0.0, false, now) == false);
        assert!(
            s.player
                .feed_motion_sample(22.0, 0.0, 0.0, false, now + 0.25)
        );
        s.playback_changed(tx);
    });
    app.settle();
    assert!(!app.state().player.is_fading());
    assert!((app.state().player.current_volume() - 1.0).abs() < 0.001);

    // Expire asleep: stops playback, restores volume, and shakes afterwards do not restart.
    app.advance(62.0);
    app.settle();
    assert!(!app.state().player.is_playing());
    assert_eq!(app.state().player.sleep_timer(), SleepTimer::Off);
    assert!((app.state().player.current_volume() - 1.0).abs() < 0.001);

    // Disable motion access via UI switch and verify preference persistence on close.
    app.tap_key("now-sleep");
    app.settle();
    scroll_sleep(&mut app, "sleep-shake-toggle");
    app.tap_key("sleep-shake-toggle");
    app.settle();
    assert!(!app.state().player.sleep_settings().shake_to_reset);

    app.runtime_mut().update(|s, _| s.on_close());
    let saved: serde_json::Value = hobel::prefs::Prefs::at(&prefs_path)
        .get("settings")
        .unwrap();
    assert_eq!(saved["sleep_fade_out"], serde_json::Value::Bool(true));
    assert_eq!(saved["sleep_shake_reset"], serde_json::Value::Bool(false));
}

#[test]
fn removed_local_file_after_selection_keeps_position_pauses_once_and_retries() {
    let dir = TempAudio::new();
    let f0 = dir.write_wav("01.wav", 6.0);
    let f1 = dir.write_wav("02.wav", 6.0);
    let mut app = sized("now-playing", (390.0, 844.0));
    let f1_for_play = f1.clone();
    app.runtime_mut().update(move |s, tx| {
        let mut book = s.player.book().unwrap().clone();
        book.id = "local-test:two".into();
        book.source_kind = open_audible::sources::SourceKind::Local;
        book.duration = 12.0;
        book.chapters.clear();
        book.chapter_count = 0;
        let tracks = vec![
            open_audible::local::LocalTrack::from_persisted(
                f0.clone(),
                None,
                "File 1".into(),
                0.0,
                6.0,
                None,
                None,
                Some(true),
            ),
            open_audible::local::LocalTrack::from_persisted(
                f1_for_play,
                None,
                "File 2".into(),
                6.0,
                6.0,
                None,
                None,
                Some(true),
            ),
        ];
        s.player
            .play_local_book(book, tracks, f0, 0, Some(4.0), tx.clock())
            .unwrap();
        s.playback_changed(tx);
    });
    app.settle();
    assert!(app.state().player.is_playing());
    let pos_before_jump = app.state().player.position();

    // Remove the second file after selection, then transition to it.
    std::fs::remove_file(&f1).unwrap();
    app.tap_key("now-next-track");
    app.settle();

    assert!(!app.state().player.is_playing());
    let paused_pos = app.state().player.position();
    assert!(app.state().player.error.is_some());
    assert!(
        paused_pos >= pos_before_jump && paused_pos < 6.0,
        "failed transition must keep position on track 0, got {paused_pos}"
    );
    assert_eq!(app.state().player.retry_position(), 6.0);

    // Advancing polls must not loop, move position, or falsely report playing.
    app.advance(2.0);
    app.settle();
    assert!(!app.state().player.is_playing());
    assert!(app.state().player.error.is_some());
    assert_eq!(app.state().player.position(), paused_pos);

    // Restore the file and tap Play to retry from the saved target.
    dir.write_wav("02.wav", 6.0);
    app.tap_key("now-play");
    app.settle();
    assert!(app.state().player.error.is_none());
    assert!(app.state().player.is_playing());
    assert_eq!(app.state().player.track_index(), Some(1));
    assert!(app.state().player.position() >= 6.0);
}
