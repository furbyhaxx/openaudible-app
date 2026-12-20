use hobel::{Align, Autofill, Cursor, El, Icon, InputMode, TextEdit, Tx, col, icon, row, text};
use hobel_kit::{Button, ButtonVariant, Kit, Spinner};

use crate::State;
use crate::sources::LibrarySource;
use crate::theme::{Leading, Reflow, body, heading, ts};

pub(super) fn hero_header(title: &str, subtitle: &str, k: &Kit, compact: bool) -> El {
    let emblem = row()
        .size(56.0, 56.0)
        .center()
        .radius(16.0)
        .continuous_corners()
        .fill(k.c.bg_accent.alpha(if k.dark { 0.18 } else { 0.14 }))
        .a11y_hidden()
        .child(icon(&hobel_icons::HEADPHONES, 28.0).color(k.c.text_accent));

    col()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(emblem)
        .child(
            heading(title, if compact { 26.0 } else { 30.0 }, k)
                .w_full()
                .align(Align::Center),
        )
        .child(body(subtitle, k).w_full().align(Align::Center))
}

pub(super) fn step_header(
    symbol: &'static Icon,
    title: &str,
    subtitle: &str,
    k: &Kit,
    compact: bool,
) -> El {
    row()
        .w_full()
        .center_y()
        .gap(12.0)
        .child(
            row()
                .size(44.0, 44.0)
                .center()
                .radius(13.0)
                .continuous_corners()
                .fill(k.c.bg_accent.alpha(0.16))
                .a11y_hidden()
                .child(icon(symbol, 22.0).color(k.c.text_accent)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(heading(title, if compact { 21.0 } else { 24.0 }, k))
                .child(body(subtitle, k)),
        )
}

pub(super) fn back_bar(label: &str, k: &Kit, on_press: impl Fn(&mut State) + 'static) -> El {
    row().w_full().child(
        k.focus_ring(
            k.interactive(
                row()
                    .key("onboard-back")
                    .min_h(44.0)
                    .min_w(44.0)
                    .pr(12.0)
                    .gap(6.0)
                    .center_y()
                    .radius(999.0)
                    .role("button")
                    .label(label)
                    .cursor(Cursor::Pointer)
                    .child(
                        icon(&hobel_icons::ARROW_LEFT, 18.0)
                            .color(k.c.text_base)
                            .a11y_hidden(),
                    )
                    .child(
                        text(label)
                            .font(ts(14.5, 600.0).leading(18.0))
                            .color(k.c.text_base)
                            .a11y_hidden(),
                    )
                    .on_press(on_press),
            ),
            2.0,
            -2.0,
        ),
    )
}

pub(super) fn choice_card(
    key: &str,
    title: &str,
    subtitle: &str,
    symbol: &'static Icon,
    disabled: bool,
    k: &Kit,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let mut card = row()
        .key(key)
        .w_full()
        .min_h(72.0)
        .px(16.0)
        .py(14.0)
        .gap(14.0)
        .center_y()
        .radius(16.0)
        .continuous_corners()
        .fill(if disabled {
            k.c.layer_01.alpha(0.6)
        } else {
            k.c.layer_01
        })
        .border(1.0, k.c.border_muted)
        .role("button")
        .label(title)
        .disabled(disabled)
        .cursor(if disabled {
            Cursor::Default
        } else {
            Cursor::Pointer
        })
        .child(
            row()
                .size(44.0, 44.0)
                .center()
                .radius(12.0)
                .continuous_corners()
                .fill(k.c.bg_accent.alpha(if disabled { 0.08 } else { 0.16 }))
                .a11y_hidden()
                .child(icon(symbol, 22.0).color(if disabled {
                    k.c.icon_faint
                } else {
                    k.c.text_accent
                })),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(
                    text(title)
                        .font(ts(15.5, 650.0).leading(20.0))
                        .color(if disabled {
                            k.c.text_muted
                        } else {
                            k.c.text_base
                        })
                        .a11y_hidden(),
                )
                .child(
                    text(subtitle)
                        .font(ts(13.0, 400.0).leading(17.5))
                        .color(k.c.text_muted)
                        .wrap()
                        .a11y_hidden(),
                ),
        )
        .child(
            icon(&hobel_icons::CHEVRON_RIGHT, 18.0)
                .color(k.c.icon_muted)
                .a11y_hidden(),
        );

    if !disabled {
        card = k.focus_ring(
            k.interactive(card.focusable(true).on_press(on_press)),
            2.0,
            -2.0,
        );
    }
    card
}

pub(super) fn configured_pills(sources: &[LibrarySource], k: &Kit) -> El {
    row()
        .w_full()
        .gap(8.0)
        .flex_wrap()
        .children(sources.iter().map(|src| {
            row()
                .px(10.0)
                .py(6.0)
                .gap(6.0)
                .center_y()
                .radius(999.0)
                .fill(k.c.layer_02)
                .child(
                    icon(&hobel_icons::CHECK, 13.0)
                        .color(k.c.text_accent)
                        .a11y_hidden(),
                )
                .child(
                    text(format!("{} ({})", src.name, src.status.summary()))
                        .font(ts(12.5, 600.0).leading(16.0))
                        .color(k.c.text_base),
                )
        }))
}

/// `autofill` names the field for password managers; `Url` also brings up the URL keyboard
/// and `CurrentPassword` hides the text.
#[allow(clippy::too_many_arguments)]
pub(super) fn form_field(
    edit: &TextEdit,
    label: &str,
    placeholder: &str,
    key: &str,
    autofill: Option<Autofill>,
    disabled: bool,
    k: &Kit,
    on_edit: fn(&mut State) -> &mut TextEdit,
    on_submit: Option<fn(&mut State, &mut Tx)>,
) -> El {
    let mut editor = hobel::text_input(edit, ts(15.0, 400.0).leading(20.0))
        .key(key)
        .single_line()
        .w_full()
        .min_h(44.0)
        .px(14.0)
        .py(11.0)
        .radius(12.0)
        .continuous_corners()
        .fill(k.c.layer_02)
        .color(k.c.text_base)
        .placeholder(placeholder, k.c.text_faint)
        .caret(k.c.text_accent, k.selection())
        .label(label)
        .reveal_caret_on_focus(true)
        .disabled(disabled)
        .on_input_change(|s: &mut State, _| s.onboarding.error = None);
    if key == "api-key" {
        editor = editor.secure();
    }
    if let Some(hint) = autofill {
        editor = match hint {
            Autofill::CurrentPassword => editor.secure(),
            Autofill::Url => editor.input_mode(InputMode::Url),
            _ => editor,
        }
        .autofill(hint);
    }
    if !disabled {
        editor = editor.on_edit(on_edit);
        if let Some(submit) = on_submit {
            editor = editor.on_submit(submit);
        }
    }
    if edit.focused && !disabled {
        editor = editor.outline(1.5, 0.0, k.c.border_focus);
    }
    col()
        .gap(4.0)
        .w_full()
        .child(
            text(label)
                .font(ts(12.5, 500.0).leading(16.0))
                .color(k.c.text_muted),
        )
        .child(editor)
}

pub(super) fn primary_cta(
    key: &str,
    label: &str,
    disabled: bool,
    k: &Kit,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    Button::new(label)
        .variant(ButtonVariant::Contrast)
        .disabled(disabled)
        .on_press_tx(on_press)
        .build(k)
        .key(key)
        .min_h(50.0)
        .w_full()
        .radius(999.0)
}

pub(super) fn secondary_btn(
    key: &str,
    label: &str,
    symbol: &'static Icon,
    k: &Kit,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .grow(1.0)
                .min_w(168.0)
                .min_h(46.0)
                .px(12.0)
                .py(8.0)
                .center()
                .radius(14.0)
                .continuous_corners()
                .fill(k.c.layer_02)
                .border(1.0, k.c.border_strong)
                .role("button")
                .label(label)
                .cursor(Cursor::Pointer)
                .child(icon(symbol, 16.0).color(k.c.text_accent).a11y_hidden())
                .child(
                    text(label)
                        .font(ts(13.5, 600.0).leading(18.0))
                        .color(k.c.text_base)
                        .wrap()
                        .max_lines(2)
                        .a11y_hidden(),
                )
                .on_press(on_press),
        ),
        2.0,
        -2.0,
    )
}

