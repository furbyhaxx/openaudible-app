use crate::theme::{Leading, Reflow, ts};
use hobel::{Color, Cursor, El, Shadow, col, icon, row, text};
use hobel_kit::{Kit, ProgressButton, PullToRefresh};

use super::glyphs;
use super::{library, margins};
use crate::State;
use crate::model::{Book, CollectionKind, Route, fmt_remaining};
use crate::theme::{
    body, book_button_tint, book_hero_gradient, cover_art, cover_tile, heading, surface,
};

pub fn render(s: &State, k: &Kit, width: f32, bottom_pad: f32, match_cover: bool) -> El {
    let pad = margins(width);
    let in_progress: Vec<&Book> = s
        .continue_listening()
        .into_iter()
        .map(|idx| &s.books[idx])
        .collect();

    let mut content = col().w_full().px(pad).pt(24.0).pb(bottom_pad).gap(26.0);

    if let Some((name, status)) = s.active_scan_banner() {
        content = content.child(super::scan_progress_banner(&name, &status, k));
    }
    if !s.books.is_empty()
        && let Some(banner) = super::catalog_status_banner(s, k, "home-catalog-status")
    {
        content = content.child(banner);
    }

    if let Some((release, _)) = s.updater.ready_release() {
        content = content.child(update_ready_banner(&release.version, s.updater.enabled, k));
    }

    if let Some(first) = in_progress.first() {
        let mut continue_header = row()
            .w_full()
            .center_y()
            .gap(8.0)
            .child(heading(crate::t!("home.continue_listening"), 20.0, k).grow(1.0));
        if in_progress.len() > 1 {
            continue_header = continue_header.child(section_link(
                "all-in-progress",
                crate::t!("home.see_all"),
                &crate::tf!(
                    "library.see_all_section",
                    "title" => crate::t!("home.continue_listening")
                ),
                k,
                |s| s.open_route(Route::Collection(CollectionKind::InProgress)),
            ));
        }
        let mut section = col()
            .w_full()
            .gap(12.0)
            .child(continue_header)
            .child(hero(s, first, k, width));
        if in_progress.len() > 1 {
            section = section.child(
                row()
                    .key("more-in-progress")
                    .w_full()
                    .gap(12.0)
                    .scroll_x()
                    .children(
                        in_progress
                            .iter()
                            .skip(1)
                            .take(6)
                            .map(|book| compact_continue_card(s, book, k)),
                    ),
            );
        }
        content = content.child(section);
    } else if !s.books.is_empty() {
        content = content.child(
            surface(k)
                .padding(20.0)
                .gap(6.0)
                .child(heading(crate::t!("home.start_next_title"), 20.0, k))
                .child(body(crate::t!("home.start_next_body"), k)),
        );
    }

    let series_groups = s.continue_series_groups();
    if !series_groups.is_empty() {
        let series_header = row()
            .w_full()
            .center_y()
            .gap(8.0)
            .child(heading(crate::t!("home.by_series"), 20.0, k).grow(1.0))
            .child(section_link(
                "all-series",
                crate::t!("home.all_series"),
                crate::t!("home.view_all_series"),
                k,
                |s| s.open_route(Route::Series),
            ));
        let card_w = if width < 540.0 { 148.0 } else { 172.0 };
        let series_strip = row()
            .key("home-series-scroll")
            .w_full()
            .gap(14.0)
            .scroll_x()
            .children(
                series_groups
                    .into_iter()
                    .take(12)
                    .enumerate()
                    .map(|(i, (name, book_idxs))| series_card(s, i, name, &book_idxs, card_w, k)),
            );
        content = content.child(
            col()
                .key("home-series-section")
                .w_full()
                .gap(12.0)
                .child(series_header)
                .child(series_strip),
        );
    }

    let see_all = section_link(
        "all-books",
        crate::t!("home.see_all"),
        &crate::tf!(
            "library.see_all_section",
            "title" => crate::t!("home.recently_added")
        ),
        k,
        |s| s.open_route(Route::Collection(CollectionKind::RecentlyAdded)),
    );

    let recent_header = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(heading(crate::t!("home.recently_added"), 20.0, k).grow(1.0))
        .child(see_all);

    let recent_body = if s.books.is_empty() {
        super::catalog_empty_state(s, k, "home-empty-state")
    } else {
        let recent = std::sync::Arc::new(s.recently_added(12));
        let keys = recent.clone();
        let count = recent.len();
        let tile = if width < 540.0 { 136.0 } else { 164.0 };
        row()
            .key("recent-scroll")
            .w_full()
            .h(tile + 66.0)
            .scroll_x()
            .child(row().key("recent-books").gap(14.0).virtual_cols(
                count,
                tile,
                move |s: &State, i| s.books[keys[i]].id.as_str().into(),
                {
                    let k = k.clone();
                    move |s: &State, i| library::tile(s, &s.books[recent[i]], &k, tile, match_cover)
                },
            ))
    };

    content = content.child(
        col()
            .w_full()
            .gap(12.0)
            .child(recent_header)
            .child(recent_body),
    );

    col().w_full().h_full().min_h(0.0).clip_rounded(0.0).child(
        PullToRefresh::new("home", &s.refresh, |s: &mut State| &mut s.refresh, content)
            .on_refresh_tx(crate::t!("home.pull_refresh"), State::refresh_library)
            .build(k)
            .pin(Some(0.0), Some(-16.0), Some(0.0), Some(0.0)),
    )
}

