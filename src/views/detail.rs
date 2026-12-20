use hobel::{Align, Color, Cursor, El, GrowthSpec, col, el, icon, row, text};
use hobel_kit::{EmptyState, Kit};

use super::glyphs;
use super::{margins, viewport};
use crate::State;
use crate::model::{
    Book, CollectionKind, Contributor, Route, SeriesEntry, fmt_duration_short, fmt_hms,
};
use crate::sources::SourceKind;
use crate::state::ActiveDialog;
use crate::state::download_manager::DownloadStatus;
use crate::theme::{
    Leading, Reflow, body, book_accent, cover_art, glass, hairline, heading, numbers, ts,
};

pub fn render(s: &State, id: &str, k: &Kit, width: f32, top_inset: f32, bottom_pad: f32) -> El {
    let Some(book) = s.book(id) else {
        return EmptyState::new(crate::t!("book.not_found")).build(k);
    };
    let pad = margins(width);
    let compact = width < 640.0;
    let pixels = s.cover(id);
    let cover_size = if compact { 200.0 } else { 240.0 };
    let (grad_top, grad_bottom) = book_accent(book, pixels, k);
    let link_blue = k.c.border_active;

    let is_active = s.is_loaded(&book.id);
    let playing = is_active && s.player.is_playing();
    let position = if is_active {
        s.player.position()
    } else {
        book.position
    };

    let play_label = if s.play_loading.as_deref() == Some(id) {
        crate::t!("book.opening")
    } else if playing {
        crate::t!("app.pause")
    } else if position > 0.0 && !book.finished {
        crate::t!("book.continue_listening")
    } else if book.finished {
        crate::t!("book.listen_again")
    } else {
        crate::t!("app.play")
    };

    let play_bg = if k.dark { Color::WHITE } else { k.c.text_base };
    let play_fg = if k.dark { k.c.bg_base } else { Color::WHITE };
    let id_owned = book.id.clone();

    let play_btn = k.focus_ring(
        k.interactive(
            row()
                .key("detail-play")
                .w_full()
                .min_h(52.0)
                .px(20.0)
                .gap(10.0)
                .center()
                .radius(999.0)
                .fill(play_bg)
                .role("button")
                .label(play_label)
                .cursor(Cursor::Pointer)
                .child(
                    icon(
                        if playing {
                            &glyphs::PAUSE
                        } else {
                            &glyphs::PLAY
                        },
                        19.0,
                    )
                    .color(play_fg)
                    .a11y_hidden(),
                )
                .child(
                    text(play_label)
                        .font(ts(16.0, 700.0).leading(20.0))
                        .color(play_fg)
                        .reflow()
                        .a11y_hidden(),
                )
                .on_press_tx(move |s: &mut State, tx| {
                    if s.is_loaded(&id_owned) && s.player.is_playing() {
                        s.toggle_play(tx);
                    } else {
                        s.play_book(&id_owned, None, tx);
                    }
                }),
        ),
        2.0,
        2.0,
    );

    let read_btn = book.has_readable_ebook().then(|| {
        let fmt_label = book
            .ebook_format_parsed()
            .map(|f| f.label())
            .unwrap_or_default();
        let read_label = if book.ebook_only {
            if book.finished {
                crate::t!("book.read_again").to_string()
            } else if book.reading_in_progress() {
                crate::t!("book.continue_reading").to_string()
            } else {
                crate::t!("book.read").to_string()
            }
        } else if book.reading_in_progress() {
            crate::tf!("book.continue_reading_format", "format" => fmt_label)
        } else {
            crate::tf!("book.read_format", "format" => fmt_label)
        };
        let read_id = book.id.clone();
        if book.ebook_only {
            k.focus_ring(
                k.interactive(
                    row()
                        .key("detail-read")
                        .w_full()
                        .min_h(52.0)
                        .px(20.0)
                        .gap(10.0)
                        .center()
                        .radius(999.0)
                        .fill(play_bg)
                        .role("button")
                        .label(read_label.clone())
                        .cursor(Cursor::Pointer)
                        .child(
                            icon(&hobel_icons::BOOK_OPEN, 19.0)
                                .color(play_fg)
                                .a11y_hidden(),
                        )
                        .child(
                            text(read_label)
                                .font(ts(16.0, 700.0).leading(20.0))
                                .color(play_fg)
                                .reflow()
                                .a11y_hidden(),
                        )
                        .on_press_tx(move |s: &mut State, tx| s.open_reader(read_id.clone(), tx)),
                ),
                2.0,
                2.0,
            )
        } else {
            outlined_action_pill(
                "detail-read",
                &read_label,
                Some(&hobel_icons::BOOK_OPEN),
                k,
                move |s, tx| s.open_reader(read_id.clone(), tx),
            )
        }
    });

    let library_id = book.id.clone();
    let library_btn = outlined_action_pill(
        "detail-show-library",
        crate::t!("book.show_in_library"),
        Some(&hobel_icons::LIBRARY),
        k,
        move |s, _| s.show_in_library(&library_id),
    );

    let download_btn = download_pill(s, &book.id, k);

    let actions_stack = col()
        .w_full()
        .gap(10.0)
        .children((!book.ebook_only).then_some(play_btn))
        .children(read_btn)
        .children(download_btn)
        .child(library_btn);

    let mut sub_meta = Vec::new();
    if book.ebook_only {
        match book.ebook_format_parsed() {
            Some(fmt) if fmt.is_supported() => {
                sub_meta.push(crate::tf!("book.ebook_only_format", "format" => fmt.label()));
            }
            Some(fmt) => {
                sub_meta.push(crate::tf!(
                    "book.ebook_only_unsupported",
                    "format" => fmt.label()
                ));
            }
            None => sub_meta.push(crate::t!("book.ebook_only").to_string()),
        }
        if book.ebook_progress > 0.0 && !book.finished {
            let pct = (book.ebook_progress * 100.0).round() as u32;
            sub_meta.push(crate::tf!("book.read_percent", "percent" => pct));
        }
    } else {
        sub_meta.push(
            if book.is_episode() {
                crate::t!("podcast.episode")
            } else {
                crate::t!("book.audiobook")
            }
            .to_string(),
        );
        if let Some(fmt) = book.ebook_format_parsed() {
            sub_meta.push(crate::tf!("book.companion_ebook_hint", "format" => fmt.label()));
        }
    }
    if book.duration > 0.0 {
        sub_meta.push(fmt_duration_short(book.duration));
    }
    if !book.year.is_empty() {
        sub_meta.push(book.year.clone());
    }
    let meta_line = sub_meta.join(" · ");
    let source_pill = (!book.source_name.is_empty()).then(|| {
        let sym = match book.source_kind {
            SourceKind::Local => &hobel_icons::FOLDER,
            SourceKind::Server => &hobel_icons::SERVER,
            SourceKind::Demo => &hobel_icons::BOOK_HEADPHONES,
        };
        let label = match book.source_kind {
            SourceKind::Local => crate::tf!("book.local_source", "name" => book.source_name),
            SourceKind::Server => book.source_name.clone(),
            SourceKind::Demo => crate::t!("book.demo_library").into(),
        };
        row()
            .key("detail-source-pill")
            .px(10.0)
            .py(4.0)
            .gap(6.0)
            .center_y()
            .radius(999.0)
            .fill(glass(k.c.layer_02.alpha(0.85), k.c.layer_02))
            .child(icon(sym, 12.0).color(k.c.text_accent).a11y_hidden())
            .child(
                text(label)
                    .font(ts(11.5, 600.0).leading(15.0))
                    .color(k.c.text_muted),
            )
    });

    let authors = book.author_entries();
    let narrators = book.narrator_entries();
    let credits = (!authors.is_empty() || !narrators.is_empty()).then(|| {
        let author = (!authors.is_empty()).then(|| {
            credit_links(
                crate::t!("book.by_upper"),
                "detail-author-link",
                &authors,
                link_blue,
                k,
                State::open_author,
            )
        });
        let narrator = (!narrators.is_empty()).then(|| {
            credit_links(
                crate::t!("book.narrated_by_upper"),
                "detail-narrator-link",
                &narrators,
                link_blue,
                k,
                State::open_narrator,
            )
        });
        let mut r = row().w_full().max_w(460.0).items_start().gap(12.0).py(4.0);
        if let Some(a) = author {
            r = r.child(a);
            if narrator.is_some() {
                r = r.child(
                    el().w(1.0)
                        .h(34.0)
                        .self_center()
                        .fill(k.c.border_muted)
                        .a11y_hidden(),
                );
            }
        }
        if let Some(n) = narrator {
            r = r.child(n);
        }
        r
    });
    let series_entries = book.series_entries_resolved();

    let cover = cover_art(book, pixels, cover_size, k)
        .matched(format!("cover-{id}"))
        .matched_in_place();

    let _ = top_inset;
    let hero_top_pad = if compact { 16.0 } else { 24.0 };
    let hero = if compact {
        let mut info = col().w_full().items_center().gap(6.0);
        info = info.child(
            heading(book.title.clone(), 24.0, k)
                .w_full()
                .align(Align::Center),
        );
        if let Some(links) = series_links(&series_entries, true, link_blue, k) {
            info = info.child(links);
        }
        if !meta_line.is_empty() {
            info = info.child(
                text(meta_line)
                    .font(ts(14.0, 450.0).leading(19.0))
                    .color(k.c.text_muted)
                    .w_full()
                    .wrap()
                    .align(Align::Center),
            );
        }
        if let Some(pill) = source_pill {
            info = info.child(pill);
        }
        if let Some(c) = credits {
            info = info.child(c);
        }
        col()
            .w_full()
            .pt(hero_top_pad)
            .pb(20.0)
            .px(pad)
            .gap(18.0)
            .items_center()
            .gradient(grad_top, grad_bottom)
            .child(cover)
            .child(info)
            .child(actions_stack)
    } else {
        let mut info = col().grow(1.0).min_w(0.0).gap(8.0);
        info = info.child(heading(book.title.clone(), 34.0, k));
        if let Some(links) = series_links(&series_entries, false, link_blue, k) {
            info = info.child(links);
        }
        if !meta_line.is_empty() {
            info = info.child(
                text(meta_line)
                    .font(ts(14.0, 450.0).leading(20.0))
                    .color(k.c.text_muted)
                    .wrap(),
            );
        }
        if let Some(pill) = source_pill {
            info = info.child(row().child(pill));
        }
        if let Some(c) = credits {
            info = info.child(c);
        }
        info = info.child(col().w_full().max_w(360.0).pt(8.0).child(actions_stack));
        col()
            .w_full()
            .pt(hero_top_pad)
            .pb(32.0)
            .px(pad)
            .gradient(grad_top, grad_bottom)
            .child(
                row()
                    .w_full()
                    .max_w(960.0)
                    .items_center()
                    .gap(32.0)
                    .child(cover)
                    .child(info),
            )
    };

    let long_desc = book.description.chars().count() > 160;
    let desc_text = if book.description.is_empty() {
        body(crate::t!("book.no_description"), k)
    } else {
        let mut t = body(&book.description, k);
        if long_desc && !s.detail_desc_expanded {
            t = t.max_lines(4);
        }
        t
    };

    let mut about = col()
        .w_full()
        .max_w(780.0)
        .gap(10.0)
        .child(heading(crate::t!("book.description"), 20.0, k))
        .child(desc_text);

    if long_desc {
        let expanded = s.detail_desc_expanded;
        about = about.child(
            k.focus_ring(
                k.interactive(
                    row()
                        .key("detail-desc-toggle")
                        .min_h(44.0)
                        .min_w(44.0)
                        .gap(6.0)
                        .center_y()
                        .radius(8.0)
                        .role("button")
                        .label(if expanded {
                            crate::t!("book.show_less")
                        } else {
                            crate::t!("book.show_more")
                        })
                        .cursor(Cursor::Pointer)
                        .child(
                            text(if expanded {
                                crate::t!("book.show_less")
                            } else {
                                crate::t!("book.show_more")
                            })
                            .font(ts(14.5, 700.0).leading(19.0))
                            .color(k.c.text_base)
                            .a11y_hidden(),
                        )
                        .child(
                            icon(
                                if expanded {
                                    &hobel_icons::CHEVRON_UP
                                } else {
                                    &hobel_icons::CHEVRON_DOWN
                                },
                                16.0,
                            )
                            .color(k.c.text_base)
                            .a11y_hidden(),
                        )
                        .on_press(|s: &mut State| s.detail_desc_expanded = !s.detail_desc_expanded),
                ),
                2.0,
                -2.0,
            ),
        );
    }

    let genres = book.genre_entries();
    if !genres.is_empty() {
        about = about.child(row().w_full().pt(6.0).gap(8.0).flex_wrap().children(
            genres.into_iter().enumerate().map(|(i, g)| {
                k.focus_ring(
                    k.interactive(
                        row()
                            .key(format!("detail-genre-{i}"))
                            .min_w(44.0)
                            .min_h(44.0)
                            .px(14.0)
                            .center()
                            .radius(10.0)
                            .border(1.25, k.c.border_strong)
                            .role("button")
                            .label(g.clone())
                            .cursor(Cursor::Pointer)
                            .child(
                                text(g.clone())
                                    .font(ts(14.0, 650.0).leading(18.0))
                                    .color(k.c.text_base)
                                    .a11y_hidden(),
                            )
                            .on_press(move |s: &mut State| {
                                s.open_route(Route::Collection(CollectionKind::Genre(g.clone())));
                            }),
                    ),
                    2.0,
                    -2.0,
                )
            }),
        ));
    }

    let chapters = col()
        .w_full()
        .max_w(960.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(heading(crate::t!("book.chapters"), 20.0, k))
                .children(
                    (book.chapter_count > 0)
                        .then(|| numbers(book.chapter_count.to_string(), k.c.text_muted, 13.0)),
                ),
        )
        .child(if s.detail_loading.as_deref() == Some(id) {
            body(crate::t!("book.loading_chapters"), k)
                .role("status")
                .label(crate::t!("book.loading_chapters_a11y"))
        } else if book.chapters.is_empty() {
            body(crate::t!("book.no_chapters"), k)
        } else {
            chapter_rows(book, k, false)
        });

    viewport(
        "book-detail",
        col().w_full().child(hero).child(
            col()
                .w_full()
                .px(pad)
                .pt(8.0)
                .pb(bottom_pad)
                .gap(26.0)
                .child(about)
                .children((!book.ebook_only).then_some(chapters)),
        ),
    )
}

