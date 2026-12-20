use hobel::{
    Align, Color, Cursor, Cx, El, Link, ScrollSpec, Span, SurfaceFit, Tx, col, el, icon, rich, row,
    rule, text, text_input,
};
use hobel_kit::{Button, ButtonVariant, EmptyState, Kit};

use crate::State;
use crate::model::Book;
use crate::reader::epub::{EpubBlock, TextStyleKind};
use crate::reader::{EbookFormat, ReaderError, ReaderTheme, TocTarget};
use crate::state::{ReaderDoc, ReaderLoadStatus, ReaderPanel};
use crate::theme::{Leading, hairline, heading, ts};
struct ReaderPalette {
    bg: Color,
    surface: Color,
    fg: Color,
    muted: Color,
    border: Color,
    accent: Color,
    bar_bg: Color,
}

fn palette(theme: ReaderTheme, k: &Kit) -> ReaderPalette {
    match theme {
        ReaderTheme::System => ReaderPalette {
            bg: k.c.bg_base,
            surface: k.c.layer_01,
            fg: k.c.text_base,
            muted: k.c.text_muted,
            border: k.c.border_muted,
            accent: k.c.text_accent,
            bar_bg: k.c.layer_02,
        },
        ReaderTheme::Paper => ReaderPalette {
            bg: hobel::color::hex("#FAF8F5").unwrap(),
            surface: hobel::color::hex("#F0ECE3").unwrap(),
            fg: hobel::color::hex("#1D1B18").unwrap(),
            muted: hobel::color::hex("#686259").unwrap(),
            border: hobel::color::hex("#DDD6CA").unwrap(),
            accent: hobel::color::hex("#9A520B").unwrap(),
            bar_bg: hobel::color::hex("#F3EFE7").unwrap(),
        },
        ReaderTheme::Sepia => ReaderPalette {
            bg: hobel::color::hex("#F4ECD8").unwrap(),
            surface: hobel::color::hex("#EAE0C8").unwrap(),
            fg: hobel::color::hex("#3A2E21").unwrap(),
            muted: hobel::color::hex("#6F5E4A").unwrap(),
            border: hobel::color::hex("#D5C7AC").unwrap(),
            accent: hobel::color::hex("#8A4A14").unwrap(),
            bar_bg: hobel::color::hex("#EFE4CD").unwrap(),
        },
        ReaderTheme::Night => ReaderPalette {
            bg: hobel::color::hex("#121417").unwrap(),
            surface: hobel::color::hex("#1B1F25").unwrap(),
            fg: hobel::color::hex("#E6E8EC").unwrap(),
            muted: hobel::color::hex("#9AA1AD").unwrap(),
            border: hobel::color::hex("#2C313B").unwrap(),
            accent: hobel::color::hex("#F5A623").unwrap(),
            bar_bg: hobel::color::hex("#171A1F").unwrap(),
        },
    }
}

pub fn render(s: &State, id: &str, k: &Kit, cx: &Cx<State>, has_player: bool) -> El {
    let Some(book) = s.book(id) else {
        return EmptyState::new(crate::t!("book.not_found")).build(k);
    };
    let (win_w, win_h) = cx.window_size();
    let [top_inset, right_inset, bottom_inset, left_inset] = cx.safe_area();
    let usable_w = (win_w - left_inset - right_inset).max(240.0);
    let mini_h = if has_player { 68.0 } else { 0.0 };
    let usable_h = (win_h - top_inset - bottom_inset - mini_h).max(200.0);
    let compact = usable_w < 640.0;
    let pal = palette(s.reader_prefs.theme, k);

    let top_bar = render_top_bar(s, book, &pal, k, top_inset, left_inset, right_inset);
    let body = match &s.reader.status {
        ReaderLoadStatus::Idle | ReaderLoadStatus::Loading => col()
            .key("reader-loading")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .center()
            .gap(10.0)
            .padding(24.0)
            .child(
                icon(&hobel_icons::BOOK_OPEN, 32.0)
                    .color(pal.muted)
                    .a11y_hidden(),
            )
            .child(
                text(crate::t!("reader.loading"))
                    .font(ts(15.5, 500.0).leading(21.0))
                    .color(pal.muted),
            ),
        ReaderLoadStatus::Error(err) => render_error(book, err, &pal, k),
        ReaderLoadStatus::Ready => match &s.reader.doc {
            Some(ReaderDoc::Epub(doc)) => {
                render_epub(s, doc.spine_len(), &pal, k, usable_w, compact)
            }
            Some(ReaderDoc::Pdf(_)) | Some(ReaderDoc::Comic(_)) => {
                render_paginated(s, &pal, k, usable_w, usable_h)
            }
            None => el().grow(1.0),
        },
    };

    let footer = if matches!(s.reader.status, ReaderLoadStatus::Ready) && s.reader.controls_visible
    {
        Some(render_footer(
            s,
            book,
            &pal,
            k,
            if has_player { 0.0 } else { bottom_inset },
        ))
    } else {
        None
    };

    let mut root = col()
        .key(format!("reader-screen-{}", book.id))
        .w_full()
        .h_full()
        .min_h(0.0)
        .fill(pal.bg)
        .child(top_bar)
        .child(body)
        .children(footer);

    if s.reader.panel != ReaderPanel::None {
        root = root.child(render_panel_overlay(s, &pal, k, usable_w, usable_h));
    }

    root
}

