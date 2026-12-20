use hobel::{Color, Cursor, El, col, el, icon, row, text};
use hobel_kit::Kit;

use super::glyphs;
use super::{frameless_icon, player_controls};
use crate::State;
use crate::model::{SleepTimer, fmt_remaining};
use crate::state::PlayerPanel;
use crate::theme::{Leading, Reflow, cover_art, ts};

pub fn render(
    s: &State,
    k: &Kit,
    compact: bool,
    width: f32,
    keyboard: bool,
    reduced_transparency: bool,
) -> El {
    let book = s.player.book().expect("book for mini player");
    if compact && keyboard {
        return el().h(0.0);
    }
    let playing = s.player.is_playing();
    let position = s.player.position();
    let headline = book.title.clone();
    let detail = player_controls::chapter_name(s, book).unwrap_or_else(|| book.author.clone());
    let rem = fmt_remaining((book.duration - position).max(0.0));
    let subline = if let Some(err) = s.player.error_message() {
        err.to_owned()
    } else if let Some(active) = &s.receiver.active {
        let on_rx = crate::tf!("receiver.on_mini", "name" => active.device.friendly_name);
        format!("{on_rx} · {rem}")
    } else if detail.trim().is_empty() {
        rem
    } else {
        format!("{rem} · {detail}")
    };
    let subline_color = if s.player.error.is_some() {
        k.c.danger.fg
    } else {
        k.c.text_muted
    };
    let play_icon = if playing {
        &glyphs::PAUSE
    } else {
        &glyphs::PLAY
    };
    let progress = if book.duration > 0.0 {
        (position / book.duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };

    let play_bg = if k.dark { Color::WHITE } else { k.c.text_base };
    let play_fg = if k.dark { k.c.bg_base } else { Color::WHITE };

    if compact {
        let info = row()
            .center_y()
            .gap(11.0)
            .grow(1.0)
            .min_w(44.0)
            .min_h(52.0)
            .cursor(Cursor::Pointer)
            .key("open-now-playing")
            .role("button")
            .label(crate::tf!("player.open_now_playing", "title" => book.title))
            .child(cover_art(book, s.cover(&book.id), 44.0, k))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(
                        text(headline)
                            .font(ts(14.0, 700.0).leading(18.0))
                            .color(k.c.text_base)
                            .reflow()
                            .a11y_hidden(),
                    )
                    .child(
                        text(subline.clone())
                            .font(ts(12.5, 450.0).leading(16.0))
                            .font_features([(*b"tnum", 1)])
                            .color(subline_color)
                            .reflow()
                            .a11y_hidden(),
                    ),
            )
            .on_press(|s: &mut State| s.open_player());
        let info = k.focus_ring(info, 2.0, -2.0);

        let skip_back = player_controls::skip_ring_button(
            "mini-back",
            crate::t!("player.skip_backward"),
            &hobel_icons::ROTATE_CCW,
            s.player.skip.0,
            k,
            |s, tx| {
                s.player.skip_back();
                s.playback_changed(tx);
            },
        );

        let play_circle = k.focus_ring(
            k.interactive(
                row()
                    .key("mini-play")
                    .size(44.0, 44.0)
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
                    .child(icon(play_icon, 20.0).color(play_fg).a11y_hidden())
                    .on_press_tx(State::toggle_play),
            ),
            2.0,
            2.0,
        );

        return col()
            .key("mini-player")
            .w_full()
            .fill(k.c.bg_base)
            .border_sides([0.75, 0.0, 0.0, 0.0], k.c.border_muted)
            .child(
                row()
                    .w_full()
                    .h(2.0)
                    .fill(k.c.layer_02)
                    .a11y_hidden()
                    .child(el().w_frac(progress).h_full().fill(k.c.bg_accent)),
            )
            .child(
                row()
                    .w_full()
                    .min_h(64.0)
                    .center_y()
                    .px(12.0)
                    .py(6.0)
                    .gap(6.0)
                    .child(info)
                    .child(skip_back)
                    .child(play_circle),
            );
    }

    let info = row()
        .center_y()
        .gap(12.0)
        .grow(1.0)
        .min_w(44.0)
        .min_h(48.0)
        .cursor(Cursor::Pointer)
        .key("open-now-playing")
        .role("button")
        .label(crate::tf!("player.open_now_playing", "title" => book.title))
        .child(cover_art(book, s.cover(&book.id), 44.0, k))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(headline)
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .reflow()
                        .a11y_hidden(),
                )
                .child(
                    text(subline)
                        .font(k.ty.small)
                        .color(subline_color)
                        .reflow()
                        .a11y_hidden(),
                ),
        )
        .on_press(|s: &mut State| s.open_player());
    let info = k.focus_ring(info, 2.0, -2.0);

    let play_circle = k.focus_ring(
        k.interactive(
            row()
                .key("mini-play")
                .size(44.0, 44.0)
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
                .child(icon(play_icon, 20.0).color(play_fg).a11y_hidden())
                .on_press_tx(State::toggle_play),
        ),
        2.0,
        2.0,
    );

    let controls = row()
        .center_y()
        .gap(4.0)
        .child(frameless_icon(
            "mini-back",
            crate::t!("player.skip_backward"),
            &hobel_icons::ROTATE_CCW,
            19.0,
            k.c.icon_base,
            k,
            |s, tx| {
                s.player.skip_back();
                s.playback_changed(tx);
            },
        ))
        .child(play_circle)
        .child(frameless_icon(
            "mini-forward",
            crate::t!("player.skip_forward"),
            &hobel_icons::ROTATE_CW,
            19.0,
            k.c.icon_base,
            k,
            |s, tx| {
                s.player.skip_forward();
                s.playback_changed(tx);
            },
        ));

    let speed_btn = k.focus_ring(
        k.interactive(
            row()
                .key("mini-speed")
                .min_w(44.0)
                .min_h(44.0)
                .px(10.0)
                .center()
                .radius(999.0)
                .role("button")
                .label(crate::t!("player.playback_speed"))
                .a11y_value(player_controls::format_rate(s.player.rate))
                .cursor(Cursor::Pointer)
                .child(
                    text(player_controls::format_rate(s.player.rate))
                        .font(ts(13.0, 600.0).leading(16.0))
                        .font_features([(*b"tnum", 1)])
                        .color(k.c.text_muted)
                        .a11y_hidden(),
                )
                .on_press_tx(|s: &mut State, tx| {
                    s.open_player();
                    s.set_player_panel(PlayerPanel::Rate, tx);
                }),
        ),
        2.0,
        -2.0,
    );

    let bar = col()
        .key("mini-player")
        .w_full()
        .fill(k.c.layer_01)
        .border_sides([0.75, 0.0, 0.0, 0.0], k.c.border_muted)
        .child(
            row()
                .w_full()
                .h(2.0)
                .fill(k.c.border_muted.alpha(0.35))
                .a11y_hidden()
                .child(el().w_frac(progress).h_full().fill(k.c.bg_accent)),
        )
        .child(
            row()
                .min_h(66.0)
                .center_y()
                .gap(18.0)
                .px(24.0)
                .child(info)
                .child(controls)
                .child(player_controls::scrubber(
                    s,
                    k,
                    "mini-position",
                    if width < 760.0 { 120.0 } else { 200.0 },
                    false,
                    false,
                ))
                .children((width >= 690.0).then_some(speed_btn))
                .children((width >= 690.0).then(|| {
                    frameless_icon(
                        "mini-sleep",
                        crate::t!("player.sleep_timer"),
                        &hobel_icons::TIMER,
                        18.0,
                        if s.player.sleep_timer() != SleepTimer::Off {
                            k.c.text_accent
                        } else {
                            k.c.icon_muted
                        },
                        k,
                        |s, tx| {
                            s.open_player();
                            s.set_player_panel(PlayerPanel::Sleep, tx);
                        },
                    )
                }))
                .child(frameless_icon(
                    "mini-expand",
                    crate::t!("player.expand"),
                    &hobel_icons::CHEVRON_UP,
                    19.0,
                    k.c.icon_muted,
                    k,
                    |s, _| s.open_player(),
                )),
        );
    let _ = reduced_transparency;
    bar
}
