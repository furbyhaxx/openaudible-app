use crate::theme::{Leading, Reflow, glass, ts};
use hobel::{
    Align, Color, Cursor, Cx, Edge, El, Icon, ScrollSpec, Shadow, Spring, SpringPair, Transition,
    Tx, col, icon, row, text,
};
use hobel_kit::{BottomSheet, Kit, SheetDetent};

use super::glyphs;
use super::player_controls::{
    PLAYER_STROKE, chapter_name, chapter_step_button, format_rate, scrubber, skip_ring_button,
    sleep_extend_strip, time_reading, timer_remaining_text, track_jump_strip,
};
use super::{car_mode, player_panels};
use crate::State;
use crate::model::{Book, SleepTimer, fmt_hms, fmt_remaining};
use crate::state::PlayerPanel;
use crate::theme::{body, book_sheet_gradient, cover_art, heading};

pub fn mount(s: &State, k: &Kit, cx: &mut Cx<State>, compact: bool) {
    let Some(book) = s.player.book() else { return };
    if s.sheet.detent() == SheetDetent::Closed {
        return;
    }
    let (width, height) = cx.window_size();
    let [top_inset, right_inset, bottom_inset, left_inset] = cx.safe_area();
    let touch = cx.touch_controls() || compact;
    let wide = !compact && width >= 820.0;
    let max_width = if wide { 920.0 } else { 520.0 };
    let usable = (width - left_inset - right_inset).min(max_width) - if wide { 64.0 } else { 40.0 };
    let reduced = cx.is_reduced_motion();
    let spring = if reduced {
        Spring::NONE
    } else {
        k.motion.overlay
    };

    let (grad_top, grad_bottom) = book_sheet_gradient(book, s.cover(&book.id), k);

    let full_page_content = match s.player_panel {
        PlayerPanel::CarMode => {
            car_mode::render(s, book, k, usable, height, top_inset, bottom_inset)
        }
        PlayerPanel::Chapters | PlayerPanel::UpNext => {
            player_panels::render_fullscreen(s, book, k, top_inset, bottom_inset)
        }
        PlayerPanel::Bookmarks => {
            player_panels::render_fullscreen(s, book, k, top_inset, bottom_inset)
        }
        _ => player_main(
            s,
            book,
            k,
            usable,
            height,
            top_inset,
            bottom_inset,
            wide,
            touch,
        ),
    };

    let use_dark_surface = matches!(
        s.player_panel,
        PlayerPanel::CarMode | PlayerPanel::Chapters | PlayerPanel::UpNext | PlayerPanel::Bookmarks
    );

    let mut page = col()
        .key("now-playing-page")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .min_h(0.0)
        .label(crate::t!("player.now_playing"))
        .role("dialog")
        .transition(if reduced {
            Transition::none()
        } else {
            Transition::move_edge(Edge::Bottom).springs(SpringPair {
                enter: spring,
                exit: spring,
            })
        })
        .modal_tx(false, |s: &mut State, tx| match s.player_panel {
            PlayerPanel::Main => s.close_player(tx),
            PlayerPanel::CarMode => s.exit_car_mode(tx),
            _ => s.set_player_panel(PlayerPanel::Main, tx),
        })
        .hit();

    page = if use_dark_surface {
        page.fill(k.c.bg_base)
    } else {
        page.gradient(grad_top, grad_bottom)
    };

    let mut page_inner = col().w_full().h_full().min_h(0.0).items_center().child(
        full_page_content
            .w_full()
            .max_w(max_width)
            .grow(1.0)
            .min_h(0.0),
    );

    if s.player_panel == PlayerPanel::Main && s.clip_toast_until > 0.0 {
        page_inner = page_inner.child(clip_saved_snackbar(k, top_inset, max_width));
    }

    if s.player_panel == PlayerPanel::CarMode && s.car_notice_open {
        page_inner = page_inner.child(car_mode::safety_notice_overlay(k));
    }

    cx.push_overlay(page.child(page_inner));

    // Sub-panels (Speed, Sleep Timer, Overflow, Audio Output) open as compact bottom sheets
    // over the full-screen player, keeping the cover and title dimmed behind them.
    let sheet_usable = usable.min(520.0);
    if let Some((detent, panel_body)) = match s.player_panel {
        PlayerPanel::Rate => Some((
            0.36_f32,
            player_panels::render_sheet(s, book, k, sheet_usable),
        )),
        PlayerPanel::Sleep => Some((
            0.9_f32,
            player_panels::render_sheet(s, book, k, sheet_usable),
        )),
        PlayerPanel::Overflow | PlayerPanel::AudioOutput => Some((
            0.9_f32,
            player_panels::render_sheet(s, book, k, sheet_usable),
        )),
        _ => None,
    } && s.panel_sheet.detent() != SheetDetent::Closed
    {
        BottomSheet::new("player-panel-sheet", &s.panel_sheet)
            .title(crate::t!("player.options"))
            .chromeless()
            .detents(&[detent])
            .surface_fill(k.c.layer_01)
            .max_width(max_width.min(520.0))
            .bind(|s: &mut State| &mut s.panel_sheet)
            .on_close(|s| s.player_panel = PlayerPanel::Main)
            .child(panel_body)
            .mount(k, cx);
    }
}