fn section_link(
    key: &str,
    caption: &str,
    a11y_label: &str,
    k: &Kit,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .min_h(44.0)
                .min_w(44.0)
                .px(8.0)
                .center()
                .gap(4.0)
                .radius(999.0)
                .role("button")
                .label(a11y_label)
                .cursor(Cursor::Pointer)
                .child(
                    text(caption)
                        .font(ts(14.0, 600.0).leading(18.0))
                        .color(k.c.text_accent)
                        .a11y_hidden(),
                )
                .child(
                    icon(&hobel_icons::CHEVRON_RIGHT, 15.0)
                        .color(k.c.text_accent)
                        .a11y_hidden(),
                )
                .on_press(on_press),
        ),
        2.0,
        -2.0,
    )
}

fn series_card(
    s: &State,
    index: usize,
    name: String,
    book_idxs: &[usize],
    width: f32,
    k: &Kit,
) -> El {
    let lead_idx = s.series_lead_book(book_idxs);
    let lead = &s.books[lead_idx];
    let count_label = crate::tp!("count.books", book_idxs.len());
    let cover_size = width;
    let cover = col()
        .size(cover_size, cover_size)
        .child(cover_tile(lead, s.cover(&lead.id), cover_size, k))
        .child(
            row()
                .pin(None, Some(8.0), Some(8.0), None)
                .px(8.0)
                .py(3.0)
                .radius(999.0)
                .fill(Color::BLACK.alpha(0.72))
                .a11y_hidden()
                .child(
                    text(count_label.clone())
                        .font(ts(11.0, 650.0).leading(14.0))
                        .font_features([(*b"tnum", 1)])
                        .color(Color::WHITE),
                ),
        );

    let subtitle = if !lead.author.is_empty() {
        lead.author.clone()
    } else {
        count_label
    };
    let nav_name = name.clone();
    k.focus_ring(
        k.interactive(
            col()
                .key(format!("home-series-{index}"))
                .w(width)
                .gap(7.0)
                .items_start()
                .radius(14.0)
                .role("button")
                .label(crate::tf!("book.open", "title" => name))
                .cursor(Cursor::Pointer)
                .child(cover)
                .child(
                    col()
                        .w_full()
                        .gap(2.0)
                        .child(
                            text(name)
                                .w_full()
                                .font(ts(13.5, 650.0).leading(17.5))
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
                                .reflow()
                                .a11y_hidden(),
                        ),
                )
                .on_press(move |s: &mut State| {
                    s.open_route(Route::Collection(CollectionKind::Series(nav_name.clone())));
                }),
        ),
        2.0,
        -2.0,
    )
}

