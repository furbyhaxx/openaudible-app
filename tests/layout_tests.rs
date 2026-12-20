use hobel::test::TestApp;
use open_audible::i18n::LanguageMode;
use open_audible::model::fmt_bytes;
use open_audible::state::{ActiveDialog, ThemeMode};
use open_audible::{State, spec};

fn sized(scene: &str, size: (f32, f32)) -> TestApp<State> {
    let mut state = State::default();
    state.scene(scene);
    let mut app = TestApp::new(size, state, spec().view).scale(1.0);
    app.settle();
    app
}

fn phone_sized(scene: &str, size: (f32, f32)) -> TestApp<State> {
    let mut state = State::default();
    state.scene(scene);
    let mut app = TestApp::new(size, state, spec().view)
        .scale(1.0)
        .touch(true)
        .has_hardware_keyboard(false);
    app.settle();
    app
}

fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] - 0.5
        && a[0] + a[2] > b[0] + 0.5
        && a[1] < b[1] + b[3] - 0.5
        && a[1] + a[3] > b[1] + 0.5
}

fn inside_width(rect: [f32; 4], width: f32) -> bool {
    rect[0] >= -0.5 && rect[0] + rect[2] <= width + 0.5
}

#[test]
fn toast_overlays_now_playing_without_covering_controls_and_clears_bottom_chrome() {
    for (size, is_phone) in [((390.0, 844.0), true), ((1280.0, 800.0), false)] {
        let mut app = if is_phone {
            phone_sized("home", size)
        } else {
            sized("home", size)
        };
        let mini = app.key("mini-play").rect;
        app.runtime_mut()
            .update(|s, tx| s.add_to_queue(vec!["lantern".into()], tx));
        app.settle();
        let toast = app.key("toast-region").rect;
        assert!(
            toast[1] + toast[3] <= mini[1] + 2.0,
            "toast {toast:?} overlapped mini-player {mini:?} at {size:?}"
        );

        let mut np = if is_phone {
            phone_sized("now-playing", size)
        } else {
            sized("now-playing", size)
        };
        np.runtime_mut()
            .update(|s, tx| s.add_to_queue(vec!["lantern".into()], tx));
        np.settle();
        let elems = np.runtime().elements();
        let np_idx = elems
            .iter()
            .position(|e| e.key.as_deref() == Some("now-playing-page"))
            .unwrap();
        let toast_idx = elems
            .iter()
            .position(|e| e.key.as_deref() == Some("toast-region"))
            .unwrap();
        assert!(
            toast_idx > np_idx,
            "toast-region ({toast_idx}) rendered behind now-playing-page ({np_idx})"
        );
        let toast = np.key("toast-region").rect;
        for ctrl in [
            "now-collapse",
            "now-audio-route",
            "now-overflow",
            "now-chapters",
            "now-play",
            "now-speed",
            "now-car-mode",
            "now-sleep",
            "now-quick-clip",
        ] {
            let r = np.key(ctrl).rect;
            assert!(
                !overlaps(toast, r),
                "toast {toast:?} covered {ctrl} {r:?} at {size:?}"
            );
        }

        let mut clip_app = if is_phone {
            phone_sized("now-playing", size)
        } else {
            sized("now-playing", size)
        };
        clip_app.tap_key("now-quick-clip");
        clip_app.settle();
        let snackbar = clip_app.key("clip-saved-snackbar").rect;
        for ctrl in [
            "now-collapse",
            "now-audio-route",
            "now-overflow",
            "now-play",
            "now-speed",
            "now-car-mode",
            "now-sleep",
            "now-quick-clip",
        ] {
            let r = clip_app.key(ctrl).rect;
            assert!(
                !overlaps(snackbar, r),
                "clip-saved-snackbar {snackbar:?} covered {ctrl} {r:?} at {size:?}"
            );
        }
    }
}

