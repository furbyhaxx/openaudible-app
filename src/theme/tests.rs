use std::cell::RefCell;

use hobel::test::TestApp;
use hobel::{Cx, DynamicPalette, El, el};
use hobel_kit::Kit;

use super::*;
use crate::state::ThemeMode;

thread_local! {
    static SEEN: RefCell<Option<Seen>> = const { RefCell::new(None) };
}

struct Seen {
    kit: Kit,
    gradients: Vec<[(Color, Color); 3]>,
}

fn capture(s: &State, cx: &mut Cx<State>) -> El {
    let k = kit(s, cx);
    let gradients = s
        .books
        .iter()
        .map(|b| {
            [
                book_accent(b, None, &k),
                book_sheet_gradient(b, None, &k),
                book_hero_gradient(b, None, &k),
            ]
        })
        .collect();
    SEEN.set(Some(Seen { kit: k, gradients }));
    el()
}

struct Mode {
    dark: bool,
    increased: bool,
    reduced: bool,
    wallpaper: bool,
}

fn seen(mode: Mode) -> Seen {
    let mut state = State::default();
    state.scene("home");
    state.theme_mode = if mode.dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    state.wallpaper_colors = mode.wallpaper;
    let mut app = TestApp::phone(state, capture);
    let hex = |v| hobel::color::hex(v).unwrap();
    app.set_dynamic_palette(mode.wallpaper.then(|| {
        let palette = |primary, surface, on_surface, variant| DynamicPalette {
            primary: hex(primary),
            secondary: hex("#8A8F9C"),
            tertiary: hex("#9C7F92"),
            surface: hex(surface),
            on_surface: hex(on_surface),
            on_surface_variant: hex(variant),
        };
        [
            palette("#F2B8A0", "#FEFBFF", "#1A1B1F", "#74777F"),
            palette("#3A2F2A", "#121316", "#E3E2E6", "#5D6068"),
        ]
    }));
    app.runtime_mut()
        .set_system_increased_contrast(mode.increased);
    app.runtime_mut()
        .set_system_reduced_transparency(mode.reduced);
    app.settle();
    SEEN.take().expect("view ran")
}

#[test]
fn every_palette_meets_wcag_pairs_in_light_dark_wallpaper_and_high_contrast() {
    for dark in [false, true] {
        for increased in [false, true] {
            for wallpaper in [false, true] {
                let Seen { kit: k, .. } = seen(Mode {
                    dark,
                    increased,
                    reduced: false,
                    wallpaper,
                });
                let (text, graphic) = if increased { (7.0, 4.5) } else { (4.5, 3.0) };
                let c = &k.c;
                let grounds = [
                    ("page", c.bg_base),
                    ("layer 1", c.layer_01),
                    ("layer 2", c.layer_02),
                ];
                let label = format!("dark={dark} increased={increased} wallpaper={wallpaper}");
                for (name, fg) in [
                    ("text_muted", c.text_muted),
                    ("text_weak", c.text_weak),
                    ("text_faint", c.text_faint),
                    ("text_accent", c.text_accent),
                ] {
                    for (ground, bg) in grounds {
                        let ratio = contrast(fg, bg);
                        assert!(
                            ratio >= text - 0.01,
                            "{label}: {name} on {ground} is {ratio:.2}"
                        );
                    }
                }
                for (name, fg) in [
                    ("icon_muted", c.icon_muted),
                    ("icon_faint", c.icon_faint),
                    ("icon_accent", c.icon_accent),
                    ("border_strong", c.border_strong),
                    ("border_focus", c.border_focus),
                    ("std_border", c.std_border),
                ] {
                    for (ground, bg) in grounds {
                        let ratio = contrast(fg, bg);
                        assert!(
                            ratio >= graphic - 0.01,
                            "{label}: {name} on {ground} is {ratio:.2}"
                        );
                    }
                }
                for (ground, bg) in grounds {
                    let ratio = contrast(c.bg_accent, bg);
                    assert!(
                        ratio >= 2.99,
                        "{label}: bg_accent on {ground} is {ratio:.2}"
                    );
                }
                for (name, fg, bg) in [
                    ("submit_fg", c.submit_fg, c.bg_accent),
                    ("submit_icon", c.submit_icon, c.bg_accent),
                    ("text_contrast", c.text_contrast, c.bg_contrast),
                    ("icon_contrast", c.icon_contrast, c.bg_icon_button_contrast),
                ] {
                    let ratio = contrast(fg, bg);
                    assert!(
                        ratio >= text - 0.01,
                        "{label}: {name} on its fill is {ratio:.2}"
                    );
                }
            }
        }
    }
}

