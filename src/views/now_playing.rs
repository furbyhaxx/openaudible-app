use hobel::{
    Align, Color, Cursor, Cx, Edge, El, Icon, Shadow, Spring, SpringPair, TextStyle, Transition,
    Tx, col, icon, row, text,
};
use hobel_kit::{BottomSheet, Kit, SheetDetent};

use super::player_controls::{format_rate, scrubber, skip_ring_button, PLAYER_STROKE};
use super::glyphs;
use super::{car_mode, frameless_icon_stroked, player_panels};
use crate::State;
use crate::model::{Book, SleepTimer, fmt_hms, fmt_remaining};
use crate::state::PlayerPanel;
use crate::theme::{body, book_sheet_gradient, cover_art, heading, numbers};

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
        PlayerPanel::CarMode => car_mode::render(s, book, k, usable, top_inset, bottom_inset),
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
        PlayerPanel::CarMode
            | PlayerPanel::Chapters
            | PlayerPanel::UpNext
            | PlayerPanel::Bookmarks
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
            Transition::move_edge(Edge::Bottom)
                .springs(SpringPair {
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

    let mut page_inner = col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .items_center()
        .child(full_page_content.w_full().max_w(max_width).grow(1.0).min_h(0.0));

    if s.player_panel == PlayerPanel::Main && s.clip_toast_until > 0.0 {
        page_inner = page_inner.child(clip_saved_snackbar(k, bottom_inset, max_width));
    }

    if s.player_panel == PlayerPanel::CarMode && s.car_notice_open {
        page_inner = page_inner.child(car_mode::safety_notice_overlay(k));
    }

    cx.push_overlay(page.child(page_inner));

    // Sub-panels (Speed, Sleep Timer, Overflow, Audio Output) open as compact bottom sheets
    // over the full-screen player, keeping the cover and title dimmed behind them.
    if let Some((detent, panel_body)) = match s.player_panel {
        PlayerPanel::Rate => Some((0.36_f32, player_panels::render_sheet(s, book, k, usable))),
        PlayerPanel::Sleep => Some((0.68_f32, player_panels::render_sheet(s, book, k, usable))),
        PlayerPanel::Overflow | PlayerPanel::AudioOutput => {
            Some((0.58_f32, player_panels::render_sheet(s, book, k, usable)))
        }
        _ => None,
    } && s.panel_sheet.detent() != SheetDetent::Closed
    {
        BottomSheet::new("player-panel-sheet", &s.panel_sheet)
            .title(crate::t!("player.options"))
            .chromeless()
            .detents(&[detent])
            .surface_fill(k.c.layer_01)
            .max_width(max_width)
            .bind(|s: &mut State| &mut s.panel_sheet)
            .on_close(|s| s.player_panel = PlayerPanel::Main)
            .child(panel_body)
            .mount(k, cx);
    }
}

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
    let cover_size = if wide {
        320.0
    } else {
        width.min((height * 0.34).clamp(196.0, 290.0))
    };
    let cover = cover_art(book, pixels, cover_size, k);

    let top_bar = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(glass_circle_btn(
            "now-collapse",
            crate::t!("player.minimize"),
            &hobel_icons::CHEVRON_DOWN,
            k,
            |s, tx| s.close_player(tx),
        ))
        .child(
            row()
                .center_y()
                .gap(10.0)
                .child(glass_circle_btn(
                    "now-audio-route",
                    crate::t!("player.audio_output_devices"),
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

    let chapter_title = s
        .player
        .chapter_index()
        .map(|index| book.chapters[index].title.clone())
        .unwrap_or_else(|| book.title.clone());

    let title_block = if wide {
        col()
            .w_full()
            .gap(4.0)
            .child(
                text(book.title.clone())
                    .w_full()
                    .font(TextStyle::new(14.0, 500.0).lh(18.0))
                    .color(k.c.text_muted)
                    .truncate(),
            )
            .child(heading(chapter_title, 24.0, k).w_full().max_lines(2))
    } else {
        col()
            .w_full()
            .items_center()
            .gap(2.0)
            .child(
                text(chapter_title)
                    .font(TextStyle::new(19.0, 560.0).lh(24.0).tracking(-0.15))
                    .color(k.c.text_base)
                    .role("heading")
                    .w_full()
                    .align(Align::Center)
                    .max_lines(1),
            )
    };

    let book_id = book.id.clone();
    let pill_strip = row()
        .key("now-pill-strip")
        .w_full()
        .gap(10.0)
        .scroll_x()
        .child(outline_pill(
            "now-chapters",
            crate::t!("player.chapters"),
            Some(&hobel_icons::LIST),
            false,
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
    let book_rem = fmt_remaining((book.duration - pos).max(0.0));
    let (left_ts, right_ts) = if !s.full_book_scrubber
        && let Some((start, end)) = s.player.chapter_bounds()
    {
        let ch_elapsed = (pos - start).max(0.0);
        let ch_rem = (end - pos).max(0.0);
        (fmt_hms(ch_elapsed), format!("-{}", fmt_hms(ch_rem)))
    } else {
        (
            fmt_hms(pos),
            format!("-{}", fmt_hms((book.duration - pos).max(0.0))),
        )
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
        .child(numbers(left_ts, k.c.text_base.alpha(0.90), 13.5))
        .child(
            k.focus_ring(
                k.interactive(
                    row()
                        .key("toggle-scrubber-mode")
                        .min_h(44.0)
                        .min_w(44.0)
                        .px(8.0)
                        .center()
                        .radius(999.0)
                        .role("button")
                        .label(crate::t!("player.toggle_scrubber"))
                        .cursor(Cursor::Pointer)
                        .child(
                            text(if s.full_book_scrubber {
                                crate::tf!("player.book_remaining", "remaining" => book_rem)
                            } else {
                                book_rem
                            })
                            .font(TextStyle::new(13.5, 500.0).lh(18.0))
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
            ),
        )
        .child(numbers(right_ts, k.c.text_base.alpha(0.90), 13.5));

    let slider = col()
        .w_full()
        .child(scrubber(
            s,
            k,
            "now-position",
            scrubber_w,
            touch,
            !s.full_book_scrubber,
        ))
        .child(timestamps);

    let playing = s.player.is_playing();
    let play_bg = if k.dark { Color::WHITE } else { k.c.text_base };
    let play_fg = if k.dark { k.c.bg_base } else { Color::WHITE };

    let play_circle = k.focus_ring(
        k.interactive(
            row()
                .key("now-play")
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

    let prev_ch = frameless_icon_stroked(
        "now-prev-chapter",
        crate::t!("player.prev_chapter"),
        &hobel_icons::SKIP_BACK,
        26.0,
        PLAYER_STROKE,
        k.c.text_base,
        k,
        |s, tx| {
            let idx = s.player.chapter_index().unwrap_or(0).saturating_sub(1);
            s.player.jump_to_chapter(idx);
            s.playback_changed(tx);
        },
    );

    let next_ch = frameless_icon_stroked(
        "now-next-chapter",
        crate::t!("player.next_chapter"),
        &hobel_icons::SKIP_FORWARD,
        26.0,
        PLAYER_STROKE,
        k.c.text_base,
        k,
        |s, tx| {
            let next = s.player.chapter_index().map_or(0, |i| i + 1);
            s.player.jump_to_chapter(next);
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

    let timer_active = s.player.sleep_timer() != SleepTimer::Off;
    let timer_caption = s.player.sleep_timer().short_label();
    let clip_book_id = book.id.clone();

    let tools = row()
        .w_full()
        .justify_between()
        .center_y()
        .max_w(360.0)
        .self_center()
        .child(util_stack(
            "now-speed",
            crate::t!("player.speed"),
            None,
            Some(format_rate(s.player.rate)),
            (s.player.rate - 1.0).abs() > 0.01,
            k,
            |s, tx| s.set_player_panel(PlayerPanel::Rate, tx),
        ))
        .child(util_stack(
            "now-car-mode",
            crate::t!("player.car_mode"),
            Some(&hobel_icons::GAUGE),
            None,
            false,
            k,
            |s, tx| s.request_car_mode(tx),
        ))
        .child(util_stack(
            "now-sleep",
            &timer_caption,
            Some(&hobel_icons::TIMER),
            None,
            timer_active,
            k,
            |s, tx| s.set_player_panel(PlayerPanel::Sleep, tx),
        ))
        .child(util_stack(
            "now-quick-clip",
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
        .child(tools)
        .children(
            s.player
                .error
                .as_ref()
                .map(|error| body(error, k).color(k.c.danger.fg).role("alert")),
        );

    let top_pad = top_inset + if wide { 16.0 } else { 10.0 };
    let bottom_pad = bottom_inset + if wide { 28.0 } else { 18.0 };

    if wide {
        col()
            .w_full()
            .h_full()
            .px(32.0)
            .pt(top_pad)
            .pb(bottom_pad)
            .gap(20.0)
            .child(top_bar)
            .child(
                row()
                    .w_full()
                    .grow(1.0)
                    .gap(40.0)
                    .items_center()
                    .child(cover)
                    .child(details.grow(1.0)),
            )
    } else {
        col()
            .w_full()
            .h_full()
            .px(20.0)
            .pt(top_pad)
            .pb(bottom_pad)
            .justify_between()
            .items_center()
            .child(top_bar)
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .center()
                    .py(12.0)
                    .child(cover),
            )
            .child(details)
    }
}

fn clip_saved_snackbar(k: &Kit, bottom_inset: f32, max_width: f32) -> El {
    let bg = Color::WHITE;
    let fg = hobel::color::hex("#0E1724").expect("ink");
    let green = hobel::color::hex("#2E7D32").expect("green");

    row()
        .key("clip-saved-snackbar")
        .pin(Some(16.0), None, Some(16.0), Some(bottom_inset + 14.0))
        .max_w(max_width - 32.0)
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
                .fill(green)
                .a11y_hidden()
                .child(icon(&hobel_icons::CHECK, 14.0).color(Color::WHITE)),
        )
        .child(
            text(crate::t!("toast.clip_saved"))
                .font(TextStyle::new(15.0, 500.0).lh(20.0))
                .color(fg)
                .grow(1.0)
                .truncate(),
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
                        .role("button")
                        .label(crate::t!("player.edit_clip"))
                        .cursor(Cursor::Pointer)
                        .child(
                            text(crate::t!("player.edit_clip"))
                                .font(TextStyle::new(15.0, 700.0).lh(20.0))
                                .color(fg)
                                .a11y_hidden(),
                        )
                        .on_press_tx(|s: &mut State, tx| {
                            s.clip_toast_until = 0.0;
                            s.clips_composer_open = true;
                            s.set_player_panel(PlayerPanel::Bookmarks, tx);
                        }),
                ),
                2.0,
                -2.0,
            ),
        )
}

fn glass_circle_btn(
    key: &str,
    label: &str,
    symbol: &'static Icon,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let fill = if k.dark {
        Color::BLACK.alpha(0.34)
    } else {
        Color::WHITE.alpha(0.62)
    };
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .size(44.0, 44.0)
                .center()
                .radius(999.0)
                .fill(fill)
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
                .fill(k.c.layer_01.alpha(0.68))
                .border(1.0, k.c.border_strong)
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
                        .font(TextStyle::new(14.0, 500.0).lh(18.0))
                        .color(k.c.text_base)
                        .a11y_hidden()
                }))
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
}

fn util_stack(
    key: &str,
    label: &str,
    symbol: Option<&'static Icon>,
    top_text: Option<String>,
    accent: bool,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let fg = if accent { k.c.text_accent } else { k.c.text_base };
    let top = if let Some(sym) = symbol {
        icon(sym, 22.0).icon_stroke_scale(PLAYER_STROKE).color(fg).a11y_hidden()
    } else {
        text(top_text.unwrap_or_default())
            .font(TextStyle::new(15.5, 500.0).lh(21.0))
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
                .role("button")
                .label(label)
                .cursor(Cursor::Pointer)
                .child(top)
                .child(
                    text(label.to_string())
                        .font(TextStyle::new(12.5, 450.0).lh(15.0))
                        .color(if accent { k.c.text_accent } else { k.c.text_muted })
                        .truncate()
                        .a11y_hidden(),
                )
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
}