#[test]
fn book_menu_sheet_covers_mini_player_on_compact_and_sort_dialog_shows_all_options() {
    let mut app = phone_sized("home", (390.0, 844.0));
    let mini = app.key("mini-play").rect;
    app.runtime_mut().update(|s, _| {
        s.active_dialog = Some(ActiveDialog::BookMenu("lantern".into()));
    });
    app.settle();
    let dlg = app.key("book-menu-dialog-dialog").rect;
    assert_eq!(dlg[0], 0.0);
    assert_eq!(dlg[2], 390.0);
    assert!((dlg[1] + dlg[3] - 844.0).abs() <= 0.5);
    assert!(
        dlg[1] <= mini[1],
        "book-menu-dialog {dlg:?} failed to cover mini-play {mini:?}"
    );

    let sort_app = phone_sized("sort-sheet", (390.0, 844.0));
    let sort_dlg = sort_app.key("sort-dialog-dialog").rect;
    let opt0 = sort_app.key("sort-opt-0").rect;
    let opt14 = sort_app.key("sort-opt-14").rect;
    assert!(opt0[1] >= sort_dlg[1]);
    assert!(
        opt14[1] + opt14[3] <= sort_dlg[1] + sort_dlg[3] + 0.5,
        "last sort option {opt14:?} clipped outside {sort_dlg:?}"
    );

    for trigger in ["now-speed", "now-sleep"] {
        let mut np = sized("now-playing", (1280.0, 800.0));
        np.tap_key(trigger);
        np.settle();
        let sheet = np.key("player-panel-sheet").rect;
        assert!(
            sheet[2] <= 520.5,
            "{trigger} sheet at 1280x800 stretched to {sheet:?}"
        );
    }
}

#[test]
fn settings_scroll_stays_anchored_and_source_detail_wraps() {
    let mut app = phone_sized("sources-settings", (390.0, 844.0));
    let vp = app.key("settings").rect;
    let cx = vp[0] + vp[2] / 2.0;
    let cy = vp[1] + vp[3] / 2.0;
    for _ in 0..10 {
        app.runtime_mut().wheel(cx, cy, -200.0);
        app.advance(0.4);
    }
    let before = app.key("settings-clear-cache").rect;
    app.tap_key("settings-clear-cache");
    app.settle();
    let after_clear = app.key("settings-clear-cache").rect;
    assert!(
        (after_clear[1] - before[1]).abs() <= 2.0,
        "settings scroll jumped on clear_cache: before={before:?}, after={after_clear:?}"
    );
    app.tap_key("settings-check-updates");
    app.settle();
    let after_updates = app.key("settings-clear-cache").rect;
    assert!(
        (after_updates[1] - before[1]).abs() <= 2.0,
        "settings scroll jumped on check_updates: before={before:?}, after={after_updates:?}"
    );
    assert!(app.find_key("settings-check-updates").is_some());

    let mut srv_app = phone_sized("sources-settings", (390.0, 844.0));
    srv_app.runtime_mut().update(|s, _| {
        if let Some(srv) = s.server_sources.first_mut() {
            srv.server =
                "https://audiobooks.very-long-internal-homelab-domain.example.com:13378/subpath"
                    .into();
        }
        s.set_language(LanguageMode::German);
    });
    srv_app.settle();
    let detail_rect = srv_app.key("source-detail-srv-1").rect;
    assert!(
        detail_rect[3] >= 30.0,
        "server URL did not wrap across lines: {detail_rect:?}"
    );
    assert_eq!(fmt_bytes(1_000_000_000), "1.0\u{00A0}GB");
    assert_eq!(fmt_bytes(340_000_000), "340\u{00A0}MB");
}

