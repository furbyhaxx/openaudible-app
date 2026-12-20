use hobel::{
    col, el, icon, row, text, text_input, Align, AudioRouteKind, Cursor, El, ScrollSpec, TextStyle,
    Tx,
};
use hobel_kit::{ControlSize, Kit, Slider};

use super::action;
use super::dialogs::menu_row;
use super::player_queue::render_chapters_queue;
use crate::model::{fmt_hms, format_timer_minutes, Book, SleepTimer};
use crate::player::{normalize_rate, MAX_RATE, MIN_RATE, RATES};
use crate::state::{ActiveDialog, PlayerPanel};
use crate::theme::{body, cover_art, hairline, heading, numbers};
use crate::State;

pub fn render_fullscreen(s: &State, book: &Book, k: &Kit, top_inset: f32, bottom_inset: f32) -> El {
    match s.player_panel {
        PlayerPanel::Chapters | PlayerPanel::UpNext => {
            render_chapters_queue(s, book, k, top_inset, bottom_inset)
        }
        PlayerPanel::Bookmarks => render_clips_page(s, book, k, top_inset, bottom_inset),
        _ => el(),
    }
}

pub fn render_sheet(s: &State, book: &Book, k: &Kit, width: f32) -> El {
    match s.player_panel {
        PlayerPanel::Rate => render_speed_sheet(s, k, width),
        PlayerPanel::Sleep => col()
            .key("player-options")
            .w_full()
            .px(20.0)
            .pt(4.0)
            .pb(24.0)
            .gap(14.0)
            .child(panel_header(
                book,
                s,
                crate::t!("player.sleep_timer_title"),
                k,
            ))
            .child(render_sleep_timer(s, book, k)),
        PlayerPanel::Overflow => render_overflow(s, book, k),
        PlayerPanel::AudioOutput => render_audio_output(s, k),
        _ => el(),
    }
}

fn render_speed_sheet(s: &State, k: &Kit, width: f32) -> El {
    let blue = k.c.border_active;
    let rate = s.player.rate;
    let slider_w = (width - 88.0 - 24.0).max(160.0);

    let top = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(heading(crate::t!("player.playback_speed_title"), 20.0, k))
        .child(numbers(format!("{rate:.2}"), k.c.text_base, 17.0));

    let slider_row = row()
        .w_full()
        .center_y()
        .gap(12.0)
        .child(
            k.focus_ring(
                k.interactive(
                    row()
                        .key("rate-dec")
                        .size(44.0, 44.0)
                        .center()
                        .radius(999.0)
                        .border(1.25, k.c.border_strong)
                        .role("button")
                        .label(crate::t!("player.speed_slower"))
                        .cursor(Cursor::Pointer)
                        .child(
                            icon(&hobel_icons::MINUS, 18.0)
                                .color(k.c.text_base)
                                .a11y_hidden(),
                        )
                        .on_press_tx(|s: &mut State, tx| {
                            s.player.set_rate(s.player.rate - 0.05);
                            s.playback_changed(tx);
                        }),
                ),
                2.0,
                -2.0,
            ),
        )
        .child(
            col().grow(1.0).min_w(0.0).child(
                Slider::new("rate-slider", rate)
                    .range(MIN_RATE..=MAX_RATE)
                    .width(slider_w)
                    .step(0.05)
                    .control_size(ControlSize::Regular)
                    .label(crate::t!("player.playback_speed"))
                    .hide_label()
                    .value_text(format!("{rate:.2}×"))
                    .on_change_tx(|s: &mut State, value, done, tx| {
                        s.player.set_rate(normalize_rate(value));
                        if done {
                            s.playback_changed(tx);
                        }
                    })
                    .build(k)
                    .min_h(44.0),
            ),
        )
        .child(
            k.focus_ring(
                k.interactive(
                    row()
                        .key("rate-inc")
                        .size(44.0, 44.0)
                        .center()
                        .radius(999.0)
                        .border(1.25, k.c.border_strong)
                        .role("button")
                        .label(crate::t!("player.speed_faster"))
                        .cursor(Cursor::Pointer)
                        .child(
                            icon(&hobel_icons::PLUS, 18.0)
                                .color(k.c.text_base)
                                .a11y_hidden(),
                        )
                        .on_press_tx(|s: &mut State, tx| {
                            s.player.set_rate(s.player.rate + 0.05);
                            s.playback_changed(tx);
                        }),
                ),
                2.0,
                -2.0,
            ),
        );

    let presets = row()
        .w_full()
        .gap(8.0)
        .items_start()
        .children(RATES.into_iter().map(|preset| {
            let selected = (rate - preset).abs() < 0.025;
            let is_default = (preset - 1.0).abs() < 0.001;
            let label = format!("{preset:.1}");
            col()
                .grow(1.0)
                .min_w(0.0)
                .items_center()
                .gap(5.0)
                .child(
                    k.focus_ring(
                        k.interactive(
                            row()
                                .key(format!("rate-{preset}"))
                                .w_full()
                                .min_h(44.0)
                                .center()
                                .radius(10.0)
                                .fill(if selected {
                                    blue.alpha(0.14)
                                } else {
                                    k.c.layer_02
                                })
                                .border(
                                    if selected { 1.75 } else { 1.0 },
                                    if selected { blue } else { k.c.border_strong },
                                )
                                .role("button")
                                .label(format!("{label}×"))
                                .cursor(Cursor::Pointer)
                                .child(
                                    text(label)
                                        .font(
                                            TextStyle::new(
                                                15.0,
                                                if selected { 700.0 } else { 600.0 },
                                            )
                                            .lh(18.0),
                                        )
                                        .font_features([(*b"tnum", 1)])
                                        .color(k.c.text_base)
                                        .a11y_hidden(),
                                )
                                .on_press_tx(move |s: &mut State, tx| {
                                    s.player.set_rate(preset);
                                    s.playback_changed(tx);
                                }),
                        ),
                        2.0,
                        -2.0,
                    ),
                )
                .children(is_default.then(|| {
                    text(crate::t!("player.speed_standard"))
                        .font(TextStyle::new(10.0, 700.0).lh(13.0).tracking(0.4))
                        .color(k.c.text_base.alpha(0.88))
                }))
        }));

    col()
        .key("player-options")
        .w_full()
        .px(20.0)
        .pt(6.0)
        .pb(20.0)
        .gap(18.0)
        .child(top)
        .child(slider_row)
        .child(presets)
}