/// A credit label over a person's name; the name opens their books. The name keeps a
/// compact 24 pt box so author and narrator line up, and takes presses as a 44 pt target.
fn credit(
    label: &str,
    key: &str,
    name: &str,
    color: Color,
    k: &Kit,
    open: impl Fn(&mut State) + 'static,
) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .gap(4.0)
        .child(
            text(label.to_string())
                .font(ts(11.5, 650.0).leading(15.0).tracking(0.6))
                .color(k.c.text_muted)
                .a11y_hidden(),
        )
        .child(
            k.focus_ring(
                k.interactive(
                    row()
                        .key(key)
                        .w_full()
                        .min_w(44.0)
                        .min_h(24.0)
                        .px(8.0)
                        .py(2.0)
                        .center()
                        .radius(8.0)
                        .hit_outset_sides(0.0, 10.0, 0.0, 10.0)
                        .role("link")
                        .label(name.to_string())
                        .cursor(Cursor::Pointer)
                        .child(
                            text(name.to_string())
                                .font(ts(15.5, 650.0).leading(20.0))
                                .color(color)
                                .align(Align::Center)
                                .w_full()
                                .min_w(0.0)
                                .wrap()
                                .max_lines(3)
                                .a11y_hidden(),
                        )
                        .on_press(open),
                ),
                2.0,
                -2.0,
            ),
        )
}