/// Height the stacked details of the narrow layout need: title block, chips, scrubber,
/// transport and tools with their gaps.
const NARROW_DETAILS_H: f32 = 446.0;
/// Height of the top bar of the main player.
const TOP_BAR_H: f32 = 44.0;

#[allow(clippy::too_many_arguments)]
fn player_main(
    s: &State,
    book: &Book,
    k: &Kit,
    width: f32,
    height: f32,
    top_inset: f32,
    bottom_inset: f32,
    wide: bool,
    touch: bool,
) -> El {
    let pixels = s.cover(&book.id);
    let top_pad = top_inset + if wide { 16.0 } else { 10.0 };
    let bottom_pad = bottom_inset
        + if height < 450.0 {
            0.0
        } else if wide {
            28.0
        } else {
            18.0
        };
    let body_gap = if wide { 20.0 } else { 0.0 };
    let body_h = (height - top_pad - bottom_pad - TOP_BAR_H - body_gap).max(0.0);
    let cover_size = if wide {
        body_h.clamp(140.0, 320.0)
    } else {
        let extra = if s.player.near_sleep_expiry() {
            80.0
        } else {
            0.0
        };
        width.min((body_h - NARROW_DETAILS_H - extra - 24.0).clamp(120.0, 290.0))
    };
    let cover = cover_art(book, pixels, cover_size, k);

    let receiver_pill = s.receiver.active.as_ref().map(|active| {
        let label = crate::tf!("receiver.casting_to", "name" => active.device.friendly_name);
        k.focus_ring(
            k.interactive(
                row()
                    .key("now-receiver-pill")
                    .min_h(44.0)
                    .px(12.0)
                    .gap(6.0)
                    .center_y()
                    .radius(999.0)
                    .fill(k.c.bg_accent.alpha(if k.dark { 0.28 } else { 0.16 }))
                    .border(1.0, k.c.bg_accent)
                    .focusable(true)
                    .role("button")
                    .label(label.clone())
                    .cursor(Cursor::Pointer)
                    .child(
                        icon(&hobel_icons::CAST, 15.0)
                            .color(k.c.text_accent)
                            .a11y_hidden(),
                    )
                    .child(
                        text(label)
                            .font(ts(12.5, 650.0).leading(16.0))
                            .color(k.c.text_base)
                            .max_lines(1)
                            .a11y_hidden(),
                    )
                    .on_press_tx(|s: &mut State, tx| {
                        s.set_player_panel(PlayerPanel::AudioOutput, tx);
                    }),
            ),
            2.0,
            -2.0,
        )
    });

    let audio_route_label = match &s.receiver.active {
        Some(active) => crate::tf!("receiver.casting_to", "name" => active.device.friendly_name),
        None => crate::t!("player.audio_output_devices").to_owned(),
    };

    let top_bar = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(8.0)
        .child(glass_circle_btn(
            "now-collapse",
            crate::t!("player.minimize"),
            &hobel_icons::CHEVRON_DOWN,
            k,
            |s, tx| s.close_player(tx),
        ))
        .children(receiver_pill)
        .child(
            row()
                .center_y()
                .gap(10.0)
                .child(glass_circle_btn(
                    "now-audio-route",
                    &audio_route_label,
                    &hobel_icons::CAST,
                    k,
                    |s, tx| s.set_player_panel(PlayerPanel::AudioOutput, tx),
                ))
                .child(glass_circle_btn(
                    "now-overflow",
                    crate::t!("player.more_player_options"),
                    &hobel_icons::MORE_VERTICAL,
                    k,
                    |s, tx| s.set_player_panel(PlayerPanel::Overflow, tx),
                )),
        );

    // Title, then the chapter as the heading when there is one, then the author: the book
    // stays identifiable without reading the cover.
    let chapter = chapter_name(s, book);
    let heading_text = chapter.clone().unwrap_or_else(|| book.title.clone());
    let book_line = chapter.is_some().then(|| book.title.clone());
    let author_line = (!book.author.trim().is_empty()).then(|| book.author.clone());
    let align = if wide { Align::Start } else { Align::Center };
    let mut title_block = col().w_full().gap(if wide { 4.0 } else { 2.0 });
    if !wide {
        title_block = title_block.items_center();
    }
    let title_block = title_block
        .children(book_line.map(|title| {
            text(title)
                .w_full()
                .font(ts(14.0, 560.0).leading(18.0))
                .color(k.c.text_muted)
                .align(align)
                .reflow()
        }))
        .child(if wide {
            heading(heading_text, 24.0, k).w_full().max_lines(2)
        } else {
            text(heading_text)
                .font(ts(19.0, 560.0).leading(24.0).tracking(-0.15))
                .color(k.c.text_base)
                .role("heading")
                .w_full()
                .align(Align::Center)
                .max_lines(if chapter.is_some() { 1 } else { 2 })
        })
        .children(author_line.map(|author| {
            text(author)
                .w_full()
                .font(ts(13.0, 450.0).leading(17.0))
                .color(k.c.text_muted)
                .align(align)
                .reflow()
        }));

    let book_id = book.id.clone();
    let pill_strip = row().key("now-pill-strip").w_full().gap(8.0).flex_wrap();
    let pill_strip = if wide {
        pill_strip.justify_start()
    } else {
        pill_strip.justify_center()
    }
    .child(outline_pill(
        "now-chapters",
        crate::t!("player.chapters"),
        Some(&hobel_icons::LIST),
        true,
        k,
        |s, tx| s.set_player_panel(PlayerPanel::Chapters, tx),
    ))
    .child(outline_pill(
        "now-bookmarks",
        crate::t!("player.clips_notes"),
        None,
        true,
        k,
        |s, tx| {
            s.clips_composer_open = false;
            s.set_player_panel(PlayerPanel::Bookmarks, tx);
        },
    ))
    .child(outline_pill(
        "now-book-details",
        crate::t!("player.book_details"),
        None,
        true,
        k,
        move |s, tx| {
            s.close_player(tx);
            s.open_book(book_id.clone(), tx);
        },
    ))
    .child(outline_pill(
        "now-up-next",
        crate::t!("player.up_next"),
        None,
        true,
        k,
        |s, tx| s.set_player_panel(PlayerPanel::UpNext, tx),
    ));

    let pos = s.player.position();
    let book_left = (book.duration - pos).max(0.0);
    let bounds = s.player.chapter_bounds();
    let chapter_scope = !s.full_book_scrubber && bounds.is_some();
    // The outer readings follow the scrubber; the middle names the other scope, so book and
    // chapter time are never mistaken for one another.
    let (left_ts, left_label, right_ts, right_label, other_scope) = match bounds {
        Some((start, end)) if chapter_scope => (
            fmt_hms((pos - start).max(0.0)),
            crate::t!("player.chapter_time_elapsed"),
            format!("-{}", fmt_hms((end - pos).max(0.0))),
            crate::t!("player.chapter_time_remaining"),
            Some(crate::tf!("player.book_remaining", "remaining" => fmt_remaining(book_left))),
        ),
        _ => (
            fmt_hms(pos),
            crate::t!("player.book_time_elapsed"),
            format!("-{}", fmt_hms(book_left)),
            crate::t!("player.book_time_remaining"),
            bounds.map(|(_, end)| {
                crate::tf!("player.chapter_remaining", "remaining" => fmt_remaining((end - pos).max(0.0)))
            }),
        ),
    };

    let scrubber_w = if wide {
        (width - cover_size - 44.0).max(240.0)
    } else {
        width.max(200.0)
    };

    let timestamps = row()
        .w_full()
        .justify_between()
        .center_y()
        .mt(if touch { -18.0 } else { -4.0 })
        .child(time_reading(
            left_ts,
            left_label,
            k.c.text_base.alpha(0.90),
            13.5,
        ))
        .children(other_scope.map(|scope| {
            k.focus_ring(
                k.interactive(
                    row()
                        .key("toggle-scrubber-mode")
                        .min_h(44.0)
                        .min_w(44.0)
                        .px(8.0)
                        .center()
                        .radius(999.0)
                        .focusable(true)
                        .role("button")
                        .label(crate::t!("player.toggle_scrubber"))
                        .cursor(Cursor::Pointer)
                        .child(
                            text(scope)
                                .font(ts(13.5, 500.0).leading(18.0))
                                .font_features([(*b"tnum", 1)])
                                .color(k.c.text_base.alpha(0.92))
                                .a11y_hidden(),
                        )
                        .on_press(|s: &mut State| {
                            s.full_book_scrubber = !s.full_book_scrubber;
                        }),
                ),
                2.0,
                -2.0,
            )
        }))
        .child(time_reading(
            right_ts,
            right_label,
            k.c.text_base.alpha(0.90),
            13.5,
        ));

    let slider = col()
        .w_full()
        .child(scrubber(
            s,
            k,
            "now-position",
            scrubber_w,
            touch,
            chapter_scope,
        ))
        .child(timestamps);

    let playing = s.player.is_playing();
    let play_bg = if k.dark { Color::WHITE } else { k.c.text_base };
    let play_fg = if k.dark { k.c.bg_base } else { Color::WHITE };

    let play_circle = k.focus_ring(
        k.interactive(
            row()
                .key("now-play")
                .focusable(true)
                .autofocus()
                .size(72.0, 72.0)
                .center()
                .radius(999.0)
                .fill(play_bg)
                .box_shadow(Shadow {
                    x: 0.0,
                    y: 6.0,
                    blur: 22.0,
                    spread: 0.0,
                    color: Color::BLACK.alpha(if k.dark { 0.42 } else { 0.16 }),
                    inset: false,
                })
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
                        30.0,
                    )
                    .color(play_fg)
                    .a11y_hidden(),
                )
                .on_press_tx(State::toggle_play),
        ),
        2.0,
        3.0,
    );

    let skip_back_btn = skip_ring_button(
        "now-back",
        crate::t!("player.skip_backward"),
        &hobel_icons::ROTATE_CCW,
        s.player.skip.0,
        k,
        |s, tx| {
            s.player.skip_back();
            s.playback_changed(tx);
        },
    );

    let skip_fwd_btn = skip_ring_button(
        "now-forward",
        crate::t!("player.skip_forward"),
        &hobel_icons::ROTATE_CW,
        s.player.skip.1,
        k,
        |s, tx| {
            s.player.skip_forward();
            s.playback_changed(tx);
        },
    );

    let prev_ch = chapter_step_button(
        "now-prev-chapter",
        crate::t!("player.prev_chapter"),
        &hobel_icons::SKIP_BACK,
        s.player.can_prev_chapter(),
        k,
        |s, tx| {
            s.player.prev_chapter();
            s.playback_changed(tx);
        },
    );

    let next_ch = chapter_step_button(
        "now-next-chapter",
        crate::t!("player.next_chapter"),
        &hobel_icons::SKIP_FORWARD,
        s.player.can_next_chapter(),
        k,
        |s, tx| {
            s.player.next_chapter();
            s.playback_changed(tx);
        },
    );

    let transport = row()
        .w_full()
        .justify_between()
        .center_y()
        .max_w(356.0)
        .self_center()
        .child(prev_ch)
        .child(skip_back_btn)
        .child(play_circle)
        .child(skip_fwd_btn)
        .child(next_ch);

    let timer = s.player.sleep_timer();
    let timer_active = timer != SleepTimer::Off;
    let (timer_caption, timer_label) = match s.player.sleep_timer_remaining() {
        Some(left) => {
            let time = timer_remaining_text(left);
            let label = crate::tf!("player.sleep_stops_in", "time" => time.clone());
            (
                time,
                format!("{}: {label}", crate::t!("player.sleep_timer")),
            )
        }
        None => {
            let caption = timer.short_label();
            (caption.clone(), caption)
        }
    };
    let clip_book_id = book.id.clone();

    let tools = row()
        .w_full()
        .justify_between()
        .center_y()
        .max_w(360.0)
        .self_center()
        .child(
            util_stack(
                "now-speed",
                crate::t!("player.speed"),
                crate::t!("player.speed"),
                None,
                Some(format_rate(s.player.rate)),
                (s.player.rate - 1.0).abs() > 0.01,
                k,
                |s, tx| s.set_player_panel(PlayerPanel::Rate, tx),
            )
            .a11y_value(format_rate(s.player.rate)),
        )
        .child(util_stack(
            "now-car-mode",
            crate::t!("player.car_mode"),
            crate::t!("player.car_mode"),
            Some(&hobel_icons::GAUGE),
            None,
            false,
            k,
            |s, tx| s.request_car_mode(tx),
        ))
        .child(
            util_stack(
                "now-sleep",
                &timer_caption,
                &timer_label,
                Some(&hobel_icons::TIMER),
                None,
                timer_active,
                k,
                |s, tx| s.set_player_panel(PlayerPanel::Sleep, tx),
            )
            .label(crate::t!("player.sleep_timer"))
            .a11y_value(if timer_active {
                timer_caption.clone()
            } else {
                crate::t!("player.sleep_off").to_string()
            }),
        )
        .child(util_stack(
            "now-quick-clip",
            crate::t!("player.quick_clip"),
            crate::t!("player.quick_clip"),
            Some(&hobel_icons::BOOKMARK_PLUS),
            None,
            false,
            k,
            move |s, tx| s.add_bookmark(&clip_book_id, tx),
        ));

    let details = col()
        .w_full()
        .min_w(0.0)
        .gap(if wide { 18.0 } else { 16.0 })
        .child(title_block)
        .child(pill_strip)
        .child(slider)
        .child(transport)
        .children(track_jump_strip(s, k))
        .child(tools)
        .children(sleep_extend_strip(s, k))
        .children(
            s.player
                .error_message()
                .map(|error| body(error, k).color(k.c.danger.fg).role("alert")),
        );

    // Short windows scroll instead of clipping the transport and tools off the screen: the
    // wide layout keeps the cover fixed and scrolls the details beside it.
    if wide {
        col()
            .w_full()
            .h_full()
            .px(32.0)
            .pt(top_pad)
            .pb(bottom_pad)
            .gap(body_gap)
            .child(top_bar)
            .child(
                row()
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .gap(40.0)
                    .items_center()
                    .child(cover)
                    .child(
                        col()
                            .key("now-scroll")
                            .grow(1.0)
                            .min_w(0.0)
                            .h_full()
                            .min_h(0.0)
                            .scroll(ScrollSpec::default())
                            .child(col().w_full().min_h(body_h).justify_center().child(details)),
                    ),
            )
    } else {
        col()
            .w_full()
            .h_full()
            .px(20.0)
            .pt(top_pad)
            .pb(bottom_pad)
            .items_center()
            .child(top_bar)
            .child(
                col()
                    .key("now-scroll")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec::default())
                    .child(
                        col()
                            .w_full()
                            .min_h(body_h)
                            .justify_between()
                            .items_center()
                            .child(col().w_full().grow(1.0).center().py(12.0).child(cover))
                            .child(details),
                    ),
            )
    }
}