fn render_overflow(s: &State, book: &Book, k: &Kit) -> El {
    let id = book.id.clone();
    let finished = book.finished;
    let id_finish = id.clone();
    let id_list = id.clone();
    let id_detail = id.clone();
    let id_share = id.clone();

    let header = panel_header(book, s, crate::t!("player.more_options"), k);
    let sync_enabled = s.progress_sync_enabled();
    let menu = col()
        .w_full()
        .padding(8.0)
        .radius(16.0)
        .fill(k.c.layer_01)
        .child(menu_row(
            "ov-finish",
            if finished {
                crate::t!("dialog.mark_unfinished")
            } else {
                crate::t!("dialog.mark_finished")
            },
            &hobel_icons::CHECK_CIRCLE_2,
            k,
            move |s, tx| {
                s.mark_finished(vec![id_finish.clone()], !finished, tx);
                s.set_player_panel(PlayerPanel::Main, tx);
            },
        ))
        .child(hairline(k))
        .child(menu_row(
            "ov-list",
            crate::t!("library.add_to_list"),
            &hobel_icons::FOLDER_PLUS,
            k,
            move |s, tx| {
                s.close_player(tx);
                s.active_dialog = Some(ActiveDialog::AddToList(vec![id_list.clone()]));
            },
        ))
        .child(hairline(k))
        .child(menu_row(
            "ov-detail",
            crate::t!("player.go_to_details"),
            &hobel_icons::BOOK_OPEN,
            k,
            move |s, tx| {
                s.close_player(tx);
                s.open_book(id_detail.clone(), tx);
            },
        ))
        .child(hairline(k))
        .children(sync_enabled.then(|| {
            col()
                .w_full()
                .child(menu_row(
                    "ov-sync",
                    crate::t!("player.sync_now"),
                    &hobel_icons::REFRESH_CW,
                    k,
                    |s, tx| {
                        s.sync_now(tx);
                        s.set_player_panel(PlayerPanel::Main, tx);
                    },
                ))
                .child(hairline(k))
        }))
        .child(menu_row(
            "ov-share",
            crate::t!("player.share_book"),
            &hobel_icons::SHARE_2,
            k,
            move |s, tx| {
                s.share(&id_share, tx);
                s.set_player_panel(PlayerPanel::Main, tx);
            },
        ))
        .child(hairline(k))
        .child(menu_row(
            "ov-audio",
            crate::t!("player.audio_output_device"),
            &hobel_icons::SPEAKER,
            k,
            |s, tx| s.set_player_panel(PlayerPanel::AudioOutput, tx),
        ))
        .child(hairline(k))
        .child(menu_row(
            "ov-scrubber-mode",
            if s.full_book_scrubber {
                crate::t!("player.scrubber_chapter")
            } else {
                crate::t!("player.scrubber_full")
            },
            &hobel_icons::SLIDERS_HORIZONTAL,
            k,
            |s, tx| {
                s.full_book_scrubber = !s.full_book_scrubber;
                s.set_player_panel(PlayerPanel::Main, tx);
            },
        ));

    col()
        .key("player-options")
        .w_full()
        .px(20.0)
        .pt(8.0)
        .pb(24.0)
        .gap(14.0)
        .child(header)
        .child(menu)
}

