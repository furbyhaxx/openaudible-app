use std::sync::Arc;

use hobel::{Color, Cursor, El, GrowthSpec, ScrollSpec, col, el, icon, row, text};
use hobel_kit::Kit;

use super::book_row::{audible_book_row, book_description};
use super::podcasts;
use super::{library_books, library_listen, library_lists};
use crate::State;
use crate::model::{Book, LibrarySubTab};
use crate::theme::{Leading, Reflow, cover_tile, hairline, ts};

pub fn render(s: &State, k: &Kit, width: f32, bottom_pad: f32, match_cover: bool) -> El {
    let blue = k.c.border_active;
    let pad = super::margins(width);

    let subtabs = row()
        .key("library-subtabs")
        .w_full()
        .px(pad)
        .gap(if width < 360.0 { 8.0 } else { 14.0 })
        .scroll_x()
        .role("tablist")
        .label(crate::t!("subtab.sections"))
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_muted)
        .children(LibrarySubTab::ALL.into_iter().map(|tab| {
            let active = s.library_subtab == tab;
            k.focus_ring(
                k.interactive(
                    col()
                        .key(format!("subtab-{}", tab.key()))
                        .min_h(44.0)
                        .min_w(52.0)
                        .px(10.0)
                        .radius(10.0)
                        .continuous_corners()
                        .justify_between()
                        .items_center()
                        .pt(8.0)
                        .label(tab.label())
                        .checked(active)
                        .cursor(Cursor::Pointer)
                        .child(
                            text(tab.label())
                                .font(ts(17.5, if active { 700.0 } else { 550.0 }).leading(22.0))
                                .color(if active {
                                    k.c.text_base
                                } else {
                                    k.c.text_muted
                                })
                                .a11y_hidden(),
                        )
                        .child(
                            el().w_full()
                                .h(3.0)
                                .radius(999.0)
                                .fill(if active { blue } else { Color::TRANSPARENT })
                                .a11y_hidden(),
                        )
                        .on_press(move |s: &mut State| {
                            s.library_subtab = tab;
                            s.select_mode = false;
                            s.selected_books.clear();
                        }),
                ),
                2.0,
                -2.0,
            )
        }));

    let body = match s.library_subtab {
        LibrarySubTab::Listen => library_listen::render(s, k, width, bottom_pad),
        LibrarySubTab::Audiobooks => library_books::render(s, k, width, bottom_pad, match_cover),
        LibrarySubTab::Podcasts => podcasts::render(s, k, width, bottom_pad, match_cover),
        LibrarySubTab::Lists => library_lists::render(s, k, width, bottom_pad),
    };

    let scan_banner = s.active_scan_banner().map(|(name, status)| {
        col()
            .w_full()
            .px(pad)
            .pt(10.0)
            .child(super::scan_progress_banner(&name, &status, k))
    });
    let show_catalog_banner = !s.books.is_empty() || s.library_subtab != LibrarySubTab::Audiobooks;
    let catalog_banner = show_catalog_banner
        .then(|| super::catalog_status_banner(s, k, "library-catalog-status"))
        .flatten()
        .map(|banner| col().w_full().px(pad).pt(10.0).child(banner));

    col()
        .key("library")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(subtabs)
        .children(scan_banner)
        .children(catalog_banner)
        .child(body.grow(1.0).min_h(0.0))
}

pub(super) fn tile(s: &State, book: &Book, k: &Kit, size: f32, match_cover: bool) -> El {
    let id = book.id.clone();
    let cover = cover_tile(book, s.cover(&id), size, k);
    let cover = if match_cover {
        cover.matched(format!("cover-{id}")).matched_in_place()
    } else {
        cover
    };

    let downloaded = s.downloads.store.is_pinned(&id) && s.downloads.store.is_complete(&id);
    let progress = book.progress() as f32;
    let mut cover_with_badge = if book.finished {
        col().size(size, size).child(cover).child(
            row()
                .pin(None, None, Some(8.0), Some(8.0))
                .size(22.0, 22.0)
                .center()
                .radius(999.0)
                .fill(Color::BLACK.alpha(0.72))
                .a11y_hidden()
                .child(
                    icon(&hobel_icons::CHECK, 13.0)
                        .color(k.c.bg_accent)
                        .a11y_hidden(),
                ),
        )
    } else if book.in_progress() {
        col().size(size, size).child(cover).child(
            row()
                .pin(Some(10.0), None, Some(10.0), Some(8.0))
                .h(4.0)
                .radius(999.0)
                .fill(Color::BLACK.alpha(0.55))
                .a11y_hidden()
                .child(
                    el().w_frac(progress)
                        .h_full()
                        .radius(999.0)
                        .fill(k.c.bg_accent),
                ),
        )
    } else if downloaded {
        col().size(size, size).child(cover)
    } else {
        cover
    };
    if downloaded {
        cover_with_badge = cover_with_badge.child(
            row()
                .key(format!("tile-downloaded-{id}"))
                .pin(None, Some(8.0), Some(8.0), None)
                .size(22.0, 22.0)
                .center()
                .radius(999.0)
                .fill(Color::BLACK.alpha(0.72))
                .a11y_hidden()
                .child(
                    icon(&hobel_icons::CHECK_CIRCLE_2, 13.0)
                        .color(k.c.bg_accent)
                        .a11y_hidden(),
                ),
        );
    }

    k.focus_ring(
        col()
            .key(format!("book-{id}"))
            .test_id(format!("book-{id}"))
            .w(size)
            .h(size + 66.0)
            .gap(6.0)
            .items_start()
            .radius(14.0)
            .role("button")
            .label(crate::tf!("book.open", "title" => book.title))
            .description(book_description(s, book))
            .cursor(Cursor::Pointer)
            .child(cover_with_badge)
            .child(
                col()
                    .w_full()
                    .gap(2.0)
                    .child(
                        text(book.title.clone())
                            .w_full()
                            .font(ts(13.5, 650.0).leading(17.5))
                            .color(k.c.text_base)
                            .wrap()
                            .max_lines(2)
                            .a11y_hidden(),
                    )
                    .child(
                        text(book.author.clone())
                            .w_full()
                            .font(k.ty.small)
                            .color(k.c.text_muted)
                            .reflow()
                            .a11y_hidden(),
                    ),
            )
            .on_press_tx(move |s: &mut State, tx| s.open_book(id.clone(), tx)),
        2.0,
        -2.0,
    )
}

pub(super) fn rows(
    indexes: Vec<usize>,
    k: &Kit,
    key: &str,
    pad: f32,
    bottom_pad: f32,
    swipe: bool,
) -> El {
    let indexes = Arc::new(indexes);
    let keys = indexes.clone();
    let k = k.clone();
    col()
        .key(key)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(pad)
        .scroll(ScrollSpec::default())
        .child(
            col()
                .key("book-rows")
                .w_full()
                .pb(bottom_pad)
                .growth(GrowthSpec::default())
                .virtual_rows(
                    indexes.len(),
                    86.0,
                    move |s: &State, i| s.books[keys[i]].id.as_str().into(),
                    move |s: &State, i| {
                        col()
                            .w_full()
                            .child(audible_book_row(s, &s.books[indexes[i]], &k, swipe, false))
                            .child(hairline(&k))
                    },
                ),
        )
}
