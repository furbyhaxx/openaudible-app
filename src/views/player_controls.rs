use crate::theme::{Leading, Reflow, glass, ts};
use hobel::{Color, Cursor, El, Icon, Tx, col, icon, row, text};
use hobel_kit::{ControlSize, Kit, Slider, Switch};

use crate::State;
use crate::model::{Book, SleepTimer, fmt_hms, format_timer_short};
use crate::player::{MotionCapability, SLEEP_EXTEND_OPTIONS};

/// Player icons draw their strokes at this share of Lucide's 2 px, closer to Audible's
/// light line weight.
pub(super) const PLAYER_STROKE: f32 = 0.75;

pub(super) fn format_rate(rate: f32) -> String {
    format!("{}×", crate::i18n::decimal(rate, 2))
}

/// Whole minutes left on a sleep timer, never below one, in the compact chip form.
pub(super) fn timer_remaining_text(seconds: f64) -> String {
    if seconds < 59.5 {
        let secs = (seconds.max(0.0).ceil() as u32).max(1);
        crate::tf!("player.sleep_seconds_short", "seconds" => secs)
    } else {
        format_timer_short(((seconds.max(0.0) / 60.0).ceil() as u32).max(1))
    }
}

/// The chapter the player is in, unless it is untitled or only repeats the book title.
pub(super) fn chapter_name(s: &State, book: &Book) -> Option<String> {
    let title = s
        .player
        .chapter_index()
        .map(|i| book.chapters[i].title.trim())?;
    (!title.is_empty() && title != book.title.trim()).then(|| title.to_owned())
}

/// Keyboard focus outline for a text editor, drawn like the search and onboarding fields.
pub(super) fn editor_focus(editor: El, focused: bool, k: &Kit) -> El {
    if focused {
        editor.outline(1.5, 0.0, k.c.border_focus)
    } else {
        editor
    }
}

/// Previous or next chapter. An unavailable step is disabled and out of the focus order
/// instead of silently doing nothing.
pub(super) fn chapter_step_button(
    key: &str,
    label: &str,
    symbol: &'static Icon,
    enabled: bool,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let button = row()
        .key(key)
        .size(44.0, 44.0)
        .center()
        .radius(999.0)
        .role("button")
        .label(label)
        .disabled(!enabled)
        .cursor(if enabled {
            Cursor::Pointer
        } else {
            Cursor::Default
        })
        .child(
            icon(symbol, 26.0)
                .icon_stroke_scale(PLAYER_STROKE)
                .color(if enabled {
                    k.c.text_base
                } else {
                    k.c.icon_faint
                })
                .a11y_hidden(),
        );
    if enabled {
        k.focus_ring(
            k.interactive(button.focusable(true).on_press_tx(f)),
            2.0,
            -2.0,
        )
    } else {
        button
    }
}

/// A clock reading with an accessible name for what it measures.
pub(super) fn time_reading(value: String, label: &str, color: Color, size: f32) -> El {
    text(value)
        .font(ts(size, 500.0).leading(size + 4.0))
        .font_features([(*b"tnum", 1)])
        .color(color)
        .label(label)
}

