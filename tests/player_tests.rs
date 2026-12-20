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
