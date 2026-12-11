use std::sync::Arc;

use hobel::{col, el, icon, row, text_input, El, ScrollSpec, TextStyle};
use hobel_kit::{EmptyState, Kit};

use super::cards::{self, card_grid};
use super::library::tile;
use super::{frameless_icon, library::rows, margins};
use crate::model::ListSurface;
use crate::State;

pub fn render(s: &State, k: &Kit, width: f32, bottom_pad: f32) -> El {
    let pad = margins(width);
    let query = s.search.text.trim();
    let indexes = if query.is_empty() {
        Vec::new()
    } else {
        s.books
            .iter()
            .enumerate()
            .filter_map(|(i, book)| book.matches(query).then_some(i))
            .collect()
    };

    let editor = text_input(&s.search, TextStyle::new(15.0, 400.0).lh(20.0))
        .key("search-input")
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .min_h(48.0)
        .py(14.0)
        .color(k.c.text_base)
        .placeholder(crate::t!("search.placeholder"), k.c.text_faint)
        .caret(k.c.text_accent, k.selection())
        .label(crate::t!("search.label"))
        .on_edit(|s: &mut State| &mut s.search);

    let mut input = row()
        .w_full()
        .min_h(48.0)
        .pl(14.0)
        .pr(if s.search.text.is_empty() { 14.0 } else { 4.0 })
        .gap(8.0)
        .center_y()
        .radius(14.0)
        .continuous_corners()
        .fill(k.c.layer_02)
        .child(
            icon(&hobel_icons::SEARCH, 18.0)
                .color(k.c.icon_muted)
                .a11y_hidden(),
        )
        .child(editor)
        .children((!s.search.text.is_empty()).then(|| {
            frameless_icon(
                "search-clear",
                crate::t!("search.clear"),
                &hobel_icons::X,
                16.0,
                k.c.icon_muted,
                k,
                |s, _| s.search = hobel::TextEdit::new(""),
            )
        }));
    if s.search.focused {
        input = input.outline(1.5, 0.0, k.c.border_focus);
    }

    let content = if indexes.is_empty() {
        col().w_full().grow(1.0).pb(bottom_pad).child(
            EmptyState::new(if query.is_empty() {
                crate::t!("search.empty_title")
            } else {
                crate::t!("search.no_results_title")
            })
            .icon(&hobel_icons::SEARCH)
            .description(if query.is_empty() {
                crate::t!("search.empty_desc")
            } else {
                crate::t!("search.no_results_desc")
            })
            .build(k),
        )
    } else if s.cards(ListSurface::Search) {
        let grid = card_grid(width, pad);
        let tile_size = grid.tile;
        let indexes = Arc::new(indexes);
        let keys = indexes.clone();
        let k = k.clone();
        col()
            .key("search-cards")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .px(pad)
            .scroll(ScrollSpec::default())
            .child(
                col()
                    .w_full()
                    .pt(6.0)
                    .pb(bottom_pad)
                    .gap(grid.gap)
                    .virtual_grid(
                        indexes.len(),
                        (tile_size, tile_size + 66.0),
                        move |s: &State, i| s.books[keys[i]].id.as_str().into(),
                        move |s: &State, i| tile(s, &s.books[indexes[i]], &k, tile_size, false),
                    )
                    .virtual_grid_cols(grid.cols),
            )
    } else {
        rows(indexes, k, "search-results", pad, bottom_pad, false)
    };
    let layout = (!query.is_empty()).then(|| {
        row()
            .w_full()
            .px(pad)
            .pb(4.0)
            .center_y()
            .child(el().grow(1.0))
            .child(cards::toggle_for(
                s,
                ListSurface::Search,
                "toggle-search-cards",
                k,
            ))
    });

    col()
        .key("search")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(col().px(pad).pt(4.0).pb(12.0).child(input))
        .children(layout)
        .child(content)
}