fn render_audio_output(s: &State, k: &Kit) -> El {
    let book = s.player.book().expect("active book");
    let header = panel_header(book, s, crate::t!("player.audio_output"), k);

    let list = if s.audio_routes_loading {
        body(crate::t!("player.scanning_routes"), k)
    } else if s.audio_routes.is_empty() {
        col()
            .w_full()
            .padding(16.0)
            .gap(8.0)
            .radius(14.0)
            .fill(k.c.layer_01)
            .child(
                text(crate::t!("player.default_output"))
                    .font(TextStyle::new(15.0, 650.0).lh(20.0))
                    .color(k.c.text_base),
            )
            .child(body(crate::t!("player.no_extra_routes"), k))
    } else {
        col()
            .w_full()
            .gap(8.0)
            .children(s.audio_routes.iter().enumerate().map(|(i, dev)| {
                let id = dev.id.clone();
                let name = dev.name.clone();
                let active = dev.is_active || dev.is_default;
                let sym = match dev.kind {
                    AudioRouteKind::Bluetooth => &hobel_icons::BLUETOOTH,
                    AudioRouteKind::WiredHeadset | AudioRouteKind::Usb => &hobel_icons::HEADPHONES,
                    AudioRouteKind::Hdmi => &hobel_icons::MONITOR,
                    _ => &hobel_icons::SPEAKER,
                };
                k.focus_ring(
                    k.interactive(
                        row()
                            .key(format!("audio-route-{i}"))
                            .w_full()
                            .min_h(54.0)
                            .px(14.0)
                            .gap(12.0)
                            .center_y()
                            .radius(12.0)
                            .fill(k.c.layer_01)
                            .border(
                                1.0,
                                if active {
                                    k.c.bg_accent
                                } else {
                                    k.c.border_muted
                                },
                            )
                            .role("button")
                            .label(crate::tf!("player.route_to", "name" => dev.name))
                            .cursor(Cursor::Pointer)
                            .child(
                                icon(sym, 20.0)
                                    .color(if active {
                                        k.c.text_accent
                                    } else {
                                        k.c.text_base
                                    })
                                    .a11y_hidden(),
                            )
                            .child(
                                text(dev.name.clone())
                                    .font(TextStyle::new(15.0, 600.0).lh(20.0))
                                    .color(k.c.text_base)
                                    .grow(1.0)
                                    .truncate()
                                    .a11y_hidden(),
                            )
                            .children(active.then(|| {
                                icon(&hobel_icons::CHECK, 18.0)
                                    .color(k.c.text_accent)
                                    .a11y_hidden()
                            }))
                            .on_press_tx(move |s: &mut State, tx| {
                                s.select_audio_output(id.clone(), name.clone(), tx);
                            }),
                    ),
                    2.0,
                    -2.0,
                )
            }))
    };

    col()
        .key("player-options")
        .w_full()
        .px(20.0)
        .pt(8.0)
        .pb(24.0)
        .gap(14.0)
        .child(header)
        .child(list)
}

