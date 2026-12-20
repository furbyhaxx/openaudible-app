use hobel::{Color, Cursor, El, Icon, col, el, icon, row, text};

use super::glyphs;
use hobel_kit::{Checkbox, Kit, SwipeAction, SwipeActionRow, SwipeActionState};

use crate::State;
use crate::model::{Book, fmt_duration_short, fmt_remaining};
use crate::state::{ActiveDialog, RowAction};
use crate::theme::{Leading, Reflow, cover_art, ts};

/// What a screen reader adds to a book's name: author, progress and download state.
pub(super) fn book_description(s: &State, book: &Book) -> String {
    let mut parts = Vec::with_capacity(3);
    if !book.author.is_empty() {
        parts.push(crate::tf!("book.by_author", "author" => book.author).to_string());
    } else if !book.narrator.is_empty() {
        parts.push(book.narrator.clone());
    }
    parts.push(if book.finished {
        crate::t!("book.finished").to_string()
    } else if book.ebook_only {
        if book.reading_in_progress() {
            let pct = (book.ebook_progress * 100.0).round() as u32;
            crate::tf!("book.read_percent", "percent" => pct)
        } else if let Some(fmt) = book.ebook_format_parsed() {
            fmt.label()
        } else {
            crate::t!("book.ebook_only").to_string()
        }
    } else if book.in_progress() {
        fmt_remaining((book.duration - book.position).max(0.0))
    } else {
        fmt_duration_short(book.duration)
    });
    if s.downloads.store.is_pinned(&book.id) && s.downloads.store.is_complete(&book.id) {
        parts.push(crate::t!("download.downloaded").to_string());
    }
    parts.join(", ")
}