fn clip_saved_snackbar(k: &Kit, top_inset: f32, max_width: f32) -> El {
    let (bg, fg) = (k.c.text_base, k.c.bg_base);

    let card = row()
        .key("clip-saved-snackbar")
        .w_full()
        .max_w((max_width - 32.0).min(460.0))
        .min_h(52.0)
        .px(16.0)
        .py(10.0)
        .gap(12.0)
        .center_y()
        .radius(12.0)
        .fill(bg)
        .box_shadow(Shadow {
            x: 0.0,
            y: 6.0,
            blur: 20.0,
            spread: 0.0,
            color: Color::BLACK.alpha(0.32),
            inset: false,
        })
        .role("status")
        .child(
            row()
                .size(24.0, 24.0)
                .center()
                .radius(999.0)
                .fill(k.c.bg_accent)
                .a11y_hidden()
                .child(icon(&hobel_icons::CHECK, 14.0).color(k.c.submit_icon)),
        )
        .child(
            text(crate::t!("toast.clip_saved"))
                .font(ts(15.0, 500.0).leading(20.0))
                .color(fg)
                .grow(1.0)
                .reflow(),
        )
        .child(
            k.focus_ring(
                k.interactive(
                    row()
                        .key("clip-saved-edit")
                        .min_w(44.0)
                        .min_h(44.0)
                        .px(8.0)
                        .center()
                        .radius(8.0)
                        .focusable(true)
                        .role("button")
                        .label(crate::t!("player.edit_clip"))
                        .cursor(Cursor::Pointer)
                        .child(
                            text(crate::t!("player.edit_clip"))
                                .font(ts(15.0, 700.0).leading(20.0))
                                .color(fg)
                                .a11y_hidden(),
                        )
                        .on_press_tx(|s: &mut State, tx| {
                            if let Some(clip_id) = s.last_clip_id.clone() {
                                s.begin_edit_clip(&clip_id);
                            } else {
                                s.clip_toast_until = 0.0;
                            }
                            s.set_player_panel(PlayerPanel::Bookmarks, tx);
                        }),
                ),
                2.0,
                -2.0,
            ),
        );

    row()
        .pin(
            Some(16.0),
            Some(top_inset + TOP_BAR_H + 18.0),
            Some(16.0),
            None,
        )
        .justify_center()
        .child(card)
}

