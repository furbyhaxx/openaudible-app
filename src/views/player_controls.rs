use crate::theme::{Leading, ts};
use hobel::{Color, Cursor, El, Icon, Tx, icon, row, text};
use hobel_kit::{ControlSize, Kit, Slider};

use crate::State;
use crate::model::{Book, fmt_hms, format_timer_short};

/// Player icons draw their strokes at this share of Lucide's 2 px, closer to Audible's
/// light line weight.
pub(super) const PLAYER_STROKE: f32 = 0.75;

pub(super) fn format_rate(rate: f32) -> String {
    let rounded = (rate * 100.0).round() as i32;
    if rounded % 100 == 0 {
        format!("{}.00×", rounded / 100)
    } else {
        format!("{:.2}×", rate)
    }
}

/// Whole minutes left on a sleep timer, never below one, in the compact chip form.
pub(super) fn timer_remaining_text(seconds: f64) -> String {
    format_timer_short(((seconds.max(0.0) / 60.0).ceil() as u32).max(1))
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
        k.focus_ring(k.interactive(button.on_press_tx(f)), 2.0, -2.0)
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