pub(super) fn skip_ring_button(
    key: &str,
    label: &str,
    symbol: &'static Icon,
    seconds: u32,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .size(54.0, 54.0)
                .center()
                .radius(999.0)
                .focusable(true)
                .role("button")
                .label(label)
                .a11y_value(crate::tp!("count.seconds", seconds as usize))
                .cursor(Cursor::Pointer)
                .child(
                    row()
                        .size(44.0, 44.0)
                        .center()
                        .a11y_hidden()
                        .child(
                            icon(symbol, 40.0)
                                .icon_stroke_scale(PLAYER_STROKE)
                                .color(k.c.text_base),
                        )
                        .child(
                            row()
                                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                                .center()
                                .child(
                                    text(seconds.to_string())
                                        .font(ts(12.5, 600.0).leading(14.0))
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

pub(super) fn scrubber(
    s: &State,
    k: &Kit,
    key: &str,
    width: f32,
    touch: bool,
    chapter_relative: bool,
) -> El {
    let position = s.player.position();
    let (min, max) = if chapter_relative && let Some((start, end)) = s.player.chapter_bounds() {
        (start, end)
    } else {
        (
            0.0,
            s.player.book().map_or(1.0, |book| book.duration.max(1.0)),
        )
    };
    let clamped = position.clamp(min, max);
    let slider = Slider::new(key, clamped as f32)
        .range(min as f32..=max as f32)
        .width(width)
        .control_size(ControlSize::Regular)
        .step(1.0)
        .label(crate::t!("player.playback_position"))
        .hide_label()
        .value_text(fmt_hms(clamped - min))
        .on_change_tx(|s: &mut State, value, done, tx| {
            if done {
                s.player.seek(f64::from(value));
                s.playback_changed(tx);
            } else {
                tx.live_only();
            }
        })
        .build(k);
    if touch { slider.min_h(44.0) } else { slider }
}

/// File/track navigation strip shown when the active audiobook has multiple physical audio files,
/// keeping file jumps distinct from chapter skips.
pub(super) fn track_jump_strip(s: &State, k: &Kit) -> Option<El> {
    let total = s.player.track_count();
    if total <= 1 {
        return None;
    }
    let current = s.player.track_index().map_or(1, |i| i + 1);
    let prev = chapter_step_button(
        "now-prev-track",
        crate::t!("player.prev_track"),
        &hobel_icons::CHEVRONS_LEFT,
        s.player.can_prev_track(),
        k,
        |s, tx| {
            s.player.prev_track();
            s.playback_changed(tx);
        },
    );
    let next = chapter_step_button(
        "now-next-track",
        crate::t!("player.next_track"),
        &hobel_icons::CHEVRONS_RIGHT,
        s.player.can_next_track(),
        k,
        |s, tx| {
            s.player.next_track();
            s.playback_changed(tx);
        },
    );
    Some(
        row()
            .key("now-track-jumps")
            .w_full()
            .max_w(356.0)
            .self_center()
            .center_y()
            .justify_between()
            .gap(8.0)
            .child(prev)
            .child(
                text(crate::tf!("player.track_of", "current" => current, "total" => total))
                    .key("now-track-label")
                    .font(ts(12.5, 600.0).leading(16.0))
                    .font_features([(*b"tnum", 1)])
                    .color(k.c.text_muted)
                    .reflow(),
            )
            .child(next),
    )
}

/// Inline near-expiry sleep timer extend strip shown on Now Playing when the active timer is
/// within its final minute or fading out.
pub(super) fn sleep_extend_strip(s: &State, k: &Kit) -> Option<El> {
    if !s.player.near_sleep_expiry() {
        return None;
    }
    let left = s.player.sleep_timer_remaining()?;
    let time = timer_remaining_text(left);
    let status = if s.player.is_fading() {
        crate::tf!("player.sleep_fading_in", "time" => time)
    } else {
        crate::tf!("player.sleep_stops_in", "time" => time)
    };
    let mut strip = row()
        .key("now-sleep-extend-bar")
        .w_full()
        .max_w(360.0)
        .self_center()
        .px(12.0)
        .py(6.0)
        .gap(8.0)
        .center_y()
        .radius(14.0)
        .fill(glass(k.c.layer_01.alpha(0.84), k.c.layer_01))
        .border(1.0, k.c.border_strong)
        .child(
            text(status)
                .key("now-sleep-extend-status")
                .font(ts(13.0, 650.0).leading(17.0))
                .font_features([(*b"tnum", 1)])
                .color(k.c.text_accent)
                .grow(1.0)
                .min_w(0.0)
                .reflow()
                .role("status"),
        );
    for mins in SLEEP_EXTEND_OPTIONS {
        strip = strip.child(extend_pill(
            &format!("now-extend-{mins}"),
            &crate::tf!("player.sleep_extend_minutes", "minutes" => mins),
            &crate::tf!("player.sleep_extend_minutes_label", "minutes" => mins),
            k,
            move |s, tx| s.extend_sleep_timer(mins, tx),
        ));
    }
    Some(strip)
}

/// Active timer extension card shown in the Sleep Timer sheet whenever any timer is running.
pub(super) fn sleep_extend_card(s: &State, k: &Kit) -> Option<El> {
    let active = s.player.sleep_timer();
    if active == SleepTimer::Off {
        return None;
    }
    let mut buttons = row().w_full().gap(8.0).flex_wrap();
    for mins in SLEEP_EXTEND_OPTIONS {
        buttons = buttons.child(extend_pill(
            &format!("timer-extend-{mins}"),
            &crate::tf!("player.sleep_extend_minutes", "minutes" => mins),
            &crate::tf!("player.sleep_extend_minutes_label", "minutes" => mins),
            k,
            move |s, tx| s.extend_sleep_timer(mins, tx),
        ));
    }
    if matches!(active, SleepTimer::EndOfChapters(_)) && s.player.can_extend_sleep_chapter() {
        let label = crate::t!("player.sleep_extend_chapter");
        buttons = buttons.child(extend_pill(
            "timer-extend-chapter",
            label,
            label,
            k,
            |s, tx| s.extend_sleep_chapter(tx),
        ));
    }
    let card = col()
        .key("sleep-extend-card")
        .w_full()
        .padding(12.0)
        .gap(10.0)
        .radius(14.0)
        .fill(k.c.layer_01)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(
                    text(crate::t!("player.sleep_extend_section"))
                        .font(ts(13.0, 650.0).leading(17.0))
                        .color(k.c.text_muted),
                )
                .children(s.player.is_fading().then(|| {
                    text(crate::t!("player.sleep_fading"))
                        .key("sleep-fading-badge")
                        .font(ts(12.0, 700.0).leading(16.0))
                        .color(k.c.text_accent)
                })),
        )
        .child(buttons);
    Some(card)
}

/// Sleep timer fade-out and motion/shake-reset preferences card.
pub(super) fn sleep_behavior_card(s: &State, k: &Kit) -> El {
    let settings = s.player.sleep_settings();
    let cap = s.player.motion_capability();
    let motion_row = match cap {
        MotionCapability::Available | MotionCapability::PermissionRequired => {
            let desc = if cap == MotionCapability::PermissionRequired
                && !s.player.motion_access_enabled()
            {
                crate::t!("player.sleep_shake_permission")
            } else {
                crate::t!("player.sleep_shake_reset_desc")
            };
            let checked = settings.shake_to_reset && s.player.motion_access_enabled();
            sleep_switch_row(
                "sleep-shake-toggle",
                crate::t!("player.sleep_shake_reset"),
                desc,
                checked,
                true,
                k,
                move |s, tx| s.set_sleep_shake_reset(!checked, tx),
            )
        }
        MotionCapability::Denied => sleep_switch_row(
            "sleep-shake-toggle",
            crate::t!("player.sleep_shake_reset"),
            crate::t!("player.sleep_shake_denied"),
            false,
            false,
            k,
            |_, _| {},
        ),
        MotionCapability::Unsupported => sleep_switch_row(
            "sleep-shake-toggle",
            crate::t!("player.sleep_shake_reset"),
            crate::t!("player.sleep_shake_unavailable"),
            false,
            false,
            k,
            |_, _| {},
        ),
    };

    col()
        .key("sleep-behavior-card")
        .w_full()
        .padding(12.0)
        .gap(10.0)
        .radius(14.0)
        .fill(k.c.layer_01)
        .child(
            text(crate::t!("player.sleep_behavior"))
                .font(ts(13.0, 650.0).leading(17.0))
                .color(k.c.text_muted),
        )
        .child(sleep_switch_row(
            "sleep-fade-toggle",
            crate::t!("player.sleep_fade_out"),
            crate::t!("player.sleep_fade_out_desc"),
            settings.fade_out,
            true,
            k,
            move |s, tx| s.set_sleep_fade_out(!settings.fade_out, tx),
        ))
        .child(motion_row)
}

fn extend_pill(
    key: &str,
    text_label: &str,
    a11y_label: &str,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .min_h(44.0)
                .min_w(44.0)
                .px(12.0)
                .center()
                .radius(999.0)
                .fill(k.c.layer_02)
                .border(1.0, k.c.border_strong)
                .focusable(true)
                .role("button")
                .label(a11y_label)
                .cursor(Cursor::Pointer)
                .child(
                    text(text_label.to_string())
                        .font(ts(13.5, 650.0).leading(18.0))
                        .font_features([(*b"tnum", 1)])
                        .color(k.c.text_base)
                        .a11y_hidden(),
                )
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
}

fn sleep_switch_row(
    key: &str,
    label: &str,
    description: &str,
    checked: bool,
    enabled: bool,
    k: &Kit,
    toggle: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let mut switch = Switch::new(checked).label(label).hide_label();
    if enabled {
        switch = switch.on_toggle_tx(toggle);
    } else {
        switch = switch.disabled(true);
    }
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
                    text(label.to_string())
                        .font(k.ty.body_medium)
                        .color(if enabled {
                            k.c.text_base
                        } else {
                            k.c.text_muted
                        }),
                )
                .child(
                    text(description.to_string())
                        .font(k.ty.small)
                        .color(k.c.text_muted)
                        .wrap(),
                ),
        )
        .child(
            switch
                .build(k)
                .description(description)
                .min_h(44.0)
                .key(key),
        )
}
