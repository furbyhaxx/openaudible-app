use crate::theme::{Leading, ts};
use hobel::{Align, Color, Cursor, El, ScrollSpec, col, el, icon, row, text};
use hobel_kit::Kit;

use super::glyphs;
use super::player_controls::chapter_name;
use crate::State;
use crate::model::{Book, fmt_hms};
use crate::theme::{cover_art, heading, numbers};

/// Height of the controls, readout and clip button of one car-mode column, with their gaps.
const CONTROLS_H: f32 = 344.0;
/// Height of the title and chapter lines.
const IDENTITY_H: f32 = 96.0;
const HEADER_H: f32 = 48.0;

pub fn render(
    s: &State,
    book: &Book,
    k: &Kit,
    width: f32,
    height: f32,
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

    let pad_top = top_inset + 12.0;
    let pad_bottom = bottom_inset + 24.0;
    let body_h = (height - pad_top - pad_bottom - HEADER_H - 12.0).max(0.0);
    // Two panes when the column is wide and short: identity left, controls right.
    let two_panes = width >= 560.0 && body_h < CONTROLS_H + IDENTITY_H + 120.0;
    let cover_room = if two_panes {
        body_h - IDENTITY_H - 32.0
    } else {
        body_h - CONTROLS_H - IDENTITY_H - 48.0
    };
    let cover_size = cover_room.min(width.min(200.0));
    let cover = (cover_size >= 110.0).then(|| cover_art(book, s.cover(&book.id), cover_size, k));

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
                        .font(ts(11.5, 700.0).leading(15.0).tracking(0.5))
                        .color(k.c.text_muted),
                ),
        );

    let chapter = chapter_name(s, book);
    let sub_line = chapter.unwrap_or_else(|| book.author.clone());
    let align = if two_panes {
        Align::Start
    } else {
        Align::Center
    };
    let mut identity = col().w_full().gap(6.0);
    if !two_panes {
        identity = identity.items_center();
    }
    let identity = identity
        .child(
            heading(book.title.clone(), 26.0, k)
                .w_full()
                .align(align)
                .max_lines(2),
        )
        .children((!sub_line.trim().is_empty()).then(|| {
            text(sub_line)
                .w_full()
                .font(ts(17.0, 500.0).leading(22.0))
                .color(k.c.text_muted)
                .align(align)
                .max_lines(1)
        }));

    let play_bg = if k.dark { Color::WHITE } else { k.c.text_base };
    let play_fg = if k.dark { k.c.bg_base } else { Color::WHITE };

    let giant_play = k.focus_ring(
        k.interactive(
            row()
                .key("car-play")
                .focusable(true)
                .autofocus()
                .size(112.0, 112.0)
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

    let back = car_skip(
        "car-back",
        crate::tf!("player.skip_back_seconds", "seconds" => s.player.skip.0),
        &hobel_icons::ROTATE_CCW,
        s.player.skip.0,
        k,
        |s, tx| {
            s.player.skip_back();
            s.playback_changed(tx);
        },
    );
    let forward = car_skip(
        "car-forward",
        crate::tf!("player.skip_forward_seconds", "seconds" => s.player.skip.1),
        &hobel_icons::ROTATE_CW,
        s.player.skip.1,
        k,
        |s, tx| {
            s.player.skip_forward();
            s.playback_changed(tx);
        },
    );

    let transport = row()
        .w_full()
        .center_y()
        .justify_between()
        .max_w(380.0)
        .self_center()
        .child(back)
        .child(giant_play)
        .child(forward);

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

    let saved = s.clip_toast_until > 0.0;
    let book_id = book.id.clone();
    let clip = k.focus_ring(
        k.interactive(
            row()
                .key("car-clip")
                .w_full()
                .min_h(72.0)
                .gap(12.0)
                .center()
                .radius(20.0)
                .fill(k.c.layer_02)
                .role("button")
                .label(crate::t!("player.add_clip"))
                .cursor(Cursor::Pointer)
                .child(
                    icon(&hobel_icons::BOOKMARK_PLUS, 32.0)
                        .color(k.c.text_base)
                        .a11y_hidden(),
                )
                .child(
                    text(crate::t!("player.add_clip"))
                        .font(ts(18.0, 650.0).leading(24.0))
                        .color(k.c.text_base)
                        .a11y_hidden(),
                )
                .on_press_tx(move |s: &mut State, tx| s.add_bookmark(&book_id, tx)),
        ),
        2.0,
        -2.0,
    );
    // Reserved so the confirmation never moves the controls above it.
    let clip_feedback = row()
        .key("car-clip-saved")
        .h(24.0)
        .center_y()
        .gap(8.0)
        .children(saved.then(|| {
            icon(&hobel_icons::CHECK, 18.0)
                .color(k.c.text_accent)
                .a11y_hidden()
        }))
        .children(saved.then(|| {
            text(crate::t!("player.car_clip_saved"))
                .font(ts(15.0, 600.0).leading(20.0))
                .color(k.c.text_accent)
                .role("status")
        }));

    let controls = col()
        .w_full()
        .gap(16.0)
        .items_center()
        .child(transport)
        .child(numbers(rem_str, k.c.text_base, 30.0))
        .child(progress_bar)
        .child(clip)
        .child(clip_feedback);

    let content = if two_panes {
        row()
            .w_full()
            .min_h(body_h)
            .gap(32.0)
            .items_center()
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(16.0)
                    .children(cover)
                    .child(identity),
            )
            .child(controls.grow(1.0).min_w(0.0))
    } else {
        col()
            .w_full()
            .min_h(body_h)
            .justify_between()
            .items_center()
            .gap(16.0)
            .children(cover)
            .child(identity)
            .child(controls)
    };

    col()
        .key("car-mode")
        .w_full()
        .h_full()
        .px(20.0)
        .pt(pad_top)
        .pb(pad_bottom)
        .gap(12.0)
        .items_center()
        .child(header)
        .child(
            col()
                .key("car-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(content),
        )
}

/// A large skip button: the arrow ring with the number of seconds it jumps.
fn car_skip(
    key: &str,
    label: String,
    symbol: &'static hobel::Icon,
    seconds: u32,
    k: &Kit,
    f: impl Fn(&mut State, &mut hobel::Tx) + 'static,
) -> El {
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .size(88.0, 88.0)
                .center()
                .radius(999.0)
                .role("button")
                .label(label)
                .cursor(Cursor::Pointer)
                .child(
                    row()
                        .size(68.0, 68.0)
                        .center()
                        .a11y_hidden()
                        .child(icon(symbol, 60.0).color(k.c.text_base))
                        .child(
                            row()
                                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                                .center()
                                .pt(5.0)
                                .child(
                                    text(seconds.to_string())
                                        .font(ts(17.0, 750.0).leading(18.0))
                                        .font_features([(*b"tnum", 1)])
                                        .color(k.c.text_base),
                                ),
                        ),
                )
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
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
                        .font(ts(14.5, 450.0).leading(21.0))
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
                                        .font(ts(15.5, 700.0).leading(20.0))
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