fn render_sleep_timer(s: &State, book: &Book, k: &Kit) -> El {
    let active_timer = s.player.sleep_timer();
    let presets = [
        SleepTimer::Off,
        SleepTimer::Minutes(5),
        SleepTimer::Minutes(15),
        SleepTimer::Minutes(30),
        SleepTimer::Minutes(45),
        SleepTimer::Minutes(60),
        SleepTimer::Minutes(90),
    ];

    let preset_chips = row()
        .w_full()
        .gap(8.0)
        .scroll_x()
        .children(presets.into_iter().map(|timer| {
            let selected = active_timer == timer;
            let key_suffix = timer.key();
            let label = timer.label();
            k.focus_ring(
                k.interactive(
                    row()
                        .key(format!("timer-{key_suffix}"))
                        .min_h(40.0)
                        .min_w(54.0)
                        .px(14.0)
                        .center()
                        .radius(999.0)
                        .fill(if selected {
                            k.c.bg_accent
                        } else {
                            k.c.layer_02
                        })
                        .border(
                            1.0,
                            if selected {
                                k.c.bg_accent
                            } else {
                                k.c.border_muted
                            },
                        )
                        .role("button")
                        .label(label.clone())
                        .cursor(Cursor::Pointer)
                        .child(
                            text(label)
                                .font(
                                    TextStyle::new(13.5, if selected { 700.0 } else { 500.0 })
                                        .lh(18.0),
                                )
                                .color(if selected {
                                    k.c.text_contrast
                                } else {
                                    k.c.text_base
                                })
                                .a11y_hidden(),
                        )
                        .on_press_tx(move |s: &mut State, tx| {
                            s.player.set_sleep_timer(timer, tx.clock());
                            s.set_player_panel(PlayerPanel::Main, tx);
                            s.playback_changed(tx);
                        }),
                ),
                2.0,
                -2.0,
            )
        }));

    let custom_total = s.sleep_custom_hours * 60 + s.sleep_custom_minutes;
    let custom_valid = custom_total > 0;
    let custom_label = if custom_valid {
        format_timer_minutes(custom_total)
    } else {
        format_timer_minutes(1)
    };
    let custom_card = col()
        .w_full()
        .padding(12.0)
        .gap(10.0)
        .radius(14.0)
        .fill(k.c.layer_01)
        .child(
            text(crate::t!("player.sleep_custom_time"))
                .font(TextStyle::new(13.0, 650.0).lh(17.0))
                .color(k.c.text_muted),
        )
        .child(
            row()
                .w_full()
                .gap(10.0)
                .child(stepper_box(
                    "sleep-hours",
                    crate::t!("player.sleep_hours_short"),
                    &format!("{}h", s.sleep_custom_hours),
                    k,
                    |s| s.sleep_custom_hours = s.sleep_custom_hours.saturating_sub(1),
                    |s| s.sleep_custom_hours = (s.sleep_custom_hours + 1).min(23),
                ))
                .child(stepper_box(
                    "sleep-minutes",
                    crate::t!("player.sleep_minutes_short"),
                    &format!("{:02}m", s.sleep_custom_minutes),
                    k,
                    |s| {
                        s.sleep_custom_minutes = if s.sleep_custom_minutes >= 5 {
                            s.sleep_custom_minutes - 5
                        } else if s.sleep_custom_minutes > 0 {
                            0
                        } else {
                            55
                        };
                    },
                    |s| {
                        s.sleep_custom_minutes = if s.sleep_custom_minutes + 5 <= 55 {
                            s.sleep_custom_minutes + 5
                        } else {
                            0
                        };
                    },
                )),
        )
        .child(
            action(
                "timer-apply-custom",
                &crate::tf!("player.sleep_set_custom", "label" => custom_label),
                Some(&hobel_icons::TIMER),
                true,
                k,
                move |s, tx| {
                    let total = (s.sleep_custom_hours * 60 + s.sleep_custom_minutes).max(1);
                    s.player
                        .set_sleep_timer(SleepTimer::Minutes(total), tx.clock());
                    s.set_player_panel(PlayerPanel::Main, tx);
                    s.playback_changed(tx);
                },
            )
            .w_full(),
        );

    let ch_count = book.chapters.len();
    let cur_ch = s.player.chapter_index().unwrap_or(0);
    let max_ch_ahead = ch_count.saturating_sub(cur_ch).max(1) as u32;
    let clamped_ch = s.sleep_custom_chapters.clamp(1, max_ch_ahead);
    let target_ch_idx =
        (cur_ch + clamped_ch.saturating_sub(1) as usize).min(ch_count.saturating_sub(1));
    let target_ch_hint = book.chapters.get(target_ch_idx).map(|ch| {
        let num = target_ch_idx + 1;
        format!(
            "{} · {}",
            crate::tf!("player.sleep_end_chapter_n", "number" => num),
            ch.title
        )
    });

    let mut chapter_section = col()
        .w_full()
        .padding(8.0)
        .radius(14.0)
        .fill(k.c.layer_01)
        .child(option_row(
            "timer-End of chapter",
            &SleepTimer::END_OF_CHAPTER.label(),
            book.chapters
                .get(cur_ch)
                .map(|ch| fmt_hms((ch.end - s.player.position()).max(0.0))),
            active_timer == SleepTimer::END_OF_CHAPTER,
            k,
            |s, tx| {
                s.player
                    .set_sleep_timer(SleepTimer::END_OF_CHAPTER, tx.clock());
                s.set_player_panel(PlayerPanel::Main, tx);
                s.playback_changed(tx);
            },
        ));

    if ch_count > 1 {
        let ch_timer = SleepTimer::EndOfChapters(clamped_ch);
        let ch_selected = active_timer == ch_timer && clamped_ch > 1;
        chapter_section = chapter_section.child(hairline(k)).child(
            col().w_full().px(12.0).py(10.0).gap(8.0).child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(
                                text(crate::t!("player.sleep_chapters_ahead"))
                                    .font(
                                        TextStyle::new(
                                            14.0,
                                            if ch_selected { 650.0 } else { 500.0 },
                                        )
                                        .lh(18.0),
                                    )
                                    .color(if ch_selected {
                                        k.c.text_accent
                                    } else {
                                        k.c.text_base
                                    })
                                    .truncate(),
                            )
                            .children(target_ch_hint.map(|hint| {
                                text(hint)
                                    .font(TextStyle::new(12.0, 400.0).lh(16.0))
                                    .color(k.c.text_muted)
                                    .truncate()
                            })),
                    )
                    .child(compact_stepper(
                        "sleep-chapters",
                        &clamped_ch.to_string(),
                        false,
                        k,
                        |s| {
                            s.sleep_custom_chapters =
                                s.sleep_custom_chapters.saturating_sub(1).max(1)
                        },
                        move |s| {
                            s.sleep_custom_chapters =
                                (s.sleep_custom_chapters + 1).min(max_ch_ahead);
                        },
                    ))
                    .child(
                        k.focus_ring(
                            k.interactive(
                                row()
                                    .key("timer-apply-chapters")
                                    .min_h(36.0)
                                    .px(12.0)
                                    .center()
                                    .radius(999.0)
                                    .fill(k.c.bg_accent)
                                    .role("button")
                                    .label(ch_timer.label())
                                    .cursor(Cursor::Pointer)
                                    .child(
                                        text(crate::t!("app.done"))
                                            .font(TextStyle::new(13.0, 650.0).lh(16.0))
                                            .color(k.c.text_contrast)
                                            .a11y_hidden(),
                                    )
                                    .on_press_tx(move |s: &mut State, tx| {
                                        s.player.set_sleep_timer(
                                            SleepTimer::EndOfChapters(clamped_ch),
                                            tx.clock(),
                                        );
                                        s.set_player_panel(PlayerPanel::Main, tx);
                                        s.playback_changed(tx);
                                    }),
                            ),
                            2.0,
                            -2.0,
                        ),
                    ),
            ),
        );
    }

    chapter_section = chapter_section.child(hairline(k)).child(option_row(
        "timer-End of book",
        &SleepTimer::EndOfBook.label(),
        Some(fmt_hms((book.duration - s.player.position()).max(0.0))),
        active_timer == SleepTimer::EndOfBook,
        k,
        |s, tx| {
            s.player.set_sleep_timer(SleepTimer::EndOfBook, tx.clock());
            s.set_player_panel(PlayerPanel::Main, tx);
            s.playback_changed(tx);
        },
    ));

    col()
        .w_full()
        .gap(12.0)
        .child(preset_chips)
        .child(custom_card)
        .child(chapter_section)
}

