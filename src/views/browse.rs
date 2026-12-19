use std::sync::Arc;

use hobel::{col, icon, row, text, Cursor, El, GrowthSpec, ScrollSpec, TextStyle};
use hobel_kit::{EmptyState, Kit};

use super::book_row::audible_book_row;
use super::cards::{self, card_grid};
use super::library::tile;
use super::margins;
use crate::model::{CollectionKind, ListSurface, Route};
use crate::theme::{cover_art, cover_tile, hairline, heading};
use crate::State;

pub fn render_groups(s: &State, route: &Route, k: &Kit, width: f32, bottom_pad: f32) -> El {
    let pad = margins(width);
    let (groups, empty_title, empty_desc, kind_fn): (
        Vec<(String, Vec<usize>)>,
        &str,
        &str,
        fn(String) -> CollectionKind,
    ) = match route {
        Route::Series => (
            s.series_groups(),
            crate::t!("browse.no_series_title"),
            crate::t!("browse.no_series_desc"),
            CollectionKind::Series,
        ),
        Route::Authors => (
            s.author_groups(),
            crate::t!("browse.no_authors_title"),
            crate::t!("browse.no_authors_desc"),
            CollectionKind::Author,
        ),
        Route::Genres => (
            s.genre_groups(),
            crate::t!("browse.no_genres_title"),
            crate::t!("browse.no_genres_desc"),
            CollectionKind::Genre,
        ),
        _ => return EmptyState::new(crate::t!("app.nothing_here")).build(k),
    };

    if groups.is_empty() {
        return col().w_full().grow(1.0).pb(bottom_pad).child(
            EmptyState::new(empty_title)
                .icon(&hobel_icons::LIBRARY)
                .description(empty_desc)
                .build(k),
        );
    }

    let surface = match route {
        Route::Series => ListSurface::Series,
        Route::Authors => ListSurface::Authors,
        Route::Genres => ListSurface::Genres,
        _ => ListSurface::Series,
    };
    let cards = s.cards(surface);
    let count_label = match surface {
        ListSurface::Authors => crate::tp!("count.authors", groups.len()),
        ListSurface::Genres => crate::tp!("count.genres", groups.len()),
        _ => crate::tp!("count.series", groups.len()),
    };
    let header = list_header(
        count_label,
        cards::toggle_for(
            s,
            surface,
            match surface {
                ListSurface::Authors => "toggle-authors-cards",
                ListSurface::Genres => "toggle-genres-cards",
                _ => "toggle-series-cards",
            },
            k,
        ),
        k,
    );

    let groups = Arc::new(groups);
    let keys = groups.clone();
    let k_rows = k.clone();
    let body = if cards {
        let groups = groups.clone();
        let keys = keys.clone();
        let k_cards = k.clone();
        let grid = card_grid(width, pad);
        let tile_height = grid.tile + 66.0;
        let tile = grid.tile;
        col()
            .key("browse-group-cards")
            .w_full()
            .pt(6.0)
            .pb(bottom_pad)
            .gap(grid.gap)
            .virtual_grid(
                groups.len(),
                (grid.tile, tile_height),
                move |_s: &State, i| format!("group-card-{}", keys[i].0).into(),
                move |s: &State, i| {
                    let (name, book_idxs) = &groups[i];
                    group_card(s, name, book_idxs, tile, &k_cards, kind_fn)
                },
            )
            .virtual_grid_cols(grid.cols)
    } else {
        col()
            .key("browse-group-rows")
            .w_full()
            .pt(4.0)
            .pb(bottom_pad)
            .gap(10.0)
            .growth(GrowthSpec::default())
            .virtual_rows(
                groups.len(),
                84.0,
                move |_s: &State, i| format!("group-row-{}", keys[i].0).into(),
                move |s: &State, i| {
                    let (name, book_idxs) = &groups[i];
                    let count = book_idxs.len();
                    let first = &s.books[book_idxs[0]];
                    let nav_name = name.clone();
                    let subtitle = crate::tp!("count.titles", count);
                    col().w_full().child(
                        k_rows.focus_ring(
                            k_rows.interactive(
                                row()
                                    .key(format!("group-{i}"))
                                    .w_full()
                                    .min_h(74.0)
                                    .padding(12.0)
                                    .gap(14.0)
                                    .center_y()
                                    .radius(14.0)
                                    .continuous_corners()
                                    .fill(k_rows.c.layer_01)
                                    .role("button")
                                    .label(crate::tf!("book.open", "title" => name))
                                    .cursor(Cursor::Pointer)
                                    .child(cover_art(first, s.cover(&first.id), 52.0, &k_rows))
                                    .child(
                                        col()
                                            .grow(1.0)
                                            .min_w(0.0)
                                            .gap(3.0)
                                            .child(
                                                text(name.clone())
                                                    .font(TextStyle::new(15.5, 650.0).lh(20.0))
                                                    .color(k_rows.c.text_base)
                                                    .truncate()
                                                    .a11y_hidden(),
                                            )
                                            .child(
                                                text(subtitle)
                                                    .font(TextStyle::new(13.0, 450.0).lh(17.0))
                                                    .color(k_rows.c.text_muted)
                                                    .a11y_hidden(),
                                            ),
                                    )
                                    .child(
                                        icon(&hobel_icons::CHEVRON_RIGHT, 18.0)
                                            .color(k_rows.c.icon_muted)
                                            .a11y_hidden(),
                                    )
                                    .on_press(move |s: &mut State| {
                                        s.open_route(Route::Collection(kind_fn(nav_name.clone())));
                                    }),
                            ),
                            2.0,
                            -2.0,
                        ),
                    )
                },
            )
    };

    col()
        .key("browse-groups")
        .w_full()
        .h_full()
        .min_h(0.0)
        .px(pad)
        .scroll(ScrollSpec::default())
        .child(header)
        .child(body)
}