fn credit_links(
    label: &str,
    base_key: &str,
    entries: &[Contributor],
    color: Color,
    k: &Kit,
    open: fn(&mut State, String),
) -> El {
    if entries.len() == 1 {
        let name = entries[0].name.clone();
        return credit(label, base_key, &entries[0].name, color, k, move |s| {
            open(s, name.clone())
        });
    }
    let links = entries.iter().enumerate().map(|(i, entry)| {
        let key = if i == 0 {
            base_key.to_owned()
        } else {
            format!("{base_key}-{i}")
        };
        let name = entry.name.clone();
        let label_name = name.clone();
        k.focus_ring(
            k.interactive(
                row()
                    .key(key)
                    .min_w(44.0)
                    .min_h(44.0)
                    .px(10.0)
                    .py(6.0)
                    .center()
                    .radius(8.0)
                    .role("link")
                    .label(label_name.clone())
                    .cursor(Cursor::Pointer)
                    .child(
                        text(label_name)
                            .font(ts(15.5, 650.0).leading(20.0))
                            .color(color)
                            .align(Align::Center)
                            .wrap()
                            .max_lines(2)
                            .a11y_hidden(),
                    )
                    .on_press(move |s: &mut State| open(s, name.clone())),
            ),
            2.0,
            -2.0,
        )
    });
    col()
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .gap(4.0)
        .child(
            text(label.to_string())
                .font(ts(11.5, 650.0).leading(15.0).tracking(0.6))
                .color(k.c.text_muted)
                .a11y_hidden(),
        )
        .child(row().w_full().center().flex_wrap().gap(6.0).children(links))
}