fn stepper_box(
    key: &str,
    label: &str,
    value: &str,
    k: &Kit,
    on_dec: impl Fn(&mut State) + 'static,
    on_inc: impl Fn(&mut State) + 'static,
) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(
            text(label.to_string())
                .font(TextStyle::new(12.0, 500.0).lh(16.0))
                .color(k.c.text_muted),
        )
        .child(compact_stepper(key, value, true, k, on_dec, on_inc))
}

fn compact_stepper(
    key: &str,
    value: &str,
    full_width: bool,
    k: &Kit,
    on_dec: impl Fn(&mut State) + 'static,
    on_inc: impl Fn(&mut State) + 'static,
) -> El {
    let mut box_row = row()
        .h(38.0)
        .px(4.0)
        .gap(6.0)
        .center_y()
        .radius(10.0)
        .fill(k.c.layer_02);
    if full_width {
        box_row = box_row.w_full().justify_between();
    }
    box_row
        .child(
            k.focus_ring(
                k.interactive(
                    row()
                        .key(format!("{key}-dec"))
                        .size(32.0, 32.0)
                        .center()
                        .radius(8.0)
                        .role("button")
                        .label(format!("Decrease {key}"))
                        .cursor(Cursor::Pointer)
                        .child(
                            icon(&hobel_icons::MINUS, 15.0)
                                .color(k.c.text_base)
                                .a11y_hidden(),
                        )
                        .on_press(on_dec),
                ),
                2.0,
                -2.0,
            ),
        )
        .child(
            numbers(value.to_string(), k.c.text_base, 14.0)
                .min_w(36.0)
                .align(hobel::Align::Center),
        )
        .child(
            k.focus_ring(
                k.interactive(
                    row()
                        .key(format!("{key}-inc"))
                        .size(32.0, 32.0)
                        .center()
                        .radius(8.0)
                        .role("button")
                        .label(format!("Increase {key}"))
                        .cursor(Cursor::Pointer)
                        .child(
                            icon(&hobel_icons::PLUS, 15.0)
                                .color(k.c.text_base)
                                .a11y_hidden(),
                        )
                        .on_press(on_inc),
                ),
                2.0,
                -2.0,
            ),
        )
}

