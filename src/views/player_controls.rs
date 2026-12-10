use hobel::{icon, row, text, Cursor, El, Icon, TextStyle, Tx};
use hobel_kit::{ControlSize, Kit, Slider};

use crate::model::fmt_hms;
use crate::State;

pub(super) fn format_rate(rate: f32) -> String {
    let rounded = (rate * 100.0).round() as i32;
    if rounded % 100 == 0 {
        format!("{}.00×", rounded / 100)
    } else {
        format!("{:.2}×", rate)
    }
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
                .cursor(Cursor::Pointer)
                .child(
                    row()
                        .size(44.0, 44.0)
                        .center()
                        .a11y_hidden()
                        .child(icon(symbol, 38.0).color(k.c.text_base))
                        .child(
                            row()
                                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                                .center()
                                .pt(4.0)
                                .child(
                                    text(seconds.to_string())
                                        .font(TextStyle::new(10.5, 750.0).lh(11.0))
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
    let (min, max) = if chapter_relative
        && let Some((start, end)) = s.player.chapter_bounds()
    {
        (start, end)
    } else {
        (0.0, s.player.book().map_or(1.0, |book| book.duration.max(1.0)))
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
    if touch {
        slider.min_h(44.0)
    } else {
        slider
    }
}