fn series_links(entries: &[SeriesEntry], centered: bool, color: Color, k: &Kit) -> Option<El> {
    if entries.is_empty() {
        return None;
    }
    let font_size = if centered { 16.0 } else { 17.0 };
    let mut list = row().w_full().flex_wrap().gap(6.0);
    if centered {
        list = list.center();
    } else {
        list = list.items_center();
    }
    Some(list.children(entries.iter().enumerate().map(|(i, entry)| {
        let label = entry.display_label();
        let target = entry.name.clone();
        k.focus_ring(
            k.interactive(
                row()
                    .key(format!("detail-series-{i}"))
                    .min_w(44.0)
                    .min_h(44.0)
                    .px(10.0)
                    .py(6.0)
                    .center()
                    .radius(8.0)
                    .role("link")
                    .label(label.clone())
                    .cursor(Cursor::Pointer)
                    .child(
                        text(label)
                            .font(ts(font_size, 600.0).leading(21.0))
                            .color(color)
                            .wrap()
                            .max_lines(2)
                            .a11y_hidden(),
                    )
                    .on_press(move |s: &mut State| {
                        s.open_route(Route::Collection(CollectionKind::Series(target.clone())));
                    }),
            ),
            2.0,
            -2.0,
        )
    })))
}

fn outlined_action_pill(
    key: &str,
    label: &str,
    symbol: Option<&'static hobel::Icon>,
    k: &Kit,
    f: impl Fn(&mut State, &mut hobel::Tx) + 'static,
) -> El {
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .w_full()
                .min_h(52.0)
                .px(20.0)
                .gap(10.0)
                .center()
                .radius(999.0)
                .border(1.25, k.c.border_strong)
                .role("button")
                .label(label)
                .cursor(Cursor::Pointer)
                .children(symbol.map(|sym| icon(sym, 18.0).color(k.c.text_base).a11y_hidden()))
                .child(
                    text(label.to_string())
                        .font(ts(15.5, 700.0).leading(20.0))
                        .color(k.c.text_base)
                        .reflow()
                        .a11y_hidden(),
                )
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
}