fn render_top_bar(
    s: &State,
    book: &Book,
    pal: &ReaderPalette,
    k: &Kit,
    top_inset: f32,
    left_inset: f32,
    right_inset: f32,
) -> El {
    let format_badge = s.reader.format.as_ref().map(|f| f.label());
    let subtitle = match &s.reader.doc {
        Some(ReaderDoc::Epub(doc)) => {
            let cur = s.reader.spine_index + 1;
            let total = doc.spine_len().max(1);
            let ch_title = s
                .reader
                .current_chapter
                .as_ref()
                .map(|c| c.title.as_str())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| doc.chapter_title(s.reader.spine_index));
            if ch_title.is_empty() {
                crate::tf!("reader.chapter_of", "current" => cur, "total" => total)
            } else {
                format!(
                    "{} · {}",
                    ch_title,
                    crate::tf!("reader.chapter_of", "current" => cur, "total" => total)
                )
            }
        }
        Some(ReaderDoc::Pdf(_)) | Some(ReaderDoc::Comic(_)) => {
            let page = s.reader.page_index + 1;
            let total = s.reader.total_pages.max(1);
            crate::tf!("reader.page_of", "page" => page, "total" => total)
        }
        None => format_badge.clone().unwrap_or_default(),
    };

    let mut actions = row().center_y().gap(2.0);
    if matches!(s.reader.status, ReaderLoadStatus::Ready) {
        let is_epub = matches!(s.reader.doc, Some(ReaderDoc::Epub(_)));
        let is_paginated = matches!(s.reader.doc, Some(ReaderDoc::Pdf(_) | ReaderDoc::Comic(_)));

        if !s.reader.toc.is_empty() {
            actions = actions.child(reader_icon_btn(
                "reader-toc",
                crate::t!("reader.toc"),
                &hobel_icons::LIST,
                pal.fg,
                k,
                |s, _| s.toggle_reader_panel(ReaderPanel::Toc),
            ));
        }
        if is_epub {
            actions = actions.child(reader_icon_btn(
                "reader-appearance",
                crate::t!("reader.appearance"),
                &hobel_icons::TYPE,
                pal.fg,
                k,
                |s, _| s.toggle_reader_panel(ReaderPanel::Appearance),
            ));
        }
        if is_paginated {
            actions = actions
                .child(reader_icon_btn(
                    "reader-goto",
                    crate::t!("reader.go_to_page"),
                    &hobel_icons::HASH,
                    pal.fg,
                    k,
                    |s, _| s.toggle_reader_panel(ReaderPanel::GoToPage),
                ))
                .child(reader_icon_btn(
                    "reader-zoom-out",
                    crate::t!("reader.zoom_out"),
                    &hobel_icons::ZOOM_OUT,
                    pal.fg,
                    k,
                    |s, _| s.reader_zoom_out(),
                ))
                .child(reader_icon_btn(
                    "reader-zoom-in",
                    crate::t!("reader.zoom_in"),
                    &hobel_icons::ZOOM_IN,
                    pal.fg,
                    k,
                    |s, _| s.reader_zoom_in(),
                ));
        }
    }

    if book.ebook_only {
        let fin_id = book.id.clone();
        let finished = book.finished;
        actions = actions.child(reader_icon_btn(
            "reader-mark-finished",
            if finished {
                crate::t!("reader.mark_unfinished")
            } else {
                crate::t!("reader.mark_finished")
            },
            &hobel_icons::CHECK_CIRCLE_2,
            if finished { pal.accent } else { pal.muted },
            k,
            move |s, tx| s.mark_finished(vec![fin_id.clone()], !finished, tx),
        ));
    }

    col()
        .w_full()
        .fill(pal.bar_bg)
        .pt(top_inset)
        .pl(left_inset)
        .pr(right_inset)
        .child(
            row()
                .w_full()
                .min_h(52.0)
                .px(8.0)
                .gap(8.0)
                .center_y()
                .child(reader_icon_btn(
                    "reader-back",
                    crate::t!("reader.close"),
                    &hobel_icons::ARROW_LEFT,
                    pal.fg,
                    k,
                    |s, tx| s.close_reader(tx),
                ))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            row()
                                .w_full()
                                .center_y()
                                .gap(6.0)
                                .child(
                                    text(book.title.clone())
                                        .font(ts(15.0, 650.0).leading(19.0))
                                        .color(pal.fg)
                                        .truncate()
                                        .grow(1.0)
                                        .min_w(0.0),
                                )
                                .children(format_badge.map(|badge| {
                                    row()
                                        .px(6.0)
                                        .py(2.0)
                                        .radius(6.0)
                                        .fill(pal.surface)
                                        .border(1.0, pal.border)
                                        .child(
                                            text(badge)
                                                .font(ts(10.5, 700.0).leading(13.0))
                                                .color(pal.muted),
                                        )
                                })),
                        )
                        .children((!subtitle.is_empty()).then(|| {
                            text(subtitle)
                                .font(ts(12.0, 450.0).leading(15.0))
                                .color(pal.muted)
                                .truncate()
                        })),
                )
                .child(actions),
        )
        .child(el().w_full().h(1.0).fill(pal.border).a11y_hidden())
}

