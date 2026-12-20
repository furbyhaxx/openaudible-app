use hobel::{Color, Cursor, El, Tx, col, el, icon, row, text};
use hobel_kit::Kit;

use crate::State;
use crate::model::{Book, fmt_hms};
use crate::state::PlayerPanel;
use crate::theme::{Leading, Reflow, body, cover_art, heading, numbers, ts};

pub fn render_chapters_queue(
    s: &State,
    book: &Book,
    k: &Kit,
    top_inset: f32,
    bottom_inset: f32,
) -> El {
    let blue = k.c.border_active;
    let is_chapters = s.player_panel == PlayerPanel::Chapters;

    let top = row()
        .w_full()
        .center_y()
        .gap(12.0)
        .child(
            k.focus_ring(
                k.interactive(
                    row()
                        .key("panel-done")
                        .size(44.0, 44.0)
                        .center()
                        .radius(999.0)
                        .role("button")
                        .label(if is_chapters {
                            crate::t!("player.close_chapters")
                        } else {
                            crate::t!("player.close_up_next")
                        })
                        .cursor(Cursor::Pointer)
                        .child(
                            icon(&hobel_icons::X, 22.0)
                                .color(k.c.text_base)
                                .a11y_hidden(),
                        )
                        .on_press_tx(|s: &mut State, tx| s.set_player_panel(PlayerPanel::Main, tx)),
                ),
                2.0,
                -2.0,
            ),
        )
        .child(
            text(book.title.clone())
                .font(ts(16.0, 700.0).leading(20.0))
                .color(k.c.text_base)
                .grow(1.0)
                .reflow(),
        );

    let tabs = row()
        .w_full()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_muted)
        .role("tablist")
        .label(crate::t!("player.chapters_and_queue"))
        .child(dual_tab(
            "tab-chapters",
            crate::t!("player.chapters"),
            is_chapters,
            blue,
            k,
            |s, tx| s.set_player_panel(PlayerPanel::Chapters, tx),
        ))
        .child(dual_tab(
            "tab-up-next",
            crate::t!("player.up_next"),
            !is_chapters,
            blue,
            k,
            |s, tx| s.set_player_panel(PlayerPanel::UpNext, tx),
        ));

    let body_el = if is_chapters {
        render_chapter_cards(s, book, blue, k)
    } else {
        render_up_next(s, k)
    };

    col()
        .key("player-options")
        .w_full()
        .h_full()
        .min_h(0.0)
        .px(16.0)
        .pt(top_inset + 8.0)
        .pb(bottom_inset + 24.0)
        .gap(14.0)
        .child(top)
        .child(tabs)
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(hobel::ScrollSpec::default())
                .child(body_el),
        )
}

fn render_chapter_cards(s: &State, book: &Book, blue: Color, k: &Kit) -> El {
    if book.chapters.is_empty() {
        return body(crate::t!("book.no_chapters"), k);
    }
    let active_idx = s.player.chapter_index();
    col()
        .key("player-chapter-cards")
        .w_full()
        .gap(8.0)
        .children(book.chapters.iter().enumerate().map(|(i, ch)| {
            let active = active_idx == Some(i);
            let dur = fmt_hms((ch.end - ch.start).max(0.0));
            k.focus_ring(
            k.interactive(
                row()
                    .key(format!("jump-chapter-{i}"))
                    .test_id(format!("jump-chapter-{i}"))
                    .w_full()
                    .min_h(54.0)
                    .pr(16.0)
                    .pl(if active { 0.0 } else { 16.0 })
                    .gap(12.0)
                    .center_y()
                    .radius(12.0)
                    .continuous_corners()
                    .fill(k.c.layer_01)
                    .role("button")
                    .label(crate::tf!("book.chapter_label", "number" => i + 1, "title" => ch.title))
                    .cursor(Cursor::Pointer)
                    .children(
                        active.then(|| el().w(4.0).h(28.0).radius(999.0).fill(blue).a11y_hidden()),
                    )
                    .child(
                        text(ch.title.clone())
                            .font(ts(15.5, if active { 700.0 } else { 550.0 }).leading(20.0))
                            .color(k.c.text_base)
                            .grow(1.0)
                            .min_w(0.0)
                            .reflow()
                            .a11y_hidden(),
                    )
                    .child(numbers(dur, k.c.text_base.alpha(0.85), 14.0).a11y_hidden())
                    .on_press_tx(move |s: &mut State, tx| {
                        s.player.jump_to_chapter(i);
                        s.playback_changed(tx);
                    }),
            ),
            2.0,
            -2.0,
        )
        }))
}