#[test]
fn now_playing_chips_and_library_bulk_actions_fit_narrow_viewports() {
    for lang in [LanguageMode::English, LanguageMode::German] {
        for w in [320.0_f32, 390.0] {
            let mut np = phone_sized("now-playing", (w, 844.0));
            np.runtime_mut().update(|s, _| s.set_language(lang));
            np.settle();
            let ch = np.key("now-chapters").rect;
            let bm = np.key("now-bookmarks").rect;
            let det = np.key("now-book-details").rect;
            let up = np.key("now-up-next").rect;
            assert!(ch[2] > 60.0, "Chapters pill looked icon-only: {ch:?}");
            let pills = [ch, bm, det, up];
            for (i, a) in pills.iter().enumerate() {
                assert!(
                    inside_width(*a, w),
                    "pill {i} overflowed width {w} in {lang:?}: {a:?}"
                );
                for (j, b) in pills.iter().enumerate() {
                    if i != j {
                        assert!(
                            !overlaps(*a, *b),
                            "pills {i} and {j} overlapped at {w} in {lang:?}: {a:?} vs {b:?}"
                        );
                    }
                }
            }
        }
    }

    for text_scale in [1.0_f32, 2.0] {
        let mut state = State::default();
        state.scene("library-books");
        state.set_language(LanguageMode::German);
        let mut lib = TestApp::new((320.0, 844.0), state, spec().view)
            .scale(1.0)
            .touch(true)
            .has_hardware_keyboard(false);
        lib.runtime_mut().set_system_text_scale(text_scale);
        lib.settle();
        for key in ["toggle-grid", "open-sort", "toggle-select"] {
            let r = lib.key(key).rect;
            assert!(
                inside_width(r, 320.0),
                "action strip {key} overflowed 320px at {text_scale}x: {r:?}"
            );
        }
        lib.tap_key("toggle-select");
        lib.settle();
        let bulk = [
            lib.key("bulk-queue").rect,
            lib.key("bulk-list").rect,
            lib.key("bulk-finish").rect,
        ];
        for (i, r) in bulk.iter().enumerate() {
            assert!(
                inside_width(*r, 320.0),
                "bulk button {i} overflowed 320px at {text_scale}x: {r:?}"
            );
            for (j, o) in bulk.iter().enumerate() {
                if i != j {
                    assert!(!overlaps(*r, *o), "bulk buttons {i} and {j} overlapped");
                }
            }
        }
    }

    let mut ready = phone_sized("onboarding-ready", (320.0, 844.0));
    ready
        .runtime_mut()
        .update(|s, _| s.set_language(LanguageMode::German));
    ready.settle();
    let local_btn = ready.key("ready-add-local").rect;
    let server_btn = ready.key("ready-add-server").rect;
    assert!(inside_width(local_btn, 320.0), "local btn: {local_btn:?}");
    assert!(
        inside_width(server_btn, 320.0),
        "server btn: {server_btn:?}"
    );
    assert!(!overlaps(local_btn, server_btn));
}

#[test]
fn book_detail_top_bar_is_solid_and_home_has_no_idle_refresh_shadow_bleed() {
    let mut detail = phone_sized("detail", (844.0, 390.0));
    let vp = detail.key("book-detail").rect;
    let bar = detail.key("top-app-bar").rect;
    assert!(
        vp[1] >= bar[1] + bar[3] - 0.5,
        "detail viewport {vp:?} overlaps top-app-bar {bar:?}"
    );
    for _ in 0..8 {
        detail
            .runtime_mut()
            .wheel(vp[0] + vp[2] / 2.0, vp[1] + vp[3] / 2.0, -160.0);
        detail.advance(0.4);
    }
    detail.settle();
    let bar_after = detail.key("top-app-bar").rect;
    let vp_after = detail.key("book-detail").rect;
    assert!(
        vp_after[1] >= bar_after[1] + bar_after[3] - 0.5,
        "detail viewport {vp_after:?} overlapped top-app-bar {bar_after:?}"
    );

    let mut home_light = phone_sized("home", (390.0, 844.0));
    home_light
        .runtime_mut()
        .update(|s, _| s.set_theme(ThemeMode::Light));
    home_light.settle();
    let (w, _h, rgba) = home_light.render_rgba().unwrap();
    let bg_idx = (65 * w as usize + 10) * 4;
    let bg = &rgba[bg_idx..bg_idx + 4];
    for y in 61..82usize {
        for x in 165..225usize {
            let idx = (y * w as usize + x) * 4;
            for c in 0..3 {
                let d = (rgba[idx + c] as i32 - bg[c] as i32).abs();
                assert!(
                    d <= 2,
                    "stray refresh shadow pixel at ({x},{y}) channel {c}: diff={d}"
                );
            }
        }
    }

    let lib = sized("library-books", (1280.0, 800.0));
    let subtab = lib.key("subtab-Audiobooks").rect;
    assert!(subtab[2] >= 90.0 && subtab[3] >= 44.0);
}

#[test]
fn onboarding_error_sits_below_cta_and_clears_on_edit() {
    let mut app = phone_sized("onboarding-server", (390.0, 844.0));
    let before = app.key("sign-in").rect;
    app.tap_key("sign-in");
    app.settle();
    let after = app.key("sign-in").rect;
    assert_eq!(before, after, "sign-in CTA shifted when error appeared");
    assert!(app.state().onboarding.error.is_some());
    let alert = app
        .runtime()
        .elements()
        .iter()
        .find(|e| e.role == "alert")
        .map(|e| e.rect)
        .expect("error banner mounted");
    assert!(
        alert[1] >= after[1] + after[3],
        "error banner {alert:?} should sit below sign-in {after:?}"
    );

    app.tap_key("server-url");
    app.type_text("https://abs.example.com");
    app.settle();
    assert!(
        app.state().onboarding.error.is_none(),
        "editing onboarding field should clear prior error"
    );
}
