use hobel::{col, el, icon, row, text, Align, Color, Cursor, El, TextStyle};
use hobel_kit::Kit;

use super::glyphs;
use crate::model::{fmt_hms, Book};
use crate::theme::{cover_art, heading, numbers};
use crate::State;

pub fn render(
    s: &State,
    book: &Book,
    k: &Kit,
    width: f32,
    top_inset: f32,
    bottom_inset: f32,
) -> El {
    let playing = s.player.is_playing();
    let pos = s.player.position();
    let (progress, rem_str) = if let Some((start, end)) = s.player.chapter_bounds() {
        let len = (end - start).max(1.0);
        let frac = ((pos - start) / len).clamp(0.0, 1.0) as f32;
        (frac, format!("-{}", fmt_hms((end - pos).max(0.0))))
    } else {
        let len = book.duration.max(1.0);
        let frac = (pos / len).clamp(0.0, 1.0) as f32;
        (
            frac,
            format!("-{}", fmt_hms((book.duration - pos).max(0.0))),
        )
    };

    let book_id = book.id.clone();
    let cover_size = width.min(200.0).max(150.0);

    let header = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(
            k.focus_ring(
                k.interactive(
                    row()
                        .key("car-exit")
                        .size(48.0, 48.0)
                        .center()
                        .radius(999.0)
                        .role("button")
                        .label(crate::t!("player.exit_car_mode"))
                        .cursor(Cursor::Pointer)
                        .child(
                            icon(&hobel_icons::X, 28.0)
                                .color(k.c.text_base)
                                .a11y_hidden(),
                        )
                        .on_press_tx(|s: &mut State, tx| s.exit_car_mode(tx)),
                ),
                2.0,
                -2.0,
            ),
        )
        .child(
            row()
                .center_y()
                .gap(6.0)
                .px(12.0)
                .py(6.0)
                .radius(999.0)
                .fill(k.c.layer_02)
                .child(
                    icon(&hobel_icons::GAUGE, 16.0)
                        .color(k.c.text_accent)
                        .a11y_hidden(),
                )
                .child(
                    text(crate::t!("player.car_badge"))
                        .font(TextStyle::new(11.5, 700.0).lh(15.0).tracking(0.5))
                        .color(k.c.text_muted),
                ),
        );

    let play_bg = if k.dark { Color::WHITE } else { k.c.text_base };
    let play_fg = if k.dark { k.c.bg_base } else { Color::WHITE };

    let giant_play = k.focus_ring(
        k.interactive(
            row()
                .key("car-play")
                .size(116.0, 116.0)
                .center()
                .radius(999.0)
                .fill(play_bg)
                .role("button")
                .label(if playing {
                    crate::t!("app.pause")
                } else {
                    crate::t!("app.play")
                })
                .cursor(Cursor::Pointer)
                .child(
                    icon(
                        if playing {
                            &glyphs::PAUSE
                        } else {
                            &glyphs::PLAY
                        },
                        52.0,
                    )
                    .color(play_fg)
                    .a11y_hidden(),
                )
                .on_press_tx(State::toggle_play),
        ),
        3.0,
        3.0,
    );

    let progress_bar = row()
        .w_full()
        .h(7.0)
        .radius(999.0)
        .fill(k.c.layer_02)
        .a11y_hidden()
        .child(
            el().w_frac(progress.max(0.02))
                .h_full()
                .radius(999.0)
                .fill(k.c.bg_accent),
        );

    let bottom_split = row()
        .w_full()
        .min_h(112.0)
        .center_y()
        .child(
            k.focus_ring(
                k.interactive(
                    row()
                        .key("car-back")
                        .grow(1.0)
                        .min_h(112.0)
                        .center()
                        .radius(20.0)
                        .role("button")
                        .label(crate::t!("player.skip_backward"))
                        .cursor(Cursor::Pointer)
                        .child(
                            row()
                                .size(68.0, 68.0)
                                .center()
                                .a11y_hidden()
                                .child(icon(&hobel_icons::ROTATE_CCW, 60.0).color(k.c.text_base))
                                .child(
                                    row()
                                        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                                        .center()
                                        .pt(5.0)
                                        .child(
                                            text(s.player.skip.0.to_string())
                                                .font(TextStyle::new(17.0, 750.0).lh(18.0))
                                                .font_features([(*b"tnum", 1)])
                                                .color(k.c.text_base),
                                        ),
                                ),
                        )
                        .on_press_tx(|s: &mut State, tx| {
                            s.player.skip_back();
                            s.playback_changed(tx);
                        }),
                ),
                2.0,
                -2.0,
            ),
        )
        .child(el().w(1.0).h(72.0).fill(k.c.border_muted).a11y_hidden())
        .child(
            k.focus_ring(
                k.interactive(
                    row()
                        .key("car-clip")
                        .grow(1.0)
                        .min_h(112.0)
                        .center()
                        .radius(20.0)
                        .role("button")
                        .label(crate::t!("player.add_clip"))
                        .cursor(Cursor::Pointer)
                        .child(
                            icon(&hobel_icons::BOOKMARK, 48.0)
                                .color(k.c.text_base)
                                .a11y_hidden(),
                        )
                        .on_press_tx(move |s: &mut State, tx| s.add_bookmark(&book_id, tx)),
                ),
                2.0,
                -2.0,
            ),
        );

    col()
        .key("car-mode")
        .w_full()
        .h_full()
        .px(20.0)
        .pt(top_inset + 12.0)
        .pb(bottom_inset + 24.0)
        .justify_between()
        .items_center()
        .child(header)
        .child(cover_art(book, s.cover(&book.id), cover_size, k))
        .child(
            col()
                .w_full()
                .items_center()
                .gap(20.0)
                .child(giant_play)
                .child(numbers(rem_str, k.c.text_base, 30.0))
                .child(progress_bar),
        )
        .child(bottom_split)
}

pub fn safety_notice_overlay(k: &Kit) -> El {
    let btn_bg = if k.dark { Color::WHITE } else { k.c.text_base };
    let btn_fg = if k.dark { k.c.bg_base } else { Color::WHITE };

    col()
        .key("car-safety-notice")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .px(28.0)
        .center()
        .fill(Color::BLACK.alpha(0.68))
        .hit()
        .child(
            col()
                .w_full()
                .max_w(360.0)
                .padding(24.0)
                .gap(16.0)
                .radius(20.0)
                .continuous_corners()
                .fill(k.c.layer_01)
                .border(1.0, k.c.border_muted)
                .items_center()
                .modal_trap()
                .child(
                    heading(crate::t!("player.car_safety_title"), 20.0, k)
                        .w_full()
                        .align(Align::Center),
                )
                .child(
                    text(crate::t!("player.car_safety_body"))
                        .w_full()
                        .font(TextStyle::new(14.5, 450.0).lh(21.0))
                        .color(k.c.text_base.alpha(0.92))
                        .wrap(),
                )
                .child(
                    k.focus_ring(
                        k.interactive(
                            row()
                                .key("car-safety-accept")
                                .w_full()
                                .min_h(50.0)
                                .px(20.0)
                                .center()
                                .radius(999.0)
                                .fill(btn_bg)
                                .role("button")
                                .label(crate::t!("player.car_safety_accept"))
                                .cursor(Cursor::Pointer)
                                .child(
                                    text(crate::t!("player.car_safety_accept"))
                                        .font(TextStyle::new(15.5, 700.0).lh(20.0))
                                        .color(btn_fg)
                                        .a11y_hidden(),
                                )
                                .on_press(|s: &mut State| s.accept_car_notice()),
                        ),
                        2.0,
                        2.0,
                    ),
                ),
        )
}