fn glass_circle_btn(
    key: &str,
    label: &str,
    symbol: &'static Icon,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let fill = glass(
        if k.dark {
            Color::BLACK.alpha(0.34)
        } else {
            Color::WHITE.alpha(0.62)
        },
        k.c.layer_02,
    );
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .size(44.0, 44.0)
                .center()
                .radius(999.0)
                .fill(fill)
                .focusable(true)
                .role("button")
                .label(label)
                .cursor(Cursor::Pointer)
                .child(
                    icon(symbol, 20.0)
                        .icon_stroke_scale(PLAYER_STROKE)
                        .color(k.c.text_base)
                        .a11y_hidden(),
                )
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
}

fn outline_pill(
    key: &str,
    label: &str,
    symbol: Option<&'static Icon>,
    show_label: bool,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .min_h(44.0)
                .min_w(48.0)
                .px(if show_label { 16.0 } else { 14.0 })
                .gap(7.0)
                .center()
                .radius(999.0)
                .fill(glass(k.c.layer_01.alpha(0.68), k.c.layer_01))
                .border(1.0, k.c.border_strong)
                .focusable(true)
                .role("button")
                .label(label)
                .cursor(Cursor::Pointer)
                .children(symbol.map(|s| {
                    icon(s, 18.0)
                        .icon_stroke_scale(PLAYER_STROKE)
                        .color(k.c.text_base)
                        .a11y_hidden()
                }))
                .children(show_label.then(|| {
                    text(label.to_string())
                        .font(ts(14.0, 500.0).leading(18.0))
                        .color(k.c.text_base)
                        .a11y_hidden()
                }))
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
}

