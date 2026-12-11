use std::sync::Arc;

use hobel::{col, icon, row, text, Color, Cursor, El, GrowthSpec, Icon, ScrollSpec, TextStyle, Tx};
use hobel_kit::{EmptyState, Kit};

use super::book_row::audible_book_row;
use super::library::tile;
use super::margins;
use crate::model::BookFilter;
use crate::state::ActiveDialog;
use crate::theme::{active_tab_blue, hairline};
use crate::State;

pub fn render(s: &State, k: &Kit, width: f32, bottom_pad: f32, match_cover: bool) -> El {
    let indexes = s.filtered_sorted_books();
    let pad = margins(width);
    let blue = active_tab_blue(k.dark);
    let enabled_sources = s.enabled_sources();
    let active_filters =
        usize::from(s.filter != BookFilter::All) + usize::from(s.source_filter.is_some());

    // Horizontal filter pill row matching Audible: [ Filter ] [ Unplayed ] [ In Progress ] [ Finished ]
    let filter_btn = pill_button(
        "filter-reset",
        if active_filters > 0 {
            format!("{active_filters}")
        } else {
            crate::t!("filter.button").into()
        },
        Some(&hobel_icons::SLIDERS_HORIZONTAL),
        false,
        active_filters > 0,
        blue,
        k,
        |s| {
            if s.filter != BookFilter::All || s.source_filter.is_some() {
                s.filter = BookFilter::All;
                s.source_filter = None;
            } else {
                s.active_dialog = Some(ActiveDialog::Sort);
            }
        },
    );

    let filter_bar = row()
        .key("filter-pills")
        .w_full()
        .gap(8.0)
        .scroll_x()
        .px(pad)
        .pt(10.0)
        .pb(8.0)
        .child(filter_btn)
        .children(BookFilter::PILLS.into_iter().map(|filter| {
            let active = s.filter == filter;
            pill_button(
                filter.key(),
                filter.label().to_string(),
                None,
                active,
                active,
                blue,
                k,
                move |s| {
                    if s.filter == filter {
                        s.filter = BookFilter::All;
                    } else {
                        s.filter = filter;
                    }
                },
            )
        }));

    let source_bar = (enabled_sources.len() > 1).then(|| {
        row()
            .key("source-filter-pills")
            .w_full()
            .gap(8.0)
            .scroll_x()
            .px(pad)
            .pb(6.0)
            .child(pill_button(
                "src-filter-all",
                crate::t!("filter.all_sources").into(),
                None,
                false,
                s.source_filter.is_none(),
                blue,
                k,
                |s| s.set_source_filter(None),
            ))
            .children(enabled_sources.into_iter().map(|src| {
                let active = s.source_filter.as_deref() == Some(src.id.as_str());
                let icon_sym = match src.kind {
                    crate::sources::SourceKind::Local => &hobel_icons::FOLDER,
                    crate::sources::SourceKind::Server => &hobel_icons::SERVER,
                    crate::sources::SourceKind::Demo => &hobel_icons::BOOK_HEADPHONES,
                };
                let src_id = src.id.clone();
                pill_button(
                    &format!("src-filter-{}", src.id),
                    src.name,
                    Some(icon_sym),
                    active,
                    active,
                    blue,
                    k,
                    move |s| {
                        if s.source_filter.as_deref() == Some(src_id.as_str()) {
                            s.set_source_filter(None);
                        } else {
                            s.set_source_filter(Some(src_id.clone()));
                        }
                    },
                )
            }))
    });

    // Action strip: "12 Titles · Grid/List · Sort · Select" OR "N selected · Done"
    let action_strip = if s.select_mode {
        row()
            .key("select-strip")
            .w_full()
            .px(pad)
            .py(4.0)
            .center_y()
            .child(
                text(crate::tf!("count.selected", "count" => s.selected_books.len()))
                    .font(TextStyle::new(15.0, 700.0).lh(20.0))
                    .color(k.c.text_base)
                    .grow(1.0),
            )
            .child(strip_button(
                "select-done",
                crate::t!("app.done"),
                None,
                k,
                |s, _| s.toggle_select_mode(),
            ))
    } else {
        row()
            .key("library-action-strip")
            .w_full()
            .px(pad)
            .py(2.0)
            .center_y()
            .gap(4.0)
            .child(
                text(crate::tp!("count.titles_cap", indexes.len()))
                    .font(TextStyle::new(15.0, 700.0).lh(20.0))
                    .font_features([(*b"tnum", 1)])
                    .color(k.c.text_base)
                    .grow(1.0),
            )
            .child(strip_button(
                "toggle-grid",
                if s.grid_mode {
                    crate::t!("library.list")
                } else {
                    crate::t!("library.cards")
                },
                Some(if s.grid_mode {
                    &hobel_icons::LIST
                } else {
                    &hobel_icons::LAYOUT_GRID
                }),
                k,
                |s, _| s.toggle_grid(),
            ))
            .child(strip_button(
                "open-sort",
                s.sort_by.short_label(),
                Some(&hobel_icons::ARROW_UP_DOWN),
                k,
                |s, _| s.active_dialog = Some(ActiveDialog::Sort),
            ))
            .child(strip_button(
                "toggle-select",
                crate::t!("library.select"),
                None,
                k,
                |s, _| s.toggle_select_mode(),
            ))
    };

    let extra_pad = if s.select_mode {
        bottom_pad + 64.0
    } else {
        bottom_pad
    };

    let list = if indexes.is_empty() {
        col().w_full().grow(1.0).pb(extra_pad).child(
            EmptyState::new(crate::t!("library.no_match_title"))
                .icon(&hobel_icons::LIBRARY)
                .description(crate::t!("library.no_match_desc"))
                .build(k),
        )
    } else if s.grid_mode && !s.select_mode {
        let gap = if width < 540.0 { 14.0 } else { 18.0 };
        let usable = width - 2.0 * pad;
        let cols = if width < 480.0 {
            2
        } else {
            ((usable + gap) / (164.0 + gap)) as usize
        }
        .max(2);
        let tile_width = ((usable - (cols - 1) as f32 * gap) / cols as f32).floor();
        let tile_height = tile_width + 66.0;
        let indexes = Arc::new(indexes);
        let keys = indexes.clone();
        let k = k.clone();
        col()
            .key("library-grid-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .px(pad)
            .scroll(ScrollSpec::default())
            .child(
                col()
                    .key("library-grid")
                    .w_full()
                    .pt(6.0)
                    .pb(extra_pad)
                    .gap(gap)
                    .virtual_grid(
                        indexes.len(),
                        (tile_width, tile_height),
                        move |s: &State, i| s.books[keys[i]].id.as_str().into(),
                        move |s: &State, i| {
                            tile(s, &s.books[indexes[i]], &k, tile_width, match_cover)
                        },
                    )
                    .virtual_grid_cols(cols),
            )
    } else {
        let selectable = s.select_mode;
        let indexes = Arc::new(indexes);
        let keys = indexes.clone();
        let k = k.clone();
        col()
            .key("library-list")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .px(pad)
            .scroll(ScrollSpec::default())
            .child(
                col()
                    .key("book-rows")
                    .w_full()
                    .pb(extra_pad)
                    .growth(GrowthSpec::default())
                    .virtual_rows(
                        indexes.len(),
                        86.0,
                        move |s: &State, i| s.books[keys[i]].id.as_str().into(),
                        move |s: &State, i| {
                            col()
                                .w_full()
                                .child(audible_book_row(
                                    s,
                                    &s.books[indexes[i]],
                                    &k,
                                    !selectable,
                                    selectable,
                                ))
                                .child(hairline(&k))
                        },
                    ),
            )
    };

    let mut body = col()
        .key("library-books")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(filter_bar)
        .children(source_bar)
        .child(action_strip)
        .child(list);

    if s.select_mode {
        body = body.child(multi_select_bar(s, k, pad));
    }

    body
}

fn multi_select_bar(s: &State, k: &Kit, pad: f32) -> El {
    let disabled = s.selected_books.is_empty();
    let count = s.selected_books.len();
    row()
        .key("multi-select-actions")
        .w_full()
        .px(pad)
        .py(8.0)
        .gap(8.0)
        .center_y()
        .fill(k.c.layer_01)
        .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_muted)
        .child(bulk_btn(
            "bulk-queue",
            crate::t!("library.up_next"),
            &hobel_icons::LIST_MUSIC,
            disabled,
            k,
            |s, tx| {
                let ids: Vec<String> = s.selected_books.iter().cloned().collect();
                s.add_to_queue(ids, tx);
            },
        ))
        .child(bulk_btn(
            "bulk-list",
            crate::t!("library.add_to_list"),
            &hobel_icons::FOLDER_PLUS,
            disabled,
            k,
            |s, _| s.open_add_selected_to_list(),
        ))
        .child(bulk_btn(
            "bulk-finish",
            if count > 0 {
                crate::t!("library.mark_finished")
            } else {
                crate::t!("library.finish")
            },
            &hobel_icons::CHECK_CIRCLE_2,
            disabled,
            k,
            |s, tx| {
                let ids: Vec<String> = s.selected_books.iter().cloned().collect();
                s.mark_finished(ids, true, tx);
            },
        ))
}