pub(super) fn chapter_rows(book: &Book, k: &Kit, from_player: bool) -> El {
    let id = book.id.clone();
    let target = id.clone();
    let k = k.clone();
    col()
        .key("chapter-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            book.chapters.len(),
            52.0,
            move |s: &State, i| {
                format!(
                    "chapter-{}",
                    if from_player {
                        s.player.book()
                    } else {
                        s.book(&id)
                    }
                    .expect("book")
                    .chapters[i]
                        .id
                )
                .into()
            },
            move |s: &State, i| {
                let book = if from_player {
                    s.player.book()
                } else {
                    s.book(&target)
                }
                .expect("book");
                let chapter = &book.chapters[i];
                let active = s.is_loaded(&book.id) && s.player.chapter_index() == Some(i);
                let id = target.clone();
                let title = chapter.title.clone();
                let position = chapter.start;
                let last = i + 1 == book.chapters.len();

                let stamp = numbers(
                    fmt_hms_padded(chapter.start),
                    if active {
                        k.c.text_accent
                    } else {
                        k.c.text_accent.alpha(0.75)
                    },
                    12.0,
                )
                .w(64.0)
                .a11y_hidden();

                let display = row()
                    .key(format!("jump-chapter-{i}"))
                    .test_id(format!("jump-chapter-{i}"))
                    .w_full()
                    .min_h(51.5)
                    .px(8.0)
                    .gap(12.0)
                    .center_y()
                    .radius(10.0)
                    .role("button")
                    .label(crate::tf!("book.chapter_label", "number" => i + 1, "title" => title))
                    .cursor(Cursor::Pointer)
                    .child(stamp)
                    .child(
                        text(title)
                            .font(if active {
                                ts(15.0, 650.0).leading(20.0)
                            } else {
                                ts(15.0, 450.0).leading(20.0)
                            })
                            .color(if active {
                                k.c.text_base
                            } else {
                                k.c.text_base.alpha(0.88)
                            })
                            .grow(1.0)
                            .min_w(0.0)
                            .reflow()
                            .a11y_hidden(),
                    )
                    .children(active.then(|| {
                        icon(&glyphs::PLAY, 14.0)
                            .color(k.c.text_accent)
                            .a11y_hidden()
                    }))
                    .child(
                        numbers(fmt_hms(chapter.end - chapter.start), k.c.text_muted, 12.0)
                            .a11y_hidden(),
                    )
                    .on_press_tx(move |s: &mut State, tx| {
                        if from_player {
                            s.player.jump_to_chapter(i);
                            s.playback_changed(tx);
                        } else {
                            s.play_book(&id, Some(position), tx);
                        }
                    });

                let row_el = k.focus_ring(
                    k.interactive(if active {
                        display.fill(k.c.text_accent.alpha(if k.dark { 0.12 } else { 0.10 }))
                    } else {
                        display
                    }),
                    2.0,
                    -2.0,
                );

                if last {
                    row_el
                } else {
                    col().w_full().child(row_el).child(hairline(&k))
                }
            },
        )
}