pub fn audible_book_row(s: &State, book: &Book, k: &Kit, swipe: bool, selectable: bool) -> El {
    let id = book.id.clone();
    let is_active = s.is_loaded(&id);
    let playing = is_active && s.player.is_playing();
    let selected = selectable && s.selected_books.contains(&id);

    let progress_line = if book.finished {
        text(crate::t!("book.finished"))
            .font(ts(12.5, 500.0).leading(16.0))
            .color(k.c.text_muted)
            .a11y_hidden()
    } else if book.ebook_only {
        if book.reading_in_progress() {
            let ratio = (book.ebook_progress as f32).clamp(0.04, 1.0);
            let pct = (book.ebook_progress * 100.0).round() as u32;
            let pct_label = crate::tf!("book.read_percent", "percent" => pct);
            row()
                .center_y()
                .gap(8.0)
                .a11y_hidden()
                .child(
                    row().w(68.0).h(4.0).radius(999.0).fill(k.c.layer_03).child(
                        el().w_frac(ratio)
                            .h_full()
                            .radius(999.0)
                            .fill(k.c.bg_accent),
                    ),
                )
                .child(
                    text(pct_label)
                        .font(ts(12.0, 500.0).leading(16.0))
                        .font_features([(*b"tnum", 1)])
                        .color(k.c.text_muted)
                        .reflow(),
                )
        } else {
            let badge = match book.ebook_format_parsed() {
                Some(fmt) if fmt.is_supported() => {
                    crate::tf!("book.ebook_only_format", "format" => fmt.label())
                }
                Some(fmt) => crate::tf!("book.ebook_only_unsupported", "format" => fmt.label()),
                None => crate::t!("book.ebook_only").to_string(),
            };
            text(badge)
                .font(ts(12.5, 450.0).leading(16.0))
                .color(k.c.text_muted)
                .a11y_hidden()
        }
    } else if book.in_progress() {
        let ratio = (book.progress() as f32).clamp(0.04, 1.0);
        let rem = fmt_remaining((book.duration - book.position).max(0.0));
        row()
            .center_y()
            .gap(8.0)
            .a11y_hidden()
            .child(
                row().w(68.0).h(4.0).radius(999.0).fill(k.c.layer_03).child(
                    el().w_frac(ratio)
                        .h_full()
                        .radius(999.0)
                        .fill(k.c.bg_accent),
                ),
            )
            .child(
                text(rem)
                    .font(ts(12.0, 500.0).leading(16.0))
                    .font_features([(*b"tnum", 1)])
                    .color(k.c.text_muted)
                    .reflow(),
            )
    } else {
        text(fmt_duration_short(book.duration))
            .font(ts(12.5, 450.0).leading(16.0))
            .font_features([(*b"tnum", 1)])
            .color(k.c.text_muted)
            .a11y_hidden()
    };
    let progress_line = if s.downloads.store.is_pinned(&id) && s.downloads.store.is_complete(&id) {
        row()
            .center_y()
            .gap(6.0)
            .child(
                icon(&hobel_icons::CHECK_CIRCLE_2, 13.0)
                    .color(k.c.text_accent)
                    .a11y_hidden(),
            )
            .child(progress_line)
    } else {
        progress_line
    };

    let author_line = if book.author.is_empty() {
        book.narrator.clone()
    } else {
        crate::tf!("book.by_author", "author" => book.author)
    };

    let tap_id = id.clone();
    let main_tap = k.focus_ring(
        k.interactive(
            row()
                .key(format!("book-{id}"))
                .test_id(format!("book-{id}"))
                .grow(1.0)
                .min_w(0.0)
                .min_h(72.0)
                .py(6.0)
                .gap(12.0)
                .center_y()
                .radius(12.0)
                .role("button")
                .label(if selectable {
                    crate::tf!("book.select", "title" => book.title)
                } else {
                    crate::tf!("book.open", "title" => book.title)
                })
                .description(book_description(s, book))
                .cursor(Cursor::Pointer)
                .child(cover_art(book, s.cover(&id), 64.0, k))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(3.0)
                        .child(
                            text(book.title.clone())
                                .w_full()
                                .font(ts(15.0, 650.0).leading(19.5))
                                .color(k.c.text_base)
                                .wrap()
                                .max_lines(2)
                                .a11y_hidden(),
                        )
                        .child(
                            text(author_line)
                                .w_full()
                                .font(ts(13.0, 450.0).leading(17.0))
                                .color(k.c.text_muted)
                                .reflow()
                                .a11y_hidden(),
                        )
                        .child(progress_line),
                )
                .on_press_tx(move |s: &mut State, tx| {
                    if selectable {
                        s.toggle_book_selected(&tap_id);
                    } else {
                        s.open_book(tap_id.clone(), tx);
                    }
                }),
        ),
        2.0,
        -2.0,
    );

    let trailing = if selectable {
        let check_id = id.clone();
        row().min_w(44.0).min_h(44.0).center().child(
            Checkbox::new(selected)
                .label(crate::tf!("book.select", "title" => book.title))
                .hide_label()
                .on_toggle(move |s: &mut State| s.toggle_book_selected(&check_id))
                .build(k)
                .key(format!("select-{id}"))
                .min_w(44.0)
                .min_h(44.0)
                .center(),
        )
    } else {
        let play_id = id.clone();
        let menu_id = id.clone();
        let primary_btn = if book.ebook_only {
            book.has_readable_ebook().then(|| {
                outlined_icon_button(
                    &format!("row-read-{id}"),
                    crate::t!("book.read"),
                    &hobel_icons::BOOK_OPEN,
                    k,
                    move |s, tx| s.open_reader(play_id.clone(), tx),
                )
            })
        } else {
            Some(outlined_play_button(
                &format!("row-play-{id}"),
                playing,
                k,
                move |s, tx| {
                    if s.is_loaded(&play_id) && s.player.is_playing() {
                        s.toggle_play(tx);
                    } else {
                        s.play_book(&play_id, None, tx);
                    }
                },
            ))
        };
        let more_btn = k.focus_ring(
            k.interactive(
                row()
                    .key(format!("book-menu-{id}"))
                    .size(44.0, 44.0)
                    .center()
                    .radius(999.0)
                    .role("button")
                    .label(crate::tf!("book.more_options_for", "title" => book.title))
                    .cursor(Cursor::Pointer)
                    .child(
                        icon(&hobel_icons::MORE_VERTICAL, 19.0)
                            .color(k.c.icon_muted)
                            .a11y_hidden(),
                    )
                    .on_press(move |s: &mut State| {
                        s.active_dialog = Some(ActiveDialog::BookMenu(menu_id.clone()));
                    }),
            ),
            2.0,
            -2.0,
        );
        row()
            .center_y()
            .gap(0.0)
            .children(primary_btn)
            .child(more_btn)
    };

    let item = row()
        .w_full()
        .center_y()
        .gap(4.0)
        .child(main_tap)
        .child(trailing);

    if !swipe || selectable {
        return item;
    }

    let fallback = SwipeActionState::default();
    let swipe_state = s.swipe_rows.get(&id).unwrap_or(&fallback);
    let row_id = id.clone();
    let play = id.clone();
    let mark = id.clone();
    SwipeActionRow::new(
        format!("swipe-{id}"),
        &book.title,
        swipe_state,
        move |s: &mut State| s.swipe_state(&row_id),
        item,
    )
    .leading(if book.ebook_only {
        SwipeAction::new(
            "read",
            crate::t!("book.swipe_read"),
            move |s: &mut State| s.row_action = Some(RowAction::Read(play.clone())),
        )
        .icon(&hobel_icons::BOOK_OPEN)
    } else {
        SwipeAction::new(
            "play",
            crate::t!("book.swipe_play"),
            move |s: &mut State| s.row_action = Some(RowAction::Play(play.clone())),
        )
        .icon(&glyphs::PLAY)
    })
    .trailing(
        SwipeAction::new(
            "bookmark",
            crate::t!("book.swipe_clip"),
            move |s: &mut State| s.row_action = Some(RowAction::Bookmark(mark.clone())),
        )
        .icon(&hobel_icons::BOOKMARK),
    )
    .build(k)
    .test_id(format!("swipe-{}", book.id))
}