pub(super) fn secondary_btn_tx(
    key: &str,
    label: &str,
    symbol: &'static Icon,
    k: &Kit,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .grow(1.0)
                .min_h(46.0)
                .px(12.0)
                .gap(7.0)
                .center()
                .radius(14.0)
                .continuous_corners()
                .fill(k.c.layer_02)
                .border(1.0, k.c.border_strong)
                .role("button")
                .label(label)
                .cursor(Cursor::Pointer)
                .child(icon(symbol, 16.0).color(k.c.text_accent).a11y_hidden())
                .child(
                    text(label)
                        .font(ts(13.5, 600.0).leading(18.0))
                        .color(k.c.text_base)
                        .reflow()
                        .a11y_hidden(),
                )
                .on_press_tx(on_press),
        ),
        2.0,
        -2.0,
    )
}

pub(super) fn error_banner(message: &str, k: &Kit) -> El {
    body(message, k)
        .color(k.c.danger.fg)
        .role("alert")
        .w_full()
        .align(Align::Center)
}

pub(super) fn busy_status(message: Option<&str>, k: &Kit) -> El {
    let label = message.unwrap_or(crate::t!("app.working"));
    row()
        .center()
        .gap(8.0)
        .py(4.0)
        .child(Spinner::new().build(k))
        .child(body(label, k))
        .role("status")
        .label(label)
}