#[allow(clippy::too_many_arguments)]
fn util_stack(
    key: &str,
    caption: &str,
    label: &str,
    symbol: Option<&'static Icon>,
    top_text: Option<String>,
    accent: bool,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let fg = if accent {
        k.c.text_accent
    } else {
        k.c.text_base
    };
    let top = if let Some(sym) = symbol {
        icon(sym, 22.0)
            .icon_stroke_scale(PLAYER_STROKE)
            .color(fg)
            .a11y_hidden()
    } else {
        text(top_text.unwrap_or_default())
            .font(ts(15.5, 500.0).leading(21.0))
            .font_features([(*b"tnum", 1)])
            .color(fg)
            .a11y_hidden()
    };
    k.focus_ring(
        k.interactive(
            col()
                .key(key)
                .min_w(64.0)
                .min_h(52.0)
                .px(6.0)
                .center()
                .gap(4.0)
                .radius(12.0)
                .focusable(true)
                .role("button")
                .label(label)
                .cursor(Cursor::Pointer)
                .child(top)
                .child(
                    text(caption.to_string())
                        .font(ts(12.5, 450.0).leading(15.0))
                        .color(if accent {
                            k.c.text_accent
                        } else {
                            k.c.text_muted
                        })
                        .reflow()
                        .a11y_hidden(),
                )
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
}
