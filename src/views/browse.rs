use rune::{col, icon, row, text, Cursor, El, TextStyle};
use rune_kit::{EmptyState, Kit};

use super::book_row::audible_book_row;
use super::{margins, viewport};
use crate::model::{CollectionKind, Route};
use crate::theme::{cover_art, hairline, heading};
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
                .icon(&rune_icons::LIBRARY)
                .description(empty_desc)
                .build(k),
        );
    }

    let list = col()
        .w_full()
        .px(pad)
        .pt(12.0)
        .pb(bottom_pad)
        .gap(10.0)
        .children(
            groups
                .into_iter()
                .enumerate()
                .map(|(i, (name, book_idxs))| {
                    let count = book_idxs.len();
                    let first = &s.books[book_idxs[0]];
                    let nav_name = name.clone();
                    let subtitle = crate::tp!("count.titles", count);
                    k.focus_ring(
                        k.interactive(
                            row()
                                .key(format!("group-{i}"))
                                .w_full()
                                .min_h(74.0)
                                .padding(12.0)
                                .gap(14.0)
                                .center_y()
                                .radius(14.0)
                                .continuous_corners()
                                .fill(k.c.layer_01)
                                .role("button")
                                .label(crate::tf!("book.open", "title" => name))
                                .cursor(Cursor::Pointer)
                                .child(cover_art(first, s.cover(&first.id), 52.0, k))
                                .child(
                                    col()
                                        .grow(1.0)
                                        .min_w(0.0)
                                        .gap(3.0)
                                        .child(
                                            text(name)
                                                .font(TextStyle::new(15.5, 650.0).lh(20.0))
                                                .color(k.c.text_base)
                                                .truncate()
                                                .a11y_hidden(),
                                        )
                                        .child(
                                            text(subtitle)
                                                .font(TextStyle::new(13.0, 450.0).lh(17.0))
                                                .color(k.c.text_muted)
                                                .a11y_hidden(),
                                        ),
                                )
                                .child(
                                    icon(&rune_icons::CHEVRON_RIGHT, 18.0)
                                        .color(k.c.icon_muted)
                                        .a11y_hidden(),
                                )
                                .on_press(move |s: &mut State| {
                                    s.open_route(Route::Collection(kind_fn(nav_name.clone())));
                                }),
                        ),
                        2.0,
                        -2.0,
                    )
                }),
        );

    viewport("browse-groups", list)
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
                .icon(&rune_icons::BOOK_OPEN)
                .description(crate::t!("browse.empty_collection_desc"))
                .build(k),
        );
    }

    let count_label = crate::tp!("count.titles_cap", indices.len());

    let mut list = col()
        .w_full()
        .px(pad)
        .pt(12.0)
        .pb(bottom_pad)
        .gap(4.0)
        .child(heading(count_label, 16.0, k).pb(6.0));

    let total = indices.len();
    for (pos, idx) in indices.into_iter().enumerate() {
        list = list.child(audible_book_row(s, &s.books[idx], k, false, false));
        if pos + 1 < total {
            list = list.child(hairline(k));
        }
    }

    viewport("collection-view", list)
}