fn render_clips_page(s: &State, book: &Book, k: &Kit, top_inset: f32, bottom_inset: f32) -> El {
    let id = book.id.clone();

    let header = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(
            k.focus_ring(
                k.interactive(
                    row()
                        .key("panel-done")
                        .size(44.0, 44.0)
                        .center()
                        .radius(999.0)
                        .role("button")
                        .label(crate::t!("app.close"))
                        .cursor(Cursor::Pointer)
                        .child(
                            icon(&hobel_icons::X, 22.0)
                                .color(k.c.text_base)
                                .a11y_hidden(),
                        )
                        .on_press_tx(|s: &mut State, tx| {
                            s.clips_composer_open = false;
                            s.set_player_panel(PlayerPanel::Main, tx);
                        }),
                ),
                2.0,
                -2.0,
            ),
        )
        .child(
            text(book.title.clone())
                .font(TextStyle::new(16.5, 700.0).lh(21.0))
                .color(k.c.text_base)
                .grow(1.0)
                .truncate(),
        )
        .child(
            k.focus_ring(
                k.interactive(
                    row()
                        .key("clips-sort")
                        .size(44.0, 44.0)
                        .center()
                        .radius(999.0)
                        .role("button")
                        .label(crate::t!("player.sort_clips"))
                        .cursor(Cursor::Pointer)
                        .child(
                            icon(&hobel_icons::ARROW_UP_DOWN, 20.0)
                                .color(k.c.text_base)
                                .a11y_hidden(),
                        )
                        .on_press(|s: &mut State| {
                            s.clips_sort_newest = !s.clips_sort_newest;
                        }),
                ),
                2.0,
                -2.0,
            ),
        )
        .child(
            k.focus_ring(
                k.interactive(
                    row()
                        .key("clips-compose-toggle")
                        .size(44.0, 44.0)
                        .center()
                        .radius(999.0)
                        .role("button")
                        .label(crate::t!("player.add_clip"))
                        .cursor(Cursor::Pointer)
                        .child(
                            icon(&hobel_icons::PENCIL, 20.0)
                                .color(if s.clips_composer_open {
                                    k.c.text_accent
                                } else {
                                    k.c.text_base
                                })
                                .a11y_hidden(),
                        )
                        .on_press(|s: &mut State| {
                            s.clips_composer_open = !s.clips_composer_open;
                        }),
                ),
                2.0,
                -2.0,
            ),
        );

    let title_input = text_input(&s.clip_title_input, TextStyle::new(14.5, 450.0).lh(19.0))
        .key("clip-title-input")
        .single_line()
        .w_full()
        .min_h(44.0)
        .px(12.0)
        .py(10.0)
        .radius(10.0)
        .fill(k.c.layer_02)
        .color(k.c.text_base)
        .placeholder(crate::t!("player.clip_title_placeholder"), k.c.text_faint)
        .caret(k.c.text_accent, k.selection())
        .label(crate::t!("player.clip_title_label"))
        .on_edit(|s: &mut State| &mut s.clip_title_input);

    let note_input = text_input(&s.clip_note_input, TextStyle::new(14.0, 400.0).lh(19.0))
        .key("clip-note-input")
        .single_line()
        .w_full()
        .min_h(44.0)
        .px(12.0)
        .py(10.0)
        .radius(10.0)
        .fill(k.c.layer_02)
        .color(k.c.text_base)
        .placeholder(crate::t!("player.clip_note_placeholder"), k.c.text_faint)
        .caret(k.c.text_accent, k.selection())
        .label(crate::t!("player.clip_note_label"))
        .on_edit(|s: &mut State| &mut s.clip_note_input);

    let save_id = id.clone();
    let form = col()
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .radius(14.0)
        .fill(k.c.layer_01)
        .child(title_input)
        .child(note_input)
        .child(
            action(
                "save-bookmark",
                &crate::tf!("player.save_clip_at", "time" => fmt_hms(s.player.position())),
                Some(&hobel_icons::BOOKMARK_PLUS),
                true,
                k,
                move |s, tx| {
                    let title = s.clip_title_input.text.clone();
                    let note = s.clip_note_input.text.clone();
                    s.add_clip(&save_id, Some(title), note, tx);
                    s.clips_composer_open = false;
                },
            )
            .w_full(),
        );

    let mut marks: Vec<_> = s
        .bookmarks
        .iter()
        .filter(|m| m.library_item_id == book.id)
        .collect();
    if s.clips_sort_newest {
        marks.sort_by(|a, b| b.time.total_cmp(&a.time));
    } else {
        marks.sort_by(|a, b| a.time.total_cmp(&b.time));
    }

    let body_el = if marks.is_empty() && !s.clips_composer_open {
        col()
            .w_full()
            .grow(1.0)
            .center()
            .px(24.0)
            .gap(8.0)
            .child(
                heading(crate::t!("player.no_clips_title"), 19.0, k)
                    .w_full()
                    .align(Align::Center),
            )
            .child(
                text(crate::t!("player.no_clips_body"))
                    .w_full()
                    .align(Align::Center)
                    .font(TextStyle::new(14.5, 450.0).lh(20.0))
                    .color(k.c.text_muted)
                    .wrap(),
            )
    } else {
        let mut list = col().w_full().gap(10.0);
        if s.clips_composer_open {
            list = list.child(form);
        }
        for (i, mark) in marks.into_iter().enumerate() {
            let time = mark.time;
            let del_id = book.id.clone();
            list = list.child(
                row()
                    .w_full()
                    .padding(12.0)
                    .gap(10.0)
                    .center_y()
                    .radius(12.0)
                    .fill(k.c.layer_01)
                    .child(
                        k.focus_ring(
                            k.interactive(
                                col()
                                    .key(format!("bookmark-{i}"))
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .min_h(44.0)
                                    .justify_center()
                                    .gap(3.0)
                                    .role("button")
                                    .label(crate::tf!("player.jump_to_clip", "title" => mark.title))
                                    .cursor(Cursor::Pointer)
                                    .child(
                                        row()
                                            .w_full()
                                            .center_y()
                                            .gap(8.0)
                                            .child(
                                                text(mark.title.clone())
                                                    .font(TextStyle::new(15.0, 650.0).lh(19.0))
                                                    .color(k.c.text_base)
                                                    .grow(1.0)
                                                    .truncate()
                                                    .a11y_hidden(),
                                            )
                                            .child(
                                                numbers(fmt_hms(time), k.c.text_accent, 12.5)
                                                    .a11y_hidden(),
                                            ),
                                    )
                                    .children((!mark.note.is_empty()).then(|| {
                                        text(mark.note.clone())
                                            .font(TextStyle::new(13.0, 400.0).lh(18.0))
                                            .color(k.c.text_muted)
                                            .wrap()
                                            .a11y_hidden()
                                    }))
                                    .on_press_tx(move |s: &mut State, tx| {
                                        s.player.seek(time);
                                        s.playback_changed(tx);
                                        s.set_player_panel(PlayerPanel::Main, tx);
                                    }),
                            ),
                            2.0,
                            -2.0,
                        ),
                    )
                    .child(
                        k.focus_ring(
                            k.interactive(
                                row()
                                    .key(format!("delete-clip-{i}"))
                                    .size(44.0, 44.0)
                                    .center()
                                    .radius(999.0)
                                    .role("button")
                                    .label(crate::t!("player.delete_clip"))
                                    .cursor(Cursor::Pointer)
                                    .child(
                                        icon(&hobel_icons::TRASH_2, 16.0)
                                            .color(k.c.icon_muted)
                                            .a11y_hidden(),
                                    )
                                    .on_press_tx(move |s: &mut State, tx| {
                                        s.delete_clip(&del_id, time, tx);
                                    }),
                            ),
                            2.0,
                            -2.0,
                        ),
                    ),
            );
        }
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(list)
    };

    col()
        .key("player-options")
        .w_full()
        .h_full()
        .min_h(0.0)
        .px(16.0)
        .pt(top_inset + 8.0)
        .pb(bottom_inset + 24.0)
        .gap(14.0)
        .child(header)
        .child(body_el)
}

