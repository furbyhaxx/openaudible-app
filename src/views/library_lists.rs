use hobel::{Cursor, El, Icon, col, icon, row, text};
use hobel_kit::Kit;

use super::{margins, viewport};
use crate::State;
use crate::model::{CollectionKind, Route};
use crate::state::ActiveDialog;
use crate::theme::{Leading, Reflow, ts};

pub fn render(s: &State, k: &Kit, width: f32, bottom_pad: f32) -> El {
    let pad = margins(width);

    let new_list_btn = k.focus_ring(
        k.interactive(
            row()
                .key("new-list-btn")
                .min_h(44.0)
                .px(16.0)
                .gap(8.0)
                .center()
                .radius(999.0)
                .fill(k.c.layer_01)
                .border(1.25, k.c.border_strong)
                .role("button")
                .label(crate::t!("library.new_list"))
                .cursor(Cursor::Pointer)
                .child(
                    icon(&hobel_icons::FOLDER_PLUS, 17.0)
                        .color(k.c.text_base)
                        .a11y_hidden(),
                )
                .child(
                    text(crate::t!("library.new_list"))
                        .font(ts(14.0, 650.0).leading(18.0))
                        .color(k.c.text_base)
                        .a11y_hidden(),
                )
                .on_press(|s: &mut State| {
                    s.list_name_input = hobel::TextEdit::new("");
                    s.active_dialog = Some(ActiveDialog::NewList(Vec::new()));
                }),
        ),
        2.0,
        -2.0,
    );

    let mut rows = col()
        .w_full()
        .px(pad)
        .pt(12.0)
        .pb(bottom_pad)
        .gap(14.0)
        .child(row().w_full().center_y().child(new_list_btn))
        .child(list_tile_card(
            "list-favorites",
            crate::t!("library.favorites"),
            s.member_summary(&s.favorites),
            &hobel_icons::HEART,
            None,
            k,
            |s| s.open_route(Route::Collection(CollectionKind::Favorites)),
        ))
        .child(list_tile_card(
            "list-queue",
            crate::t!("library.up_next"),
            s.member_summary(&s.queue),
            &hobel_icons::LIST_MUSIC,
            None,
            k,
            |s| s.open_route(Route::Collection(CollectionKind::Queue)),
        ))
        .child(list_tile_card(
            "list-series",
            crate::t!("library.series"),
            crate::tp!("count.series", s.series_groups().len()),
            &hobel_icons::LAYOUT_GRID,
            None,
            k,
            |s| s.open_route(Route::Series),
        ))
        .child(list_tile_card(
            "list-authors",
            crate::t!("library.authors"),
            crate::tp!("count.authors", s.author_groups().len()),
            &hobel_icons::USER,
            None,
            k,
            |s| s.open_route(Route::Authors),
        ))
        .child(list_tile_card(
            "list-narrators",
            crate::t!("library.narrators"),
            crate::tp!("count.narrators", s.narrator_groups().len()),
            &hobel_icons::HEADPHONES,
            None,
            k,
            |s| s.open_route(Route::Narrators),
        ))
        .child(list_tile_card(
            "list-genres",
            crate::t!("library.genres"),
            crate::tp!("count.genres", s.genre_groups().len()),
            &hobel_icons::TAGS,
            None,
            k,
            |s| s.open_route(Route::Genres),
        ));

    for custom in &s.custom_lists {
        let id = custom.id.clone();
        let rename_id = custom.id.clone();
        let rename_name = custom.name.clone();
        let del_id = custom.id.clone();
        let trailing = row()
            .center_y()
            .gap(2.0)
            .child(
                k.focus_ring(
                    k.interactive(
                        row()
                            .key(format!("rename-list-{rename_id}"))
                            .size(44.0, 44.0)
                            .center()
                            .radius(999.0)
                            .role("button")
                            .label(crate::tf!("library.rename_item", "name" => custom.name))
                            .cursor(Cursor::Pointer)
                            .child(
                                icon(&hobel_icons::PENCIL, 16.0)
                                    .color(k.c.icon_muted)
                                    .a11y_hidden(),
                            )
                            .on_press(move |s: &mut State| {
                                s.list_name_input = hobel::TextEdit::new(&rename_name);
                                s.active_dialog = Some(ActiveDialog::RenameList(rename_id.clone()));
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
                            .key(format!("delete-list-{del_id}"))
                            .size(44.0, 44.0)
                            .center()
                            .radius(999.0)
                            .role("button")
                            .label(crate::tf!("library.delete_item", "name" => custom.name))
                            .cursor(Cursor::Pointer)
                            .child(
                                icon(&hobel_icons::TRASH_2, 16.0)
                                    .color(k.c.icon_muted)
                                    .a11y_hidden(),
                            )
                            .on_press_tx(move |s: &mut State, tx| s.delete_list(&del_id, tx)),
                    ),
                    2.0,
                    -2.0,
                ),
            );

        rows = rows.child(list_tile_card(
            &format!("custom-list-{}", custom.id),
            &custom.name,
            s.member_summary(&custom.book_ids),
            &hobel_icons::LIST,
            Some(trailing),
            k,
            move |s| s.open_route(Route::Collection(CollectionKind::CustomList(id.clone()))),
        ));
    }
    rows = rows.child(super::remote_lists::render_lists_section(s, k));

    viewport("library-lists", rows)
}

fn list_tile_card(
    key: &str,
    title: &str,
    subtitle: String,
    symbol: &'static Icon,
    trailing: Option<El>,
    k: &Kit,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let main = k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .grow(1.0)
                .min_w(0.0)
                .min_h(64.0)
                .gap(14.0)
                .center_y()
                .radius(14.0)
                .role("button")
                .label(title)
                .cursor(Cursor::Pointer)
                .child(
                    row()
                        .size(58.0, 58.0)
                        .center()
                        .radius(14.0)
                        .continuous_corners()
                        .gradient(k.c.layer_03, k.c.layer_01)
                        .border(0.75, k.c.border_muted)
                        .a11y_hidden()
                        .child(icon(symbol, 24.0).color(k.c.text_base)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(3.0)
                        .child(
                            text(title.to_string())
                                .font(ts(16.0, 650.0).leading(20.0))
                                .color(k.c.text_base)
                                .reflow()
                                .a11y_hidden(),
                        )
                        .child(
                            text(subtitle)
                                .font(ts(13.0, 450.0).leading(17.0))
                                .color(k.c.text_muted)
                                .reflow()
                                .a11y_hidden(),
                        ),
                )
                .on_press(on_press),
        ),
        2.0,
        -2.0,
    );

    row()
        .w_full()
        .center_y()
        .gap(4.0)
        .child(main)
        .child(trailing.unwrap_or_else(|| {
            icon(&hobel_icons::CHEVRON_RIGHT, 18.0)
                .color(k.c.icon_muted)
                .a11y_hidden()
        }))
}