fn bulk_btn(
    key: &str,
    label: &str,
    symbol: &'static Icon,
    disabled: bool,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let mut btn = row()
        .key(key)
        .grow(1.0)
        .min_h(44.0)
        .px(10.0)
        .gap(6.0)
        .center()
        .radius(12.0)
        .fill(if disabled {
            k.c.layer_02.alpha(0.5)
        } else {
            k.c.layer_02
        })
        .role("button")
        .label(label)
        .disabled(disabled)
        .cursor(if disabled {
            Cursor::Default
        } else {
            Cursor::Pointer
        })
        .child(
            icon(symbol, 16.0)
                .color(if disabled {
                    k.c.icon_faint
                } else {
                    k.c.text_base
                })
                .a11y_hidden(),
        )
        .child(
            text(label.to_string())
                .font(TextStyle::new(13.0, 600.0).lh(17.0))
                .color(if disabled {
                    k.c.text_faint
                } else {
                    k.c.text_base
                })
                .truncate()
                .a11y_hidden(),
        );
    if !disabled {
        btn = k.focus_ring(k.interactive(btn.on_press_tx(f)), 2.0, -2.0);
    }
    btn
}

#[allow(clippy::too_many_arguments)]
fn pill_button(
    key: &str,
    label: String,
    leading: Option<&'static Icon>,
    show_clear: bool,
    active: bool,
    accent: Color,
    k: &Kit,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let bg = if active {
        accent.alpha(if k.dark { 0.22 } else { 0.14 })
    } else {
        k.c.layer_01
    };
    let border = if active { accent } else { k.c.border_strong };
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .min_h(44.0)
                .min_w(44.0)
                .px(14.0)
                .gap(7.0)
                .center()
                .radius(12.0)
                .continuous_corners()
                .fill(bg)
                .border(1.25, border)
                .role("button")
                .label(label.clone())
                .checked(active)
                .cursor(Cursor::Pointer)
                .children(leading.map(|sym| {
                    icon(sym, 16.0)
                        .color(if active { accent } else { k.c.text_base })
                        .a11y_hidden()
                }))
                .child(
                    text(label)
                        .font(TextStyle::new(14.0, 600.0).lh(18.0))
                        .color(k.c.text_base)
                        .a11y_hidden(),
                )
                .children(show_clear.then(|| {
                    icon(&hobel_icons::X, 14.0)
                        .color(k.c.text_base)
                        .a11y_hidden()
                }))
                .on_press(on_press),
        ),
        2.0,
        -2.0,
    )
}

fn strip_button(
    key: &str,
    label: &str,
    symbol: Option<&'static Icon>,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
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
                .cursor(Cursor::Pointer)
                .children(symbol.map(|s| icon(s, 15.0).color(k.c.text_base).a11y_hidden()))
                .child(
                    text(label.to_string())
                        .font(TextStyle::new(13.5, 600.0).lh(18.0))
                        .color(k.c.text_base)
                        .a11y_hidden(),
                )
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
}