fn fmt_hms_padded(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    format!("{h:02}:{m:02}:{s:02}")
}

/// The book page's download control: start, live progress with explicit Cancel, Retry on
/// failure, or Downloaded with explicit Manage. `None` for books already on the device.
fn download_pill(s: &State, id: &str, k: &Kit) -> Option<El> {
    let id = id.to_owned();
    match s.download_status(&id) {
        DownloadStatus::Unavailable => None,
        DownloadStatus::NotDownloaded => Some(outlined_action_pill(
            "detail-download",
            crate::t!("download.download"),
            Some(&hobel_icons::DOWNLOAD),
            k,
            move |s, tx| s.download_book(id.clone(), tx),
        )),
        DownloadStatus::Preparing => Some(download_status_pill(
            &id,
            crate::t!("download.preparing").to_owned(),
            &hobel_icons::CLOUD_DOWNLOAD,
            false,
            k,
        )),
        DownloadStatus::Queued => Some(download_status_pill(
            &id,
            crate::t!("download.queued").to_owned(),
            &hobel_icons::CLOUD_DOWNLOAD,
            false,
            k,
        )),
        DownloadStatus::WaitingForWifi => Some(download_status_pill(
            &id,
            crate::t!("download.waiting_wifi").to_owned(),
            &hobel_icons::CLOUD_OFF,
            false,
            k,
        )),
        DownloadStatus::Downloading(share) => {
            let label = match share {
                Some(share) => crate::tf!(
                    "download.downloading",
                    "percent" => (share * 100.0).clamp(0.0, 100.0).round() as u32
                ),
                None => crate::t!("download.downloading_unknown").to_owned(),
            };
            Some(download_status_pill(
                &id,
                label,
                &hobel_icons::CLOUD_DOWNLOAD,
                false,
                k,
            ))
        }
        DownloadStatus::Failed => Some(download_status_pill(
            &id,
            crate::t!("download.failed").to_owned(),
            &hobel_icons::CLOUD_OFF,
            true,
            k,
        )),
        DownloadStatus::Downloaded => {
            let manage_id = id.clone();
            Some(
                row()
                    .w_full()
                    .min_h(52.0)
                    .px(16.0)
                    .gap(10.0)
                    .center_y()
                    .radius(999.0)
                    .border(1.25, k.c.border_strong)
                    .child(
                        icon(&hobel_icons::CHECK_CIRCLE_2, 18.0)
                            .color(k.c.text_accent)
                            .a11y_hidden(),
                    )
                    .child(
                        text(crate::t!("download.downloaded"))
                            .font(ts(15.0, 650.0).leading(20.0))
                            .color(k.c.text_base)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    )
                    .child(pill_chip_action(
                        "detail-download",
                        crate::t!("download.manage"),
                        crate::t!("download.manage"),
                        k,
                        move |s, _| {
                            s.active_dialog = Some(ActiveDialog::BookMenu(manage_id.clone()))
                        },
                    )),
            )
        }
    }
}

