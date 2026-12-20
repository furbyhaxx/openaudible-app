use hobel::{Cursor, El, col, el, icon, row, text};
use hobel_kit::Kit;

use super::book_row::{audible_book_row, nav_card_row};
use super::{margins, viewport};
use crate::State;
use crate::model::{CollectionKind, LibrarySubTab, Route};
use crate::theme::{Leading, hairline, heading, ts};

pub fn render(s: &State, k: &Kit, width: f32, bottom_pad: f32) -> El {
    let pad = margins(width);
    let in_progress: Vec<_> = s
        .continue_listening()
        .into_iter()
        .map(|idx| &s.books[idx])
        .collect();
    let recent: Vec<_> = s
        .recently_added(3)
        .into_iter()
        .map(|idx| &s.books[idx])
        .collect();

    let mut content = col().w_full().px(pad).pt(12.0).pb(bottom_pad).gap(20.0);

    // 1. Continue Listening grouped card (matching Audible's Weiterhören card)
    if !in_progress.is_empty() {
        let mut card = col()
            .w_full()
            .padding(16.0)
            .gap(6.0)
            .radius(18.0)
            .continuous_corners()
            .fill(k.c.layer_01)
            .child(section_header(
                crate::t!("library.continue_listening"),
                "see-in-progress",
                k,
                |s| {
                    s.open_route(Route::Collection(CollectionKind::InProgress));
                },
            ));
        let take = in_progress.len().min(3);
        for (i, book) in in_progress.iter().take(take).enumerate() {
            card = card.child(audible_book_row(s, book, k, false, false));
            if i + 1 < take {
                card = card.child(hairline(k));
            }
        }
        content = content.child(card);
    }

    // 2. Listening Stats card
    let hours = s.stats.total_minutes / 60;
    let mins = s.stats.total_minutes % 60;
    let total_label = if hours > 0 {
        crate::tf!("time.listened_hm", "h" => hours, "m" => mins)
    } else {
        crate::tf!("time.listened_m", "m" => mins)
    };
    let streak_title = crate::tp!("count.streak", s.stats.streak_days as usize);
    let stats_section = col()
        .w_full()
        .gap(10.0)
        .child(heading(crate::t!("library.your_stats"), 20.0, k))
        .child(
            row()
                .key("listening-stats-card")
                .w_full()
                .padding(16.0)
                .gap(16.0)
                .center_y()
                .radius(16.0)
                .continuous_corners()
                .fill(k.c.layer_01)
                .border(1.0, k.c.border_muted)
                .child(
                    row()
                        .size(48.0, 48.0)
                        .center()
                        .radius(12.0)
                        .continuous_corners()
                        .fill(k.c.bg_accent.alpha(0.16))
                        .a11y_hidden()
                        .child(icon(&hobel_icons::CALENDAR, 24.0).color(k.c.text_accent)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .child(
                            text(streak_title)
                                .font(ts(16.0, 700.0).leading(20.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            text(crate::tf!(
                                "library.stats_summary",
                                "total" => total_label,
                                "sessions" => crate::tp!("settings.stats_sessions",s.stats.sessions as usize),
                            ))
                            .font(ts(13.5, 400.0).leading(19.0))
                            .color(k.c.text_muted)
                            .wrap(),
                        ),
                ),
        );
    content = content.child(stats_section);

    // 3. Recently Added grouped card
    if !recent.is_empty() {
        let mut card = col()
            .w_full()
            .padding(16.0)
            .gap(6.0)
            .radius(18.0)
            .continuous_corners()
            .fill(k.c.layer_01)
            .child(section_header(
                crate::t!("library.recently_added"),
                "see-recent-books",
                k,
                |s| s.open_route(Route::Collection(CollectionKind::RecentlyAdded)),
            ));
        for (i, book) in recent.iter().enumerate() {
            card = card.child(audible_book_row(s, book, k, false, false));
            if i + 1 < recent.len() {
                card = card.child(hairline(k));
            }
        }
        content = content.child(card);
    }

    // 4. Dive deeper into your library
    let series_count = s.series_groups().len();
    let authors_count = s.author_groups().len();
    let narrators_count = s.narrator_groups().len();
    let genres_count = s.genre_groups().len();
    let lists_count = s.custom_lists.len() + s.visible_remote_lists().len();

    let deeper = col()
        .w_full()
        .gap(10.0)
        .child(heading(crate::t!("library.dive_deeper"), 20.0, k))
        .child(nav_card_row(
            "deep-lists",
            crate::t!("subtab.lists"),
            Some(crate::tp!("count.lists", lists_count)),
            &hobel_icons::LIST_TODO,
            k,
            |s| s.library_subtab = LibrarySubTab::Lists,
        ))
        .child(nav_card_row(
            "deep-series",
            crate::t!("library.series"),
            Some(crate::tp!("count.series", series_count)),
            &hobel_icons::LAYOUT_GRID,
            k,
            |s| s.open_route(Route::Series),
        ))
        .child(nav_card_row(
            "deep-authors",
            crate::t!("library.authors"),
            Some(crate::tp!("count.authors", authors_count)),
            &hobel_icons::USER,
            k,
            |s| s.open_route(Route::Authors),
        ))
        .child(nav_card_row(
            "deep-narrators",
            crate::t!("library.narrators"),
            Some(crate::tp!("count.narrators", narrators_count)),
            &hobel_icons::HEADPHONES,
            k,
            |s| s.open_route(Route::Narrators),
        ))
        .child(nav_card_row(
            "deep-genres",
            crate::t!("library.genres"),
            Some(crate::tp!("count.genres", genres_count)),
            &hobel_icons::TAGS,
            k,
            |s| s.open_route(Route::Genres),
        ))
        .child(nav_card_row(
            "deep-queue",
            crate::t!("library.up_next"),
            Some(crate::tf!("count.queued", "count" => s.member_counts(&s.queue).0)),
            &hobel_icons::LIST_MUSIC,
            k,
            |s| s.open_route(Route::Collection(CollectionKind::Queue)),
        ));
    content = content.child(deeper);

    viewport("library-listen", content)
}

fn section_header(title: &str, key: &str, k: &Kit, on_press: impl Fn(&mut State) + 'static) -> El {
    row()
        .w_full()
        .center_y()
        .pb(4.0)
        .child(heading(title, 20.0, k).grow(1.0))
        .child(
            k.focus_ring(
                k.interactive(
                    row()
                        .key(key)
                        .size(44.0, 44.0)
                        .center()
                        .radius(999.0)
                        .role("button")
                        .label(crate::tf!("library.see_all_section", "title" => title))
                        .cursor(Cursor::Pointer)
                        .child(
                            icon(&hobel_icons::CHEVRON_RIGHT, 20.0)
                                .color(k.c.text_base)
                                .a11y_hidden(),
                        )
                        .on_press(on_press),
                ),
                2.0,
                -2.0,
            ),
        )
}

#[allow(dead_code)]
fn _spacer() -> El {
    el().h(4.0)
}
