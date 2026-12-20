use hobel::{
    Align, AudioRouteKind, Cursor, El, ScrollSpec, Tx, col, el, icon, row, text, text_input,
};
use hobel_kit::{ControlSize, Kit, Slider, Switch};

use super::action;
use super::dialogs::menu_row;
use super::player_controls::{
    editor_focus, sleep_behavior_card, sleep_extend_card, timer_remaining_text,
};
use super::player_queue::render_chapters_queue;
use crate::State;
use crate::model::{Book, SleepTimer, fmt_hms, format_timer_minutes};
use crate::player::{MAX_RATE, MIN_RATE, RATES, normalize_rate};
use crate::state::ClipSyncBadge;
use crate::state::{ActiveDialog, PlayerPanel};
use crate::theme::{Leading, Reflow, body, cover_art, hairline, heading, numbers, ts};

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
            .h_full()
            .min_h(0.0)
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
            .child(
                col()
                    .key("sleep-scroll")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec::default())
                    .child(render_sleep_timer(s, book, k)),
            ),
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
        .child(numbers(crate::i18n::decimal(rate, 2), k.c.text_base, 17.0));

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
                    .value_text(super::player_controls::format_rate(rate))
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
            let label = crate::i18n::decimal(preset, 1);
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
                                            ts(15.0, if selected { 700.0 } else { 600.0 })
                                                .leading(18.0),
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
                        .font(ts(10.0, 700.0).leading(13.0).tracking(0.4))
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
    let finished = s.is_finished(&book.id);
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
        .child(super::dialogs::progress_actions(s, &id, k))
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
                s.close_player(tx);
                s.open_share_dialog(&id_share, tx);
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
        .h_full()
        .min_h(0.0)
        .px(20.0)
        .pt(8.0)
        .pb(24.0)
        .gap(14.0)
        .child(header)
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(menu),
        )
}