fn render_error(book: &Book, err: &ReaderError, pal: &ReaderPalette, k: &Kit) -> El {
    let book_id = book.id.clone();
    let is_unsupported = matches!(err, ReaderError::UnsupportedFormat(_));
    let mut card = col()
        .key("reader-error")
        .max_w(440.0)
        .w_full()
        .padding(24.0)
        .gap(12.0)
        .radius(16.0)
        .continuous_corners()
        .fill(pal.surface)
        .border(1.0, pal.border)
        .items_center()
        .child(
            icon(&hobel_icons::BOOK_OPEN, 32.0)
                .color(pal.muted)
                .a11y_hidden(),
        )
        .child(
            text(err.user_message())
                .font(ts(16.0, 600.0).leading(22.0))
                .color(pal.fg)
                .align(Align::Center)
                .wrap(),
        );
    if is_unsupported {
        card = card.child(
            text(crate::t!("reader.unsupported_hint"))
                .font(ts(13.5, 400.0).leading(19.0))
                .color(pal.muted)
                .align(Align::Center)
                .wrap(),
        );
    } else {
        card = card.child(
            Button::new(crate::t!("reader.retry"))
                .variant(ButtonVariant::Neutral)
                .icon(&hobel_icons::REFRESH_CW)
                .on_press_tx(move |s: &mut State, tx| s.open_reader(book_id.clone(), tx))
                .build(k)
                .key("reader-retry"),
        );
    }
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .padding(20.0)
        .child(card)
}