fn panel_header(book: &Book, s: &State, title: &str, k: &Kit) -> El {
    col()
        .w_full()
        .gap(12.0)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(12.0)
                .child(cover_art(book, s.cover(&book.id), 44.0, k))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(book.title.clone())
                                .font(TextStyle::new(14.5, 650.0).lh(19.0))
                                .color(k.c.text_base)
                                .truncate(),
                        )
                        .child(
                            text(book.author.clone())
                                .font(TextStyle::new(12.5, 450.0).lh(16.0))
                                .color(k.c.text_muted)
                                .truncate(),
                        ),
                )
                .child(
                    k.focus_ring(
                        k.interactive(
                            row()
                                .key("panel-done")
                                .min_h(44.0)
                                .min_w(44.0)
                                .px(14.0)
                                .center()
                                .radius(999.0)
                                .fill(k.c.layer_02)
                                .role("button")
                                .label(crate::t!("app.done"))
                                .cursor(Cursor::Pointer)
                                .child(
                                    text(crate::t!("app.done"))
                                        .font(TextStyle::new(14.0, 650.0).lh(18.0))
                                        .color(k.c.text_base)
                                        .a11y_hidden(),
                                )
                                .on_press_tx(|s: &mut State, tx| {
                                    s.set_player_panel(PlayerPanel::Main, tx);
                                }),
                        ),
                        2.0,
                        -2.0,
                    ),
                ),
        )
        .child(heading(title, 21.0, k))
}

fn option_row(
    key: &str,
    label: &str,
    trailing: Option<String>,
    selected: bool,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .w_full()
                .min_h(50.0)
                .px(12.0)
                .gap(12.0)
                .center_y()
                .radius(10.0)
                .role("button")
                .label(label)
                .cursor(Cursor::Pointer)
                .child(
                    text(label.to_string())
                        .font(TextStyle::new(15.0, if selected { 650.0 } else { 450.0 }).lh(20.0))
                        .color(if selected {
                            k.c.text_accent
                        } else {
                            k.c.text_base
                        })
                        .grow(1.0)
                        .truncate()
                        .a11y_hidden(),
                )
                .children(trailing.map(|t| numbers(t, k.c.text_muted, 12.0).a11y_hidden()))
                .children(selected.then(|| {
                    icon(&hobel_icons::CHECK, 18.0)
                        .color(k.c.text_accent)
                        .a11y_hidden()
                }))
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
}