fn download_status_pill(
    id: &str,
    status_label: String,
    symbol: &'static hobel::Icon,
    failed: bool,
    k: &Kit,
) -> El {
    let cancel_id = id.to_owned();
    let retry_id = id.to_owned();
    let mut bar = row()
        .w_full()
        .min_h(52.0)
        .px(16.0)
        .py(4.0)
        .gap(8.0)
        .center_y()
        .radius(999.0)
        .border(1.25, k.c.border_strong)
        .child(icon(symbol, 18.0).color(k.c.text_base).a11y_hidden())
        .child(
            text(status_label)
                .role("status")
                .font(ts(14.5, 650.0).leading(19.0))
                .font_features([(*b"tnum", 1)])
                .color(k.c.text_base)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );
    if failed {
        bar = bar.child(pill_chip_action(
            "detail-download-retry",
            crate::t!("download.retry"),
            crate::t!("download.retry"),
            k,
            move |s, tx| s.retry_download(&retry_id, tx),
        ));
    }
    bar.child(pill_chip_action(
        "detail-download-cancel",
        crate::t!("app.cancel"),
        crate::t!("download.cancel"),
        k,
        move |s, tx| s.remove_download(&cancel_id, tx),
    ))
}

fn pill_chip_action(
    key: &str,
    visible_label: &str,
    a11y_label: &str,
    k: &Kit,
    f: impl Fn(&mut State, &mut hobel::Tx) + 'static,
) -> El {
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .min_h(44.0)
                .min_w(44.0)
                .px(12.0)
                .center()
                .radius(999.0)
                .fill(k.c.layer_02)
                .role("button")
                .label(a11y_label)
                .cursor(Cursor::Pointer)
                .child(
                    text(visible_label.to_string())
                        .font(ts(13.5, 650.0).leading(17.0))
                        .color(k.c.text_base)
                        .a11y_hidden(),
                )
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
}