pub fn outlined_icon_button(
    key: &str,
    label: &str,
    symbol: &'static Icon,
    k: &Kit,
    f: impl Fn(&mut State, &mut hobel::Tx) + 'static,
) -> El {
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .size(44.0, 44.0)
                .center()
                .radius(999.0)
                .role("button")
                .label(label)
                .cursor(Cursor::Pointer)
                .child(
                    row()
                        .size(34.0, 34.0)
                        .center()
                        .radius(999.0)
                        .border(1.5, k.c.border_strong)
                        .a11y_hidden()
                        .child(icon(symbol, 15.0).color(k.c.text_base)),
                )
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
}

pub fn outlined_play_button(
    key: &str,
    playing: bool,
    k: &Kit,
    f: impl Fn(&mut State, &mut hobel::Tx) + 'static,
) -> El {
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .size(44.0, 44.0)
                .center()
                .radius(999.0)
                .role("button")
                .label(if playing {
                    crate::t!("app.pause")
                } else {
                    crate::t!("app.play")
                })
                .cursor(Cursor::Pointer)
                .child(
                    row()
                        .size(34.0, 34.0)
                        .center()
                        .radius(999.0)
                        .border(
                            1.5,
                            if playing {
                                k.c.bg_accent
                            } else {
                                k.c.border_strong
                            },
                        )
                        .fill(if playing {
                            k.c.bg_accent.alpha(0.18)
                        } else {
                            Color::TRANSPARENT
                        })
                        .a11y_hidden()
                        .child(
                            icon(
                                if playing {
                                    &glyphs::PAUSE
                                } else {
                                    &glyphs::PLAY
                                },
                                15.0,
                            )
                            .color(if playing {
                                k.c.text_accent
                            } else {
                                k.c.text_base
                            }),
                        ),
                )
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
}

pub fn nav_card_row(
    key: &str,
    title: impl Into<String>,
    subtitle: Option<String>,
    symbol: &'static Icon,
    k: &Kit,
    f: impl Fn(&mut State) + 'static,
) -> El {
    let title = title.into();
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .w_full()
                .min_h(58.0)
                .px(16.0)
                .py(12.0)
                .gap(14.0)
                .center_y()
                .radius(14.0)
                .continuous_corners()
                .fill(k.c.layer_01)
                .role("button")
                .label(title.clone())
                .cursor(Cursor::Pointer)
                .child(icon(symbol, 21.0).color(k.c.text_base).a11y_hidden())
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(title)
                                .font(ts(15.5, 600.0).leading(20.0))
                                .color(k.c.text_base)
                                .reflow()
                                .a11y_hidden(),
                        )
                        .children(subtitle.map(|sub| {
                            text(sub)
                                .font(ts(12.5, 450.0).leading(16.0))
                                .color(k.c.text_muted)
                                .reflow()
                                .a11y_hidden()
                        })),
                )
                .child(
                    icon(&hobel_icons::CHEVRON_RIGHT, 17.0)
                        .color(k.c.icon_muted)
                        .a11y_hidden(),
                )
                .on_press(f),
        ),
        2.0,
        -2.0,
    )
}