fn render_up_next(s: &State, k: &Kit) -> El {
    let mut out = col().w_full().gap(16.0);

    let queued_books: Vec<&Book> = s.queue.iter().filter_map(|id| s.book(id)).collect();
    let mut queue_col =
        col()
            .w_full()
            .gap(8.0)
            .child(heading(crate::t!("player.playing_next"), 18.0, k));
    if queued_books.is_empty() {
        queue_col = queue_col.child(body(crate::t!("player.queue_empty"), k));
    } else {
        for book in queued_books {
            let play_id = book.id.clone();
            let rem_id = book.id.clone();
            queue_col = queue_col.child(
                row()
                    .key(format!("queue-item-{}", book.id))
                    .w_full()
                    .padding(10.0)
                    .gap(12.0)
                    .center_y()
                    .radius(12.0)
                    .fill(k.c.layer_01)
                    .child(
                        k.focus_ring(
                            k.interactive(
                                row()
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .gap(12.0)
                                    .center_y()
                                    .role("button")
                                    .label(crate::tf!("player.play_title", "title" => book.title))
                                    .cursor(Cursor::Pointer)
                                    .child(cover_art(book, s.cover(&book.id), 48.0, k))
                                    .child(
                                        col()
                                            .grow(1.0)
                                            .min_w(0.0)
                                            .gap(2.0)
                                            .child(
                                                text(book.title.clone())
                                                    .font(ts(14.5, 650.0).leading(19.0))
                                                    .color(k.c.text_base)
                                                    .reflow()
                                                    .a11y_hidden(),
                                            )
                                            .child(
                                                text(crate::tf!("book.by_author", "author" => book.author))
                                                    .font(ts(12.5, 450.0).leading(16.0))
                                                    .color(k.c.text_muted)
                                                    .reflow()
                                                    .a11y_hidden(),
                                            ),
                                    )
                                    .on_press_tx(move |s: &mut State, tx| {
                                        s.play_queued(&play_id, false, tx);
                                        s.set_player_panel(PlayerPanel::Main, tx);
                                    }),
                            ),
                            2.0,
                            -2.0,
                        ),
                    )
                    .child(
                        k.focus_ring(
                            k.interactive(
                                row()
                                    .key(format!("queue-remove-{}", book.id))
                                    .size(44.0, 44.0)
                                    .center()
                                    .radius(999.0)
                                    .role("button")
                                    .label(crate::tf!("player.remove_title_queue", "title" => book.title))
                                    .cursor(Cursor::Pointer)
                                    .child(
                                        icon(&hobel_icons::X, 17.0)
                                            .color(k.c.icon_muted)
                                            .a11y_hidden(),
                                    )
                                    .on_press_tx(move |s: &mut State, tx| {
                                        s.remove_from_queue(&rem_id, tx);
                                    }),
                            ),
                            2.0,
                            -2.0,
                        ),
                    ),
            );
        }
    }
    out = out.child(queue_col);

    let recs = s.recommended_next();
    if !recs.is_empty() {
        let mut rec_col =
            col()
                .w_full()
                .gap(8.0)
                .child(heading(crate::t!("player.recommended_next"), 18.0, k));
        for book in recs {
            let add_id = book.id.clone();
            rec_col = rec_col.child(
                row()
                    .w_full()
                    .padding(10.0)
                    .gap(12.0)
                    .center_y()
                    .radius(12.0)
                    .fill(k.c.layer_01)
                    .child(cover_art(book, s.cover(&book.id), 48.0, k))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(
                                text(book.title.clone())
                                    .font(ts(14.5, 650.0).leading(19.0))
                                    .color(k.c.text_base)
                                    .reflow(),
                            )
                            .child(
                                text(crate::tf!("book.by_author", "author" => book.author))
                                    .font(ts(12.5, 450.0).leading(16.0))
                                    .color(k.c.text_muted)
                                    .reflow(),
                            ),
                    )
                    .child(
                        k.focus_ring(
                            k.interactive(
                                row()
                                    .key(format!("rec-add-{}", book.id))
                                    .size(44.0, 44.0)
                                    .center()
                                    .radius(999.0)
                                    .fill(k.c.layer_02)
                                    .role("button")
                                    .label(crate::tf!("player.queue_title", "title" => book.title))
                                    .cursor(Cursor::Pointer)
                                    .child(
                                        icon(&hobel_icons::PLUS, 18.0)
                                            .color(k.c.text_base)
                                            .a11y_hidden(),
                                    )
                                    .on_press_tx(move |s: &mut State, tx| {
                                        s.add_to_queue(vec![add_id.clone()], tx);
                                    }),
                            ),
                            2.0,
                            -2.0,
                        ),
                    ),
            );
        }
        out = out.child(rec_col);
    }

    out
}

fn dual_tab(
    key: &str,
    label: &str,
    active: bool,
    blue: Color,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    k.focus_ring(
        k.interactive(
            col()
                .key(key)
                .grow(1.0)
                .min_h(46.0)
                .justify_between()
                .items_center()
                .pt(10.0)
                .role("tab")
                .label(label)
                .checked(active)
                .cursor(Cursor::Pointer)
                .child(
                    text(label.to_string())
                        .font(ts(15.5, if active { 700.0 } else { 550.0 }).leading(20.0))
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
                        .fill(if active { blue } else { Color::TRANSPARENT })
                        .a11y_hidden(),
                )
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
}