fn render_audio_output(s: &State, k: &Kit) -> El {
    let book = s.player.book().expect("active book");
    let header = panel_header(book, s, crate::t!("player.audio_output"), k);
    let selected = s.audio_routes.iter().position(|r| r.is_active);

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
                    .font(ts(15.0, 650.0).leading(20.0))
                    .color(k.c.text_base),
            )
            .child(body(crate::t!("player.no_extra_routes"), k))
    } else {
        col()
            .w_full()
            .gap(8.0)
            .children(s.audio_routes.iter().enumerate().map(|(i, dev)| {
                let id = dev.id.clone();
                let mut name = dev.name.clone();
                if s.audio_routes
                    .iter()
                    .any(|other| other.id != dev.id && other.name == dev.name)
                {
                    name.push_str(&format!(" ({})", i + 1));
                }
                let active = selected == Some(i);
                let mut label = name.clone();
                if dev.is_default {
                    label.push_str(" · ");
                    label.push_str(crate::t!("player.default_output"));
                }
                if active {
                    label.push_str(" · ");
                    label.push_str(crate::t!("player.active_output"));
                }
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
                            .label(crate::tf!("player.route_to", "name" => label))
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
                                text(label)
                                    .font(ts(15.0, 600.0).leading(20.0))
                                    .color(k.c.text_base)
                                    .grow(1.0)
                                    .reflow()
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
        .h_full()
        .min_h(0.0)
        .px(20.0)
        .pt(8.0)
        .pb(24.0)
        .gap(14.0)
        .child(header)
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(list),
        )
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

    let status = s.player.sleep_timer_remaining().map(|left| {
        let time = timer_remaining_text(left);
        let status_text = if s.player.is_fading() {
            crate::tf!("player.sleep_fading_in", "time" => time)
        } else {
            crate::tf!("player.sleep_stops_in", "time" => time)
        };
        text(status_text)
            .key("sleep-remaining")
            .font(ts(14.0, 650.0).leading(18.0))
            .font_features([(*b"tnum", 1)])
            .color(k.c.text_accent)
            .role("status")
    });

    let preset_chips = row()
        .w_full()
        .gap(8.0)
        .flex_wrap()
        .children(presets.into_iter().map(|timer| {
            let selected = active_timer == timer;
            let key_suffix = timer.key();
            let label = timer.label();
            k.focus_ring(
                k.interactive(
                    row()
                        .key(format!("timer-{key_suffix}"))
                        .min_h(44.0)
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
                                .font(ts(13.5, if selected { 700.0 } else { 500.0 }).leading(18.0))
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
    let custom_label = format_timer_minutes(custom_total.max(1));
    let hours = s.sleep_custom_hours;
    let custom_card = col()
        .w_full()
        .padding(12.0)
        .gap(10.0)
        .radius(14.0)
        .fill(k.c.layer_01)
        .child(
            text(crate::t!("player.sleep_custom_time"))
                .font(ts(13.0, 650.0).leading(17.0))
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
                    hours > 0,
                    hours < 23,
                    |s| s.sleep_custom_hours = s.sleep_custom_hours.saturating_sub(1),
                    |s| s.sleep_custom_hours = (s.sleep_custom_hours + 1).min(23),
                ))
                .child(stepper_box(
                    "sleep-minutes",
                    crate::t!("player.sleep_minutes_short"),
                    &format!("{:02}m", s.sleep_custom_minutes),
                    k,
                    true,
                    true,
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
                    let total = s.sleep_custom_hours * 60 + s.sleep_custom_minutes;
                    if total == 0 {
                        return;
                    }
                    s.player
                        .set_sleep_timer(SleepTimer::Minutes(total), tx.clock());
                    s.set_player_panel(PlayerPanel::Main, tx);
                    s.playback_changed(tx);
                },
            )
            .w_full()
            .disabled(!custom_valid),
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

    // Without chapters there is no chapter end to stop at; the book end has its own row.
    let mut chapter_section = col().w_full().padding(8.0).radius(14.0).fill(k.c.layer_01);
    let mut has_rows = false;
    if let Some(chapter) = book.chapters.get(cur_ch) {
        has_rows = true;
        chapter_section = chapter_section.child(option_row(
            "timer-End of chapter",
            &SleepTimer::END_OF_CHAPTER.label(),
            Some(fmt_hms((chapter.end - s.player.position()).max(0.0))),
            active_timer == SleepTimer::END_OF_CHAPTER,
            k,
            |s, tx| {
                s.player
                    .set_sleep_timer(SleepTimer::END_OF_CHAPTER, tx.clock());
                s.set_player_panel(PlayerPanel::Main, tx);
                s.playback_changed(tx);
            },
        ));
    }

    if ch_count > 1 && max_ch_ahead > 1 {
        let ch_timer = SleepTimer::EndOfChapters(clamped_ch);
        let ch_selected = active_timer == ch_timer && clamped_ch > 1;
        if has_rows {
            chapter_section = chapter_section.child(hairline(k));
        }
        has_rows = true;
        chapter_section = chapter_section.child(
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
                                        ts(14.0, if ch_selected { 650.0 } else { 500.0 })
                                            .leading(18.0),
                                    )
                                    .color(if ch_selected {
                                        k.c.text_accent
                                    } else {
                                        k.c.text_base
                                    })
                                    .wrap(),
                            )
                            .children(target_ch_hint.map(|hint| {
                                text(hint)
                                    .font(ts(12.0, 400.0).leading(16.0))
                                    .color(k.c.text_muted)
                                    .reflow()
                            })),
                    )
                    .child(compact_stepper(
                        "sleep-chapters",
                        crate::t!("player.sleep_chapters_ahead"),
                        &clamped_ch.to_string(),
                        false,
                        clamped_ch > 1,
                        clamped_ch < max_ch_ahead,
                        k,
                        move |s| {
                            s.sleep_custom_chapters =
                                s.sleep_custom_chapters.clamp(1, max_ch_ahead) - 1;
                            s.sleep_custom_chapters = s.sleep_custom_chapters.max(1);
                        },
                        move |s| {
                            s.sleep_custom_chapters =
                                (s.sleep_custom_chapters.clamp(1, max_ch_ahead) + 1)
                                    .min(max_ch_ahead);
                        },
                    ))
                    .child(
                        k.focus_ring(
                            k.interactive(
                                row()
                                    .key("timer-apply-chapters")
                                    .min_h(44.0)
                                    .min_w(44.0)
                                    .px(14.0)
                                    .center()
                                    .radius(999.0)
                                    .fill(k.c.bg_accent)
                                    .role("button")
                                    .label(crate::tf!(
                                        "player.sleep_set_custom",
                                        "label" => ch_timer.label()
                                    ))
                                    .cursor(Cursor::Pointer)
                                    .child(
                                        text(crate::t!("player.sleep_apply"))
                                            .font(ts(13.0, 650.0).leading(16.0))
                                            .color(k.c.text_contrast)
                                            .a11y_hidden(),
                                    )
                                    .on_press_tx(move |s: &mut State, tx| {
                                        s.sleep_custom_chapters = clamped_ch;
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

    if has_rows {
        chapter_section = chapter_section.child(hairline(k));
    }
    chapter_section = chapter_section.child(option_row(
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
        .children(status)
        .child(preset_chips)
        .children(
            s.player
                .near_sleep_expiry()
                .then(|| sleep_extend_card(s, k))
                .flatten(),
        )
        .child(custom_card)
        .child(chapter_section)
        .children(
            (!s.player.near_sleep_expiry())
                .then(|| sleep_extend_card(s, k))
                .flatten(),
        )
        .child(sleep_behavior_card(s, k))
}

#[allow(clippy::too_many_arguments)]
fn stepper_box(
    key: &str,
    label: &str,
    value: &str,
    k: &Kit,
    can_dec: bool,
    can_inc: bool,
    on_dec: impl Fn(&mut State) + 'static,
    on_inc: impl Fn(&mut State) + 'static,
) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(
            text(label.to_string())
                .font(ts(12.0, 500.0).leading(16.0))
                .color(k.c.text_muted),
        )
        .child(compact_stepper(
            key, label, value, true, can_dec, can_inc, k, on_dec, on_inc,
        ))
}

/// A decrease and increase pair around a value. Each button is a full 44-point target; one
/// at its bound is disabled instead of silently doing nothing.
#[allow(clippy::too_many_arguments)]
fn compact_stepper(
    key: &str,
    unit: &str,
    value: &str,
    full_width: bool,
    can_dec: bool,
    can_inc: bool,
    k: &Kit,
    on_dec: impl Fn(&mut State) + 'static,
    on_inc: impl Fn(&mut State) + 'static,
) -> El {
    let mut box_row = row()
        .min_h(44.0)
        .px(2.0)
        .gap(4.0)
        .center_y()
        .radius(10.0)
        .fill(k.c.layer_02);
    if full_width {
        box_row = box_row.w_full().justify_between();
    }
    let step = |suffix: &str, label: String, symbol: &'static hobel::Icon, enabled: bool| {
        row()
            .key(format!("{key}-{suffix}"))
            .size(44.0, 44.0)
            .center()
            .radius(8.0)
            .role("button")
            .label(label)
            .disabled(!enabled)
            .cursor(if enabled {
                Cursor::Pointer
            } else {
                Cursor::Default
            })
            .child(
                icon(symbol, 15.0)
                    .color(if enabled {
                        k.c.text_base
                    } else {
                        k.c.icon_faint
                    })
                    .a11y_hidden(),
            )
    };
    let dec = step(
        "dec",
        crate::tf!("player.sleep_decrease", "unit" => unit),
        &hobel_icons::MINUS,
        can_dec,
    );
    let inc = step(
        "inc",
        crate::tf!("player.sleep_increase", "unit" => unit),
        &hobel_icons::PLUS,
        can_inc,
    );
    box_row
        .child(if can_dec {
            k.focus_ring(k.interactive(dec.on_press(on_dec)), 2.0, -2.0)
        } else {
            dec
        })
        .child(
            numbers(value.to_string(), k.c.text_base, 14.0)
                .min_w(36.0)
                .align(hobel::Align::Center),
        )
        .child(if can_inc {
            k.focus_ring(k.interactive(inc.on_press(on_inc)), 2.0, -2.0)
        } else {
            inc
        })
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
                .font(ts(16.5, 700.0).leading(21.0))
                .color(k.c.text_base)
                .grow(1.0)
                .reflow(),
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
                        .on_press(|s: &mut State| s.toggle_new_clip_composer()),
                ),
                2.0,
                -2.0,
            ),
        );

    let title_input = text_input(&s.clip_title_input, ts(14.5, 450.0).leading(19.0))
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
    let title_input = editor_focus(title_input, s.clip_title_input.focused, k);

    let note_input = text_input(&s.clip_note_input, ts(14.0, 400.0).leading(19.0))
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
    let note_input = editor_focus(note_input, s.clip_note_input.focused, k);

    let save_id = id.clone();
    let has_server_target = !s.demo_mode && s.server_target_for_book(&book.id).is_some();
    let sync_enabled = s.bookmark_sync_enabled();
    let sync_card = has_server_target.then(|| {
        let sync_id = id.clone();
        let sync_desc = if sync_enabled {
            crate::t!("player.clips_sync_on_desc")
        } else {
            crate::t!("player.clips_sync_off_desc")
        };
        let pending_count = s.pending_bookmark_count_for_book(&book.id);
        let sync_busy = s.bookmark_sync_busy_for_book(&book.id);
        col()
            .key("clips-sync-card")
            .w_full()
            .padding(12.0)
            .gap(8.0)
            .radius(12.0)
            .fill(k.c.layer_01)
            .child(
                row()
                    .w_full()
                    .gap(12.0)
                    .center_y()
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .a11y_hidden()
                            .child(
                                text(crate::t!("player.clips_sync_toggle"))
                                    .font(k.ty.body_medium)
                                    .color(k.c.text_base),
                            )
                            .child(
                                text(sync_desc)
                                    .font(k.ty.small)
                                    .color(k.c.text_muted)
                                    .wrap(),
                            ),
                    )
                    .child(
                        Switch::new(sync_enabled)
                            .label(crate::t!("player.clips_sync_toggle"))
                            .hide_label()
                            .on_toggle_tx(|s: &mut State, tx| {
                                s.set_bookmark_sync(!s.bookmark_sync_enabled(), tx);
                            })
                            .build(k)
                            .description(sync_desc)
                            .min_h(44.0)
                            .key("clips-sync-toggle"),
                    ),
            )
            .children(sync_enabled.then(|| {
                let status_label = if sync_busy {
                    crate::t!("app.working").to_owned()
                } else if pending_count > 0 {
                    crate::tp!("player.clips_sync_pending", pending_count)
                } else {
                    crate::t!("player.clips_sync_now").to_owned()
                };
                row().w_full().center_y().gap(8.0).child(
                    k.focus_ring(
                        k.interactive(
                            row()
                                .key("clips-sync-now")
                                .min_h(44.0)
                                .px(12.0)
                                .gap(6.0)
                                .center_y()
                                .radius(10.0)
                                .fill(k.c.layer_02)
                                .role("button")
                                .label(&status_label)
                                .cursor(Cursor::Pointer)
                                .child(
                                    icon(&hobel_icons::REFRESH_CW, 14.0)
                                        .color(k.c.text_accent)
                                        .a11y_hidden(),
                                )
                                .child(
                                    text(status_label)
                                        .font(ts(13.0, 600.0).leading(17.0))
                                        .color(k.c.text_base)
                                        .a11y_hidden(),
                                )
                                .on_press_tx(move |s: &mut State, tx| {
                                    s.sync_bookmarks_for_book(&sync_id);
                                    s.toast(crate::t!("toast.clips_sync_started"), tx);
                                }),
                        ),
                        2.0,
                        -2.0,
                    ),
                )
            }))
    });
    let form = col()
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .radius(14.0)
        .fill(k.c.layer_01)
        .child(title_input)
        .child(note_input)
        .children((has_server_target && sync_enabled).then(|| {
            text(crate::t!("player.clips_sync_note_private_hint"))
                .font(ts(12.0, 450.0).leading(16.0))
                .color(k.c.text_muted)
                .wrap()
        }))
        .child(
            action(
                "save-bookmark",
                &if s.clip_editing.is_some() {
                    crate::t!("app.save").to_owned()
                } else {
                    crate::tf!("player.save_clip_at", "time" => fmt_hms(s.player.position()))
                },
                Some(&hobel_icons::BOOKMARK_PLUS),
                true,
                k,
                move |s, tx| s.save_clip_form(&save_id, tx),
            )
            .w_full(),
        );

    let mut marks: Vec<_> = s
        .bookmarks
        .iter()
        .filter(|m| s.library_id(&m.library_item_id) == s.library_id(&book.id))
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
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(
                col().w_full().gap(12.0).children(sync_card).child(
                    col()
                        .w_full()
                        .py(32.0)
                        .px(24.0)
                        .gap(8.0)
                        .items_center()
                        .child(
                            heading(crate::t!("player.no_clips_title"), 19.0, k)
                                .w_full()
                                .align(Align::Center),
                        )
                        .child(
                            text(crate::t!("player.no_clips_body"))
                                .w_full()
                                .align(Align::Center)
                                .font(ts(14.5, 450.0).leading(20.0))
                                .color(k.c.text_muted)
                                .wrap(),
                        ),
                ),
            )
    } else {
        let mut list = col().w_full().gap(10.0).children(sync_card);
        if s.clips_composer_open {
            list = list.child(form);
        }
        for mark in marks {
            let time = mark.time;
            let del_id = mark.id.clone();
            let edit_id = mark.id.clone();
            let clip_key = mark.id.clone();
            let badge = s.clip_sync_badge(&mark.id).map(|b| match b {
                ClipSyncBadge::Pending => crate::t!("player.clips_sync_badge_pending"),
                ClipSyncBadge::LocalOnly => crate::t!("player.clips_sync_badge_local"),
            });
            let mut a11y_desc = if mark.note.is_empty() {
                fmt_hms(time)
            } else {
                format!("{}, {}", fmt_hms(time), mark.note)
            };
            if let Some(badge_text) = badge {
                a11y_desc.push_str(&format!(", {badge_text}"));
            }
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
                                    .key(format!("bookmark-{clip_key}"))
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .min_h(44.0)
                                    .justify_center()
                                    .gap(3.0)
                                    .role("button")
                                    .label(crate::tf!("player.jump_to_clip", "title" => mark.title))
                                    .description(a11y_desc)
                                    .cursor(Cursor::Pointer)
                                    .child(
                                        row()
                                            .w_full()
                                            .center_y()
                                            .gap(8.0)
                                            .child(
                                                text(mark.title.clone())
                                                    .font(ts(15.0, 650.0).leading(19.0))
                                                    .color(k.c.text_base)
                                                    .grow(1.0)
                                                    .reflow()
                                                    .a11y_hidden(),
                                            )
                                            .child(
                                                numbers(fmt_hms(time), k.c.text_accent, 12.5)
                                                    .a11y_hidden(),
                                            ),
                                    )
                                    .children((!mark.note.is_empty()).then(|| {
                                        text(mark.note.clone())
                                            .font(ts(13.0, 400.0).leading(18.0))
                                            .color(k.c.text_muted)
                                            .wrap()
                                            .a11y_hidden()
                                    }))
                                    .children(badge.map(|badge_text| {
                                        text(badge_text)
                                            .font(ts(11.5, 500.0).leading(15.0))
                                            .color(k.c.text_accent)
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
                                    .key(format!("edit-clip-{edit_id}"))
                                    .size(44.0, 44.0)
                                    .center()
                                    .radius(999.0)
                                    .role("button")
                                    .label(
                                        crate::tf!("player.edit_clip_named", "title" => mark.title),
                                    )
                                    .cursor(Cursor::Pointer)
                                    .child(
                                        icon(&hobel_icons::PENCIL, 16.0)
                                            .color(k.c.icon_muted)
                                            .a11y_hidden(),
                                    )
                                    .on_press(move |s: &mut State| s.begin_edit_clip(&edit_id)),
                            ),
                            2.0,
                            -2.0,
                        ),
                    )
                    .child(
                        k.focus_ring(
                            k.interactive(
                                row()
                                    .key(format!("delete-clip-{del_id}"))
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
                                        s.delete_clip(&del_id, tx);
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
                                .font(ts(14.5, 650.0).leading(19.0))
                                .color(k.c.text_base)
                                .reflow(),
                        )
                        .child(
                            text(book.author.clone())
                                .font(ts(12.5, 450.0).leading(16.0))
                                .color(k.c.text_muted)
                                .reflow(),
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
                                        .font(ts(14.0, 650.0).leading(18.0))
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
                        .font(ts(15.0, if selected { 650.0 } else { 450.0 }).leading(20.0))
                        .color(if selected {
                            k.c.text_accent
                        } else {
                            k.c.text_base
                        })
                        .grow(1.0)
                        .reflow()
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