#[test]
fn cover_gradients_keep_the_faintest_text_readable_for_every_cover_hue() {
    for dark in [false, true] {
        let Seen { kit: k, gradients } = seen(Mode {
            dark,
            increased: false,
            reduced: false,
            wallpaper: false,
        });
        assert!(!gradients.is_empty());
        for set in gradients {
            for (top, bottom) in set {
                for end in [top, bottom] {
                    let ratio = contrast(k.c.text_faint, end);
                    assert!(
                        ratio >= 4.49,
                        "dark={dark}: faint text on a cover gradient is {ratio:.2}"
                    );
                }
            }
        }
    }
}

#[test]
fn reduced_transparency_and_high_contrast_replace_cover_gradients_with_surfaces() {
    for (increased, reduced) in [(false, true), (true, false)] {
        let Seen { kit: k, gradients } = seen(Mode {
            dark: true,
            increased,
            reduced,
            wallpaper: false,
        });
        for [accent, sheet, hero] in gradients {
            assert_eq!(accent, (k.c.bg_base, k.c.bg_base));
            assert_eq!(sheet, (k.c.bg_base, k.c.bg_base));
            assert_eq!(hero, (k.c.layer_01, k.c.layer_01));
        }
    }
}

#[test]
fn platform_text_size_scales_small_text_fully_and_large_titles_to_at_most_1_3() {
    TEXT_SCALE.set(1.0);
    assert_eq!(ts(15.0, 400.0).size, 15.0);
    for (scale, small, title) in [(1.3, 19.5, 36.4), (2.0, 30.0, 36.4), (0.85, 12.75, 23.8)] {
        TEXT_SCALE.set(scale);
        assert!((ts(15.0, 400.0).size - small).abs() < 0.01, "15 at {scale}");
        assert!((ts(28.0, 700.0).size - title).abs() < 0.01, "28 at {scale}");
        let lh = ts(15.0, 400.0).leading(22.0).line_height;
        assert!(
            lh >= ts(15.0, 400.0).size * 1.1,
            "line height {lh} fits 15 at {scale}"
        );
    }
    TEXT_SCALE.set(1.0);
}

#[test]
fn text_scale_sanitizes_platform_values() {
    assert_eq!(text_scale(1.0), 1.0);
    assert_eq!(text_scale(1.003), 1.0);
    assert_eq!(text_scale(f32::NAN), 1.0);
    assert_eq!(text_scale(9.0), 2.0);
    assert_eq!(text_scale(0.2), 0.85);
    assert_eq!(text_scale(1.304), 1.3);
}

#[test]
fn bar_ground_matches_the_icons_the_system_draws_only_when_themes_differ() {
    assert_eq!(system_bar_ground(true, false, false), None);
    assert_eq!(system_bar_ground(true, true, true), None);
    assert_eq!(system_bar_ground(false, true, false), None);
    let dark_icons_on_light = system_bar_ground(true, false, true).expect("app dark, system light");
    let light_icons_on_dark = system_bar_ground(true, true, false).expect("app light, system dark");
    assert!(
        dark_icons_on_light.luminance() > 0.5,
        "system light draws dark icons: needs a light ground"
    );
    assert!(
        light_icons_on_dark.luminance() < 0.05,
        "system dark draws light icons: needs a dark ground"
    );
}

fn guarded(_: &State, _: &mut Cx<State>) -> El {
    let ground = system_bar_ground(true, true, false);
    guard_system_bars(
        el().key("content").w_full().h_full(),
        [40.0, 0.0, 30.0, 0.0],
        ground,
    )
}

#[test]
fn guarded_system_bars_cover_exactly_the_insets_and_nothing_else() {
    let mut app = TestApp::phone(State::default(), guarded);
    app.settle();
    assert_eq!(app.key("system-bar-top").rect, [0.0, 0.0, 390.0, 40.0]);
    assert_eq!(app.key("system-bar-bottom").rect, [0.0, 814.0, 390.0, 30.0]);
    assert_eq!(app.key("content").rect, [0.0, 0.0, 390.0, 844.0]);
}