pub fn render_collection(
    s: &State,
    kind: &CollectionKind,
    k: &Kit,
    width: f32,
    bottom_pad: f32,
) -> El {
    let pad = margins(width);
    let indices: Vec<usize> = match kind {
        CollectionKind::Favorites => s.books_by_ids(&s.favorites),
        CollectionKind::Queue => s.books_by_ids(&s.queue),
        CollectionKind::Finished => s
            .books
            .iter()
            .enumerate()
            .filter_map(|(i, b)| b.finished.then_some(i))
            .collect(),
        CollectionKind::InProgress => s
            .books
            .iter()
            .enumerate()
            .filter_map(|(i, b)| b.in_progress().then_some(i))
            .collect(),
        CollectionKind::Series(name) => s
            .books
            .iter()
            .enumerate()
            .filter_map(|(i, b)| (b.series_base() == Some(name.as_str())).then_some(i))
            .collect(),
        CollectionKind::Author(name) => s
            .books
            .iter()
            .enumerate()
            .filter_map(|(i, b)| (b.author.trim() == name).then_some(i))
            .collect(),
        CollectionKind::Narrator(name) => s
            .books
            .iter()
            .enumerate()
            .filter_map(|(i, b)| (b.narrator.trim() == name).then_some(i))
            .collect(),
        CollectionKind::Genre(name) => s
            .books
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                let matched = if b.genres.is_empty() {
                    name == crate::t!("browse.default_genre") || name == "Audiobooks"
                } else {
                    b.genres.iter().any(|g| g.trim() == name)
                };
                matched.then_some(i)
            })
            .collect(),
        CollectionKind::CustomList(id) => s
            .custom_lists
            .iter()
            .find(|l| &l.id == id)
            .map(|l| s.books_by_ids(&l.book_ids))
            .unwrap_or_default(),
    };

    if indices.is_empty() {
        return col().w_full().grow(1.0).pb(bottom_pad).child(
            EmptyState::new(crate::t!("browse.empty_collection_title"))
                .icon(&hobel_icons::BOOK_OPEN)
                .description(crate::t!("browse.empty_collection_desc"))
                .build(k),
        );
    }

    let cards = s.cards(ListSurface::Collection);
    let header = list_header(
        crate::tp!("count.titles_cap", indices.len()),
        cards::toggle_for(s, ListSurface::Collection, "toggle-collection-cards", k),
        k,
    );
    let total = indices.len();
    let indexes = Arc::new(indices);
    let keys = indexes.clone();
    let k_row = k.clone();
    let body = if cards {
        let grid = card_grid(width, pad);
        let tile_size = grid.tile;
        let tile_height = tile_size + 66.0;
        let indexes = indexes.clone();
        let keys = keys.clone();
        let k_cards = k.clone();
        col()
            .key("collection-book-cards")
            .w_full()
            .pt(6.0)
            .pb(bottom_pad)
            .gap(grid.gap)
            .virtual_grid(
                total,
                (tile_size, tile_height),
                move |s: &State, i| s.books[keys[i]].id.as_str().into(),
                move |s: &State, i| tile(s, &s.books[indexes[i]], &k_cards, tile_size, false),
            )
            .virtual_grid_cols(grid.cols)
    } else {
        col()
            .key("collection-book-rows")
            .w_full()
            .pb(bottom_pad)
            .growth(GrowthSpec::default())
            .virtual_rows(
                total,
                86.0,
                move |s: &State, i| s.books[keys[i]].id.as_str().into(),
                move |s: &State, i| {
                    let row = audible_book_row(s, &s.books[indexes[i]], &k_row, false, false);
                    if i + 1 < total {
                        col().w_full().child(row).child(hairline(&k_row))
                    } else {
                        row
                    }
                },
            )
    };

    col()
        .key("collection-view")
        .w_full()
        .h_full()
        .min_h(0.0)
        .px(pad)
        .scroll(ScrollSpec::default())
        .child(header)
        .child(body)
}

fn list_header(label: String, toggle: El, k: &Kit) -> El {
    row()
        .key("list-layout-header")
        .w_full()
        .pt(12.0)
        .pb(6.0)
        .center_y()
        .child(heading(label, 16.0, k).grow(1.0))
        .child(toggle)
}

fn group_card(
    s: &State,
    name: &str,
    book_idxs: &[usize],
    size: f32,
    k: &Kit,
    kind_fn: fn(String) -> CollectionKind,
) -> El {
    let first = &s.books[book_idxs[0]];
    let nav_name = name.to_owned();
    let subtitle = crate::tp!("count.titles", book_idxs.len());
    k.focus_ring(
        col()
            .key(format!("group-card-{name}"))
            .w(size)
            .h(size + 66.0)
            .gap(6.0)
            .items_start()
            .radius(14.0)
            .role("button")
            .label(crate::tf!("book.open", "title" => name))
            .cursor(Cursor::Pointer)
            .child(cover_tile(first, s.cover(&first.id), size, k))
            .child(
                col()
                    .w_full()
                    .gap(2.0)
                    .child(
                        text(name.to_owned())
                            .w_full()
                            .font(TextStyle::new(13.5, 650.0).lh(17.5))
                            .color(k.c.text_base)
                            .wrap()
                            .max_lines(2)
                            .a11y_hidden(),
                    )
                    .child(
                        text(subtitle)
                            .w_full()
                            .font(k.ty.small)
                            .color(k.c.text_muted)
                            .truncate()
                            .a11y_hidden(),
                    ),
            )
            .on_press(move |s: &mut State| {
                s.open_route(Route::Collection(kind_fn(nav_name.clone())));
            }),
        2.0,
        -2.0,
    )
}