fn hero(s: &State, book: &Book, k: &Kit, width: f32) -> El {
    let narrow = width < 540.0;
    let stacked = width < 720.0;
    let cover_size = if narrow {
        96.0
    } else if stacked {
        112.0
    } else {
        168.0
    };
    let pixels = s.cover(&book.id);
    let is_active = s.is_loaded(&book.id);
    let playing = is_active && s.player.is_playing();
    let position = if is_active {
        s.player.position()
    } else {
        book.position
    };
    let chapter = book
        .chapter_at(position)
        .map(|i| &book.chapters[i].title)
        .filter(|name| !book.ebook_only && !name.is_empty() && **name != book.author);
    let ratio = if book.ebook_only {
        book.ebook_progress.clamp(0.0, 1.0) as f32
    } else if book.duration > 0.0 {
        (position / book.duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let cta_label = if book.ebook_only {
        if book.reading_in_progress() {
            crate::t!("book.continue_reading").to_string()
        } else {
            crate::t!("book.read").to_string()
        }
    } else {
        let remaining = fmt_remaining((book.duration - position).max(0.0));
        if playing {
            crate::tf!("book.pause_remaining", "remaining" => remaining)
        } else {
            crate::tf!("book.resume_remaining", "remaining" => remaining)
        }
    };
    let (grad_top, grad_bottom) = book_hero_gradient(book, pixels, k);
    let tint = book_button_tint(book, pixels, k);

    let id_open = book.id.clone();
    let id_play = book.id.clone();
    let is_ebook_only = book.ebook_only;

    let cta = ProgressButton::new(cta_label)
        .icon(if is_ebook_only {
            &hobel_icons::BOOK_OPEN
        } else if playing {
            &glyphs::PAUSE
        } else {
            &glyphs::PLAY
        })
        .progress(ratio)
        .tint(tint)
        .on_press_tx(move |s: &mut State, tx| {
            if is_ebook_only {
                s.open_reader(id_play.clone(), tx);
            } else if s.is_loaded(&id_play) && s.player.is_playing() {
                s.toggle_play(tx);
            } else {
                s.play_book(&id_play, None, tx);
            }
        })
        .build(k)
        .key("hero-resume");

    let info = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(4.0)
        .child(
            text(book.title.clone())
                .w_full()
                .font(
                    ts(
                        if narrow {
                            18.0
                        } else if stacked {
                            22.0
                        } else {
                            26.0
                        },
                        700.0,
                    )
                    .leading(if narrow {
                        23.0
                    } else if stacked {
                        27.0
                    } else {
                        31.0
                    })
                    .tracking(-0.3),
                )
                .color(k.c.text_base)
                .wrap()
                .max_lines(2)
                .a11y_hidden(),
        )
        .child(
            text(book.author.clone())
                .w_full()
                .font(ts(14.0, 500.0).leading(19.0))
                .color(k.c.text_muted)
                .reflow()
                .a11y_hidden(),
        )
        .children(chapter.map(|title| {
            text(title.clone())
                .w_full()
                .font(ts(13.0, 400.0).leading(18.0))
                .color(k.c.text_muted.alpha(0.85))
                .reflow()
                .a11y_hidden()
        }));

    let cover = cover_art(book, pixels, cover_size, k);

    let header_tap = k.focus_ring(
        row()
            .w_full()
            .min_w(0.0)
            .shrink()
            .min_h(44.0)
            .center_y()
            .gap(if stacked { 16.0 } else { 22.0 })
            .radius(14.0)
            .role("button")
            .label(crate::tf!("book.open", "title" => book.title))
            .cursor(Cursor::Pointer)
            .child(cover)
            .child(info)
            .on_press_tx(move |s: &mut State, tx| s.open_book(id_open.clone(), tx)),
        2.0,
        -2.0,
    );

    let card = col()
        .w_full()
        .radius(22.0)
        .continuous_corners()
        .gradient(grad_top, grad_bottom)
        .box_shadow(Shadow {
            x: 0.0,
            y: 10.0,
            blur: 28.0,
            spread: 0.0,
            color: Color::BLACK.alpha(if k.dark { 0.34 } else { 0.08 }),
            inset: false,
        });

    if stacked {
        card.padding(if narrow { 16.0 } else { 20.0 })
            .gap(14.0)
            .child(header_tap)
            .child(cta)
    } else {
        card.padding(22.0).child(
            row()
                .w_full()
                .center_y()
                .gap(24.0)
                .child(header_tap.grow(1.0))
                .child(col().w(240.0).child(cta)),
        )
    }
}

fn compact_continue_card(s: &State, book: &Book, k: &Kit) -> El {
    let pixels = s.cover(&book.id);
    let id = book.id.clone();
    let ratio = book.progress() as f32;
    let remaining = if book.ebook_only {
        let pct = (book.ebook_progress * 100.0).round() as u32;
        crate::tf!("book.read_percent", "percent" => pct)
    } else {
        fmt_remaining((book.duration - book.position).max(0.0))
    };
    k.focus_ring(
        k.interactive(
            row()
                .key(format!("continue-{}", book.id))
                .w(264.0)
                .min_h(72.0)
                .padding(10.0)
                .gap(12.0)
                .center_y()
                .radius(16.0)
                .continuous_corners()
                .fill(k.c.layer_01)
                .role("button")
                .label(crate::tf!("book.open", "title" => book.title))
                .cursor(Cursor::Pointer)
                .child(cover_art(book, pixels, 50.0, k))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .child(
                            text(book.title.clone())
                                .font(k.ty.ui_medium)
                                .color(k.c.text_base)
                                .reflow()
                                .a11y_hidden(),
                        )
                        .child(
                            text(remaining)
                                .font(k.ty.small)
                                .font_features([(*b"tnum", 1)])
                                .color(k.c.text_muted)
                                .reflow()
                                .a11y_hidden(),
                        )
                        .child(
                            row()
                                .w_full()
                                .h(3.0)
                                .radius(999.0)
                                .fill(k.c.layer_03)
                                .a11y_hidden()
                                .child(
                                    hobel::el()
                                        .w_frac(ratio.max(0.03))
                                        .h_full()
                                        .radius(999.0)
                                        .fill(k.c.bg_accent),
                                ),
                        ),
                )
                .on_press_tx(move |s: &mut State, tx| s.open_book(id.clone(), tx)),
        ),
        2.0,
        -2.0,
    )
}

fn update_ready_banner(version: &str, auto_enabled: bool, k: &Kit) -> El {
    use crate::updater::InstallMode;

    let label = crate::tf!("updater.banner_title", "version" => version);
    let hint = match InstallMode::current(auto_enabled) {
        InstallMode::ExplicitOnly => crate::t!("updater.banner_hint_android"),
        InstallMode::OnClose => crate::t!("updater.banner_hint_desktop_auto"),
        InstallMode::Manual => crate::t!("updater.banner_hint_desktop_manual"),
    };
    row()
        .key("update-ready-banner")
        .w_full()
        .px(14.0)
        .py(12.0)
        .gap(12.0)
        .center_y()
        .radius(14.0)
        .continuous_corners()
        .fill(k.c.layer_01)
        .border(1.0, k.c.bg_accent.alpha(0.55))
        .child(
            row()
                .size(36.0, 36.0)
                .center()
                .radius(10.0)
                .fill(k.c.bg_accent.alpha(0.18))
                .a11y_hidden()
                .child(icon(&hobel_icons::DOWNLOAD, 18.0).color(k.c.text_accent)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(label)
                        .font(ts(14.5, 700.0).leading(19.0))
                        .color(k.c.text_base)
                        .reflow(),
                )
                .child(
                    text(hint)
                        .font(ts(12.5, 450.0).leading(16.0))
                        .color(k.c.text_muted)
                        .wrap(),
                ),
        )
        .child(
            col()
                .gap(6.0)
                .child(super::action(
                    "home-install-update",
                    crate::t!("updater.install_short"),
                    None,
                    true,
                    k,
                    |s, tx| s.install_staged_update(tx),
                ))
                .child(super::action(
                    "home-skip-update",
                    crate::t!("updater.skip"),
                    None,
                    false,
                    k,
                    |s, tx| s.skip_staged_update(tx),
                )),
        )
}
