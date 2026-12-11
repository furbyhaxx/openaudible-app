use hobel::{icon, row, text, Cursor, El, Icon, TextStyle, Tx};
use hobel_kit::Kit;

use crate::model::ListSurface;
use crate::State;

pub(super) struct CardGrid {
    pub cols: usize,
    pub gap: f32,
    pub tile: f32,
}

pub(super) fn card_grid(width: f32, pad: f32) -> CardGrid {
    let gap = if width < 540.0 { 14.0 } else { 18.0 };
    let usable = (width - 2.0 * pad).max(tile_floor(width));
    let cols = if width < 480.0 {
        2
    } else {
        ((usable + gap) / (164.0 + gap)) as usize
    }
    .max(2);
    let tile = ((usable - (cols - 1) as f32 * gap) / cols as f32)
        .floor()
        .max(96.0);
    CardGrid { cols, gap, tile }
}

fn tile_floor(width: f32) -> f32 {
    if width < 480.0 {
        220.0
    } else {
        320.0
    }
}

pub(super) fn layout_toggle(
    key: &str,
    cards: bool,
    k: &Kit,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let (label, symbol): (&str, &'static Icon) = if cards {
        (crate::t!("library.list"), &hobel_icons::LIST)
    } else {
        (crate::t!("library.cards"), &hobel_icons::LAYOUT_GRID)
    };
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .min_h(44.0)
                .min_w(44.0)
                .px(8.0)
                .gap(5.0)
                .center()
                .radius(10.0)
                .role("button")
                .label(label)
                .checked(cards)
                .cursor(Cursor::Pointer)
                .child(icon(symbol, 15.0).color(k.c.text_base).a11y_hidden())
                .child(
                    text(label.to_string())
                        .font(TextStyle::new(13.5, 600.0).lh(18.0))
                        .color(k.c.text_base)
                        .a11y_hidden(),
                )
                .on_press_tx(on_press),
        ),
        2.0,
        -2.0,
    )
}

pub(super) fn toggle_for(s: &State, surface: ListSurface, key: &'static str, k: &Kit) -> El {
    layout_toggle(key, s.cards(surface), k, move |state, _| {
        state.toggle_cards(surface);
    })
}