fn render_epub(
    s: &State,
    spine_len: usize,
    pal: &ReaderPalette,
    k: &Kit,
    usable_w: f32,
    compact: bool,
) -> El {
    let scale = s.reader_prefs.font_scale.clamp(0.8, 1.8);
    let h_pad = if compact { 18.0 } else { 36.0 };
    let content_w = (usable_w - 2.0 * h_pad).clamp(220.0, 680.0);

    let Some(chapter) = s.reader.current_chapter.as_ref() else {
        return col().w_full().grow(1.0).min_h(0.0).center().child(
            text(crate::t!("reader.loading"))
                .font(ts(15.0, 500.0).leading(20.0))
                .color(pal.muted),
        );
    };

    let mut column = col()
        .key(format!("reader-epub-ch-{}", chapter.spine_index))
        .w_full()
        .max_w(680.0)
        .gap(14.0 * scale.sqrt())
        .pb(36.0);

    if !chapter.title.is_empty() {
        column = column
            .child(
                text(chapter.title.clone())
                    .font(ts(22.0 * scale, 700.0).leading(29.0 * scale))
                    .color(pal.fg)
                    .wrap(),
            )
            .child(el().w_full().h(1.0).fill(pal.border).a11y_hidden());
    }

    for (block_idx, block) in chapter.blocks.iter().enumerate() {
        column = column.child(render_epub_block(
            s, block_idx, block, scale, pal, content_w,
        ));
    }

    let has_prev = s.reader.spine_index > 0;
    let has_next = s.reader.spine_index + 1 < spine_len;
    let nav_row = row()
        .w_full()
        .pt(16.0)
        .gap(12.0)
        .children(has_prev.then(|| {
            Button::new(crate::t!("reader.prev_chapter"))
                .variant(ButtonVariant::Neutral)
                .icon(&hobel_icons::CHEVRON_LEFT)
                .on_press_tx(|s: &mut State, tx| s.prev_epub_chapter(tx))
                .build(k)
                .key("reader-prev-chapter")
        }))
        .child(el().grow(1.0))
        .children(has_next.then(|| {
            Button::new(crate::t!("reader.next_chapter"))
                .variant(ButtonVariant::Contrast)
                .icon(&hobel_icons::CHEVRON_RIGHT)
                .on_press_tx(|s: &mut State, tx| s.next_epub_chapter(tx))
                .build(k)
                .key("reader-next-chapter")
        }));
    column = column.child(nav_row);

    col()
        .key("reader-epub-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .items_center()
        .px(h_pad)
        .pt(20.0)
        .pb(20.0)
        .child(column)
}

fn render_epub_block(
    s: &State,
    block_idx: usize,
    block: &EpubBlock,
    scale: f32,
    pal: &ReaderPalette,
    content_w: f32,
) -> El {
    match block {
        EpubBlock::Heading {
            level,
            text: body,
            runs,
        } => {
            let base = match level {
                1 => 22.0,
                2 => 19.0,
                3 => 17.5,
                _ => 16.0,
            };
            let style = ts(base * scale, 700.0).leading(base * 1.32 * scale);
            let node = build_styled_text(body, runs, style, pal.fg, pal);
            node.pt(6.0).on_press_tx(move |s: &mut State, tx| {
                s.set_epub_block(block_idx, tx);
            })
        }
        EpubBlock::Paragraph {
            text: body,
            runs,
            quote,
            code,
            list_prefix,
        } => {
            let display_text;
            let prefix_len;
            if let Some(prefix) = list_prefix {
                display_text = format!("{prefix}{body}");
                prefix_len = prefix.len();
            } else {
                display_text = body.clone();
                prefix_len = 0;
            }
            let base_size = if *code { 14.0 } else { 16.5 } * scale;
            let style = ts(base_size, 400.0).leading(base_size * 1.55);
            let mut shifted_runs;
            let effective_runs = if prefix_len > 0 {
                shifted_runs = runs.clone();
                for r in &mut shifted_runs {
                    r.start += prefix_len;
                    r.end += prefix_len;
                }
                &shifted_runs[..]
            } else {
                &runs[..]
            };
            let txt_color = if *quote { pal.muted } else { pal.fg };
            let mut node = build_styled_text(&display_text, effective_runs, style, txt_color, pal);
            if *code {
                node = node.font(style.mono());
            }
            let wrapper = if *quote {
                row()
                    .w_full()
                    .gap(12.0)
                    .pl(8.0)
                    .child(el().w(3.0).h_full().fill(pal.border).a11y_hidden())
                    .child(node.grow(1.0).min_w(0.0))
            } else if *code {
                row()
                    .w_full()
                    .padding(12.0)
                    .radius(8.0)
                    .fill(pal.surface)
                    .border(1.0, pal.border)
                    .child(node.grow(1.0).min_w(0.0))
            } else {
                row().w_full().child(node.grow(1.0).min_w(0.0))
            };
            wrapper.on_press_tx(move |s: &mut State, tx| {
                s.set_epub_block(block_idx, tx);
            })
        }
        EpubBlock::Rule => row()
            .w_full()
            .py(6.0)
            .child(rule(1.0, pal.border).w_full().a11y_hidden()),
        EpubBlock::Image {
            archive_path, alt, ..
        } => {
            if let Some(img) = s.reader.epub_inline_images.get(archive_path) {
                let (w, h) = img
                    .size()
                    .map_or((content_w.min(360.0), 220.0), |[iw, ih]| {
                        let iw = (iw as f32).max(1.0);
                        let ih = (ih as f32).max(1.0);
                        let max_w = content_w.min(560.0);
                        let ratio = (max_w / iw).min(420.0 / ih).min(1.0);
                        ((iw * ratio).max(40.0), (ih * ratio).max(40.0))
                    });
                let mut container = col()
                    .w_full()
                    .py(6.0)
                    .items_center()
                    .gap(4.0)
                    .child(el().size(w, h).pixels_fit(img.pixels(), SurfaceFit::Fit));
                if !alt.is_empty() {
                    container = container.child(
                        text(alt.clone())
                            .font(ts(12.0 * scale, 400.0).leading(16.0 * scale))
                            .color(pal.muted)
                            .align(Align::Center)
                            .wrap(),
                    );
                }
                container
            } else {
                el().h(0.0)
            }
        }
    }
}

fn build_styled_text(
    body: &str,
    runs: &[crate::reader::epub::TextRun],
    style: hobel::TextStyle,
    fg: Color,
    pal: &ReaderPalette,
) -> El {
    if runs.is_empty() {
        return text(body.to_owned()).font(style).color(fg).w_full().wrap();
    }
    let len = body.len();
    let mut spans = Vec::with_capacity(runs.len());
    let mut links = Vec::new();
    for run in runs {
        let start = run.start.min(len);
        let end = run.end.min(len);
        if start >= end || !body.is_char_boundary(start) || !body.is_char_boundary(end) {
            continue;
        }
        match &run.kind {
            TextStyleKind::Bold => spans.push(Span::new(start, end).bold()),
            TextStyleKind::Italic => spans.push(Span::new(start, end).italic()),
            TextStyleKind::Mono => spans.push(Span::new(start, end).mono()),
            TextStyleKind::Link {
                spine_index,
                anchor,
            } => {
                spans.push(
                    Span::new(start, end)
                        .color(pal.accent)
                        .underline(pal.accent),
                );
                if let Some(spine) = spine_index {
                    let target = match anchor {
                        Some(a) => format!("epub:{spine}:{a}"),
                        None => format!("epub:{spine}:"),
                    };
                    links.push(Link::new(start..end, target));
                }
            }
        }
    }
    let mut node = rich(body.to_owned(), spans)
        .font(style)
        .color(fg)
        .w_full()
        .wrap();
    for link in links {
        node = node.link(link);
    }
    node.on_link(|s: &mut State, target, tx| {
        if let Some(rest) = target.strip_prefix("epub:")
            && let Some((spine_str, anchor)) = rest.split_once(':')
            && let Ok(spine) = spine_str.parse::<usize>()
        {
            let anchor = (!anchor.is_empty()).then(|| anchor.to_owned());
            s.open_epub_chapter(spine, 0, anchor, tx);
        }
    })
}

fn render_paginated(s: &State, pal: &ReaderPalette, k: &Kit, usable_w: f32, usable_h: f32) -> El {
    let page_index = s.reader.page_index;
    let footer_reserve = if s.reader.controls_visible { 68.0 } else { 0.0 };
    let top_reserve = 56.0;
    let avail_w = (usable_w - 24.0).max(160.0);
    let avail_h = (usable_h - top_reserve - footer_reserve - 20.0).max(160.0);
    let zoom = s.reader.zoom_scale.clamp(0.75, 2.5);

    let page_content = if let Some(err) = &s.reader.page_error {
        col()
            .key("reader-page-error")
            .max_w(400.0)
            .padding(20.0)
            .gap(10.0)
            .radius(12.0)
            .fill(pal.surface)
            .border(1.0, pal.border)
            .items_center()
            .child(
                text(err.clone())
                    .font(ts(14.5, 500.0).leading(20.0))
                    .color(pal.fg)
                    .align(Align::Center)
                    .wrap(),
            )
    } else if let Some(cached) = s.reader.cached_page(page_index) {
        let (pw, ph) = cached
            .size()
            .map_or((avail_w, avail_h), |[w, h]| (w as f32, h as f32));
        let fit_scale = (avail_w / pw.max(1.0)).min(avail_h / ph.max(1.0));
        let draw_w = (pw * fit_scale * zoom).max(64.0);
        let draw_h = (ph * fit_scale * zoom).max(64.0);
        el().key(format!("reader-page-image-{page_index}"))
            .size(draw_w, draw_h)
            .pixels_fit(cached.pixels(), SurfaceFit::Fit)
            .radius(4.0)
    } else {
        let (pw, ph) = match &s.reader.doc {
            Some(ReaderDoc::Pdf(pdf)) => pdf.page_dimensions(page_index),
            _ => (612.0, 792.0),
        };
        let fit_scale = (avail_w / pw.max(1.0)).min(avail_h / ph.max(1.0));
        let box_w = (pw * fit_scale).clamp(160.0, avail_w);
        let box_h = (ph * fit_scale).clamp(200.0, avail_h);
        col()
            .key("reader-page-loading")
            .size(box_w, box_h)
            .center()
            .radius(8.0)
            .fill(pal.surface)
            .border(1.0, pal.border)
            .child(
                text(crate::t!("reader.rendering_page"))
                    .font(ts(14.0, 500.0).leading(19.0))
                    .color(pal.muted),
            )
    };

    let mut stage = col().key("reader-page-body").w_full().grow(1.0).min_h(0.0);
    stage = if zoom > 1.05 {
        stage.scroll_xy()
    } else {
        stage.scroll(ScrollSpec::default())
    };
    stage = stage.center().padding(10.0).child(page_content);

    if !s.reader.controls_visible {
        stage = stage.on_press(|s: &mut State| s.toggle_reader_controls());
    }
    let _ = k;
    stage
}

fn render_footer(s: &State, book: &Book, pal: &ReaderPalette, k: &Kit, bottom_inset: f32) -> El {
    let is_paginated = s
        .reader
        .format
        .as_ref()
        .is_some_and(EbookFormat::is_paginated);
    let (_, prog) = s.reader.current_location_and_progress();
    let pct = (prog * 100.0).round() as u32;

    let (can_prev, can_next, status_label) = if is_paginated {
        let p = s.reader.page_index + 1;
        let t = s.reader.total_pages.max(1);
        (
            s.reader.page_index > 0,
            s.reader.page_index + 1 < s.reader.total_pages,
            format!(
                "{} · {pct}%",
                crate::tf!("reader.page_of", "page" => p, "total" => t)
            ),
        )
    } else if let Some(ReaderDoc::Epub(doc)) = &s.reader.doc {
        let c = s.reader.spine_index + 1;
        let t = doc.spine_len().max(1);
        (
            s.reader.spine_index > 0,
            s.reader.spine_index + 1 < doc.spine_len(),
            format!(
                "{} · {pct}%",
                crate::tf!("reader.chapter_of", "current" => c, "total" => t)
            ),
        )
    } else {
        (false, false, format!("{pct}%"))
    };

    let prev_btn = reader_icon_btn(
        if is_paginated {
            "reader-prev-page"
        } else {
            "reader-prev-chapter-bar"
        },
        if is_paginated {
            crate::t!("reader.prev_page")
        } else {
            crate::t!("reader.prev_chapter")
        },
        &hobel_icons::CHEVRON_LEFT,
        if can_prev {
            pal.fg
        } else {
            pal.muted.alpha(0.4)
        },
        k,
        move |s, tx| {
            if can_prev {
                if is_paginated {
                    s.prev_page(tx);
                } else {
                    s.prev_epub_chapter(tx);
                }
            }
        },
    );
    let next_btn = reader_icon_btn(
        if is_paginated {
            "reader-next-page"
        } else {
            "reader-next-chapter-bar"
        },
        if is_paginated {
            crate::t!("reader.next_page")
        } else {
            crate::t!("reader.next_chapter")
        },
        &hobel_icons::CHEVRON_RIGHT,
        if can_next {
            pal.fg
        } else {
            pal.muted.alpha(0.4)
        },
        k,
        move |s, tx| {
            if can_next {
                if is_paginated {
                    s.next_page(tx);
                } else {
                    s.next_epub_chapter(tx);
                }
            }
        },
    );

    let _ = book;
    col()
        .w_full()
        .fill(pal.bar_bg)
        .pb(bottom_inset)
        .child(el().w_full().h(1.0).fill(pal.border).a11y_hidden())
        .child(
            col()
                .w_full()
                .px(12.0)
                .py(8.0)
                .gap(6.0)
                .child(
                    row()
                        .w_full()
                        .h(3.0)
                        .radius(999.0)
                        .fill(pal.border)
                        .a11y_hidden()
                        .child(
                            el().w_frac((prog as f32).clamp(0.02, 1.0))
                                .h_full()
                                .radius(999.0)
                                .fill(pal.accent),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(8.0)
                        .child(prev_btn)
                        .child(
                            text(status_label)
                                .font(ts(13.0, 500.0).leading(17.0))
                                .font_features([(*b"tnum", 1)])
                                .color(pal.muted)
                                .grow(1.0)
                                .align(Align::Center)
                                .truncate(),
                        )
                        .child(next_btn),
                ),
        )
}

fn render_panel_overlay(
    s: &State,
    pal: &ReaderPalette,
    k: &Kit,
    usable_w: f32,
    usable_h: f32,
) -> El {
    let title = match s.reader.panel {
        ReaderPanel::Toc => crate::t!("reader.toc"),
        ReaderPanel::Appearance => crate::t!("reader.appearance"),
        ReaderPanel::GoToPage => crate::t!("reader.go_to_page"),
        ReaderPanel::None => "",
    };

    let body = match s.reader.panel {
        ReaderPanel::Toc => {
            if s.reader.toc.is_empty() {
                col().w_full().py(24.0).items_center().child(
                    text(crate::t!("reader.no_toc"))
                        .font(ts(14.5, 450.0).leading(20.0))
                        .color(pal.muted),
                )
            } else {
                let mut list = col().w_full().gap(2.0);
                for (i, entry) in s.reader.toc.iter().enumerate() {
                    let target = entry.target.clone();
                    let active = match &target {
                        TocTarget::Epub { spine_index, .. } => *spine_index == s.reader.spine_index,
                        TocTarget::Page(p) => *p == s.reader.page_index,
                    };
                    let indent = (entry.depth.min(4) as f32) * 14.0;
                    list = list.child(
                        k.focus_ring(
                            k.interactive(
                                row()
                                    .key(format!("reader-toc-{i}"))
                                    .w_full()
                                    .min_h(44.0)
                                    .pl(12.0 + indent)
                                    .pr(12.0)
                                    .py(8.0)
                                    .center_y()
                                    .radius(8.0)
                                    .fill(if active {
                                        pal.accent.alpha(0.14)
                                    } else {
                                        Color::TRANSPARENT
                                    })
                                    .role("button")
                                    .label(entry.title.clone())
                                    .cursor(Cursor::Pointer)
                                    .child(
                                        text(entry.title.clone())
                                            .font(
                                                ts(14.5, if active { 650.0 } else { 450.0 })
                                                    .leading(19.0),
                                            )
                                            .color(if active { pal.accent } else { pal.fg })
                                            .wrap()
                                            .grow(1.0),
                                    )
                                    .on_press_tx(move |s: &mut State, tx| {
                                        s.go_to_toc_target(&target, tx);
                                    }),
                            ),
                            2.0,
                            -2.0,
                        ),
                    );
                }
                col()
                    .w_full()
                    .max_h((usable_h * 0.55).max(200.0))
                    .scroll(ScrollSpec::default())
                    .child(list)
            }
        }
        ReaderPanel::Appearance => {
            let pct = (s.reader_prefs.font_scale * 100.0).round() as u32;
            let cur_scale = s.reader_prefs.font_scale;
            let size_row = row()
                .w_full()
                .center_y()
                .gap(10.0)
                .child(
                    text(crate::t!("reader.font_size"))
                        .font(ts(14.5, 600.0).leading(19.0))
                        .color(pal.fg)
                        .grow(1.0),
                )
                .child(reader_icon_btn(
                    "reader-font-dec",
                    crate::t!("reader.zoom_out"),
                    &hobel_icons::MINUS,
                    pal.fg,
                    k,
                    move |s, _| s.set_reader_font_scale(cur_scale - 0.1),
                ))
                .child(
                    text(format!("{pct}%"))
                        .font(ts(14.0, 600.0).leading(18.0))
                        .font_features([(*b"tnum", 1)])
                        .color(pal.fg)
                        .min_w(46.0)
                        .align(Align::Center),
                )
                .child(reader_icon_btn(
                    "reader-font-inc",
                    crate::t!("reader.zoom_in"),
                    &hobel_icons::PLUS,
                    pal.fg,
                    k,
                    move |s, _| s.set_reader_font_scale(cur_scale + 0.1),
                ));

            let mut themes = row().w_full().gap(8.0).flex_wrap();
            for theme in ReaderTheme::ALL {
                let label = match theme {
                    ReaderTheme::System => crate::t!("reader.theme_system"),
                    ReaderTheme::Paper => crate::t!("reader.theme_paper"),
                    ReaderTheme::Sepia => crate::t!("reader.theme_sepia"),
                    ReaderTheme::Night => crate::t!("reader.theme_night"),
                };
                let selected = s.reader_prefs.theme == theme;
                themes = themes.child(
                    k.focus_ring(
                        k.interactive(
                            row()
                                .key(format!("reader-theme-{}", theme.index()))
                                .min_h(44.0)
                                .px(14.0)
                                .center()
                                .radius(999.0)
                                .fill(if selected { pal.accent } else { pal.bg })
                                .border(1.0, if selected { pal.accent } else { pal.border })
                                .role("button")
                                .label(label)
                                .checked(selected)
                                .cursor(Cursor::Pointer)
                                .child(
                                    text(label)
                                        .font(ts(13.5, 600.0).leading(18.0))
                                        .color(if selected { Color::WHITE } else { pal.fg })
                                        .a11y_hidden(),
                                )
                                .on_press(move |s: &mut State| s.set_reader_theme(theme)),
                        ),
                        2.0,
                        -2.0,
                    ),
                );
            }
            col().w_full().gap(16.0).child(size_row).child(
                col()
                    .w_full()
                    .gap(8.0)
                    .child(
                        text(crate::t!("reader.theme"))
                            .font(ts(14.5, 600.0).leading(19.0))
                            .color(pal.fg),
                    )
                    .child(themes),
            )
        }
        ReaderPanel::GoToPage => col()
            .w_full()
            .gap(12.0)
            .child(
                text(crate::tf!(
                    "reader.page_range_hint",
                    "total" => s.reader.total_pages.max(1)
                ))
                .font(ts(13.5, 450.0).leading(18.0))
                .color(pal.muted),
            )
            .child(
                text_input(&s.reader.page_jump_input, ts(15.0, 450.0).leading(20.0))
                    .key("reader-goto-input")
                    .w_full()
                    .min_h(44.0)
                    .px(12.0)
                    .py(10.0)
                    .radius(10.0)
                    .fill(pal.bg)
                    .border(1.0, pal.border)
                    .color(pal.fg)
                    .placeholder(crate::t!("reader.page_number_placeholder"), pal.muted)
                    .label(crate::t!("reader.go_to_page"))
                    .on_edit(|s: &mut State| &mut s.reader.page_jump_input)
                    .on_submit(|s: &mut State, tx| s.jump_to_page_input(tx)),
            )
            .child(
                Button::new(crate::t!("reader.jump_go"))
                    .variant(ButtonVariant::Contrast)
                    .on_press_tx(|s: &mut State, tx| s.jump_to_page_input(tx))
                    .build(k)
                    .key("reader-goto-submit"),
            ),
        ReaderPanel::None => el(),
    };

    let card = col()
        .w_full()
        .max_w((usable_w - 24.0).clamp(240.0, 440.0))
        .padding(18.0)
        .gap(12.0)
        .radius(18.0)
        .continuous_corners()
        .fill(pal.surface)
        .border(1.0, pal.border)
        .child(
            row()
                .w_full()
                .center_y()
                .child(heading(title, 18.0, k).color(pal.fg).grow(1.0))
                .child(reader_icon_btn(
                    "reader-panel-close",
                    crate::t!("app.close"),
                    &hobel_icons::X,
                    pal.muted,
                    k,
                    |s, _| s.reader.panel = ReaderPanel::None,
                )),
        )
        .child(hairline(k))
        .child(body)
        .on_press(|_: &mut State| {});

    col()
        .key("reader-panel-backdrop")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(Color::BLACK.alpha(0.45))
        .center()
        .padding(16.0)
        .modal(true, |s: &mut State| s.reader.panel = ReaderPanel::None)
        .on_press(|s: &mut State| s.reader.panel = ReaderPanel::None)
        .child(card)
}

fn reader_icon_btn(
    key: &'static str,
    label: &'static str,
    symbol: &'static hobel::Icon,
    color: Color,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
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
                .child(icon(symbol, 19.0).color(color).a11y_hidden())
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
}
