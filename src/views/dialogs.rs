use crate::theme::{Leading, Reflow, ts};
use hobel::{Color, Cursor, Cx, El, Icon, Tx, col, el, icon, row, text, text_input};
use hobel_kit::{Dialog, Kit};

use super::action;
use crate::State;
use crate::model::{CollectionKind, Route, SortBy, fmt_hms};
use crate::state::ActiveDialog;
#[cfg(not(target_arch = "wasm32"))]
use crate::state::download_manager::DownloadStatus;
use crate::theme::{body, cover_art, hairline};

pub fn mount(s: &State, k: &Kit, cx: &mut Cx<State>) {
    let Some(dialog) = s.active_dialog.as_ref() else {
        return;
    };
    let mut layer = Vec::new();
    match dialog {
        ActiveDialog::Sort => build_sort_dialog(s, k, &mut layer),
        ActiveDialog::Filter => super::filter_sheet::build(s, k, &mut layer),
        ActiveDialog::BookMenu(id) => build_book_menu_dialog(s, id, k, &mut layer),
        ActiveDialog::AddToList(ids) => build_add_to_list_dialog(s, ids, k, &mut layer),
        ActiveDialog::NewList(_) => build_list_name_dialog(s, None, k, &mut layer),
        ActiveDialog::RenameList(list_id) => {
            build_list_name_dialog(s, Some(list_id), k, &mut layer)
        }
    }
    for overlay in layer {
        cx.push_overlay(overlay);
    }
}

/// The resume prompt: the saved position of another device differs from this one. Mounted
/// after the player so it stays above both the player and the home screen.
pub fn mount_position_prompt(s: &State, k: &Kit, cx: &mut Cx<State>) {
    let Some(prompt) = s.position_prompt() else {
        return;
    };
    let stamp = |seconds: f64, finished: bool| {
        if finished {
            format!("{} · {}", fmt_hms(seconds), crate::t!("book.finished"))
        } else {
            fmt_hms(seconds)
        }
    };
    let remote = stamp(prompt.remote, prompt.remote_finished);
    let local = stamp(prompt.local, prompt.local_finished);
    let (title, message) = match prompt.device.as_deref().filter(|device| !device.is_empty()) {
        Some(device) => (
            crate::tf!("dialog.position_title_device", "device" => device),
            crate::tf!(
                "dialog.position_body_device",
                "title" => prompt.title,
                "device" => device,
                "remote" => remote,
                "local" => local,
            ),
        ),
        None => (
            crate::t!("dialog.position_title_other").to_owned(),
            crate::tf!(
                "dialog.position_body_other",
                "title" => prompt.title,
                "remote" => remote,
                "local" => local,
            ),
        ),
    };

    let content = col()
        .w_full()
        .padding(16.0)
        .gap(14.0)
        .child(body(message, k))
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(
                    action(
                        "position-use-remote",
                        &crate::tf!("dialog.position_continue", "time" => remote),
                        Some(&super::glyphs::PLAY),
                        true,
                        k,
                        |s, tx| s.resolve_position(true, tx),
                    )
                    .w_full(),
                )
                .child(
                    action(
                        "position-use-local",
                        &crate::tf!("dialog.position_stay", "time" => local),
                        None,
                        false,
                        k,
                        |s, tx| s.resolve_position(false, tx),
                    )
                    .w_full(),
                ),
        );

    let mut layer = Vec::new();
    Dialog::new("position-dialog", title)
        .open(true)
        .fit()
        .width(420.0)
        .on_close(|s: &mut State| s.dismiss_position())
        .child(content)
        .build(k, &mut layer);
    for overlay in layer {
        cx.push_overlay(overlay);
    }
}

fn build_sort_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let list = col()
        .w_full()
        .children(SortBy::ALL.into_iter().enumerate().map(|(i, sort)| {
            let selected = s.sort_by == sort;
            let item = k.focus_ring(
                k.interactive(
                    row()
                        .key(format!("sort-opt-{i}"))
                        .w_full()
                        .min_h(50.0)
                        .px(12.0)
                        .center_y()
                        .gap(12.0)
                        .radius(10.0)
                        .role("button")
                        .label(sort.label())
                        .checked(selected)
                        .cursor(Cursor::Pointer)
                        .child(
                            text(sort.label())
                                .font(ts(15.0, if selected { 650.0 } else { 500.0 }).leading(20.0))
                                .color(if selected {
                                    k.c.text_accent
                                } else {
                                    k.c.text_base
                                })
                                .grow(1.0)
                                .reflow()
                                .a11y_hidden(),
                        )
                        .children(selected.then(|| {
                            icon(&hobel_icons::CHECK, 18.0)
                                .color(k.c.text_accent)
                                .a11y_hidden()
                        }))
                        .on_press(move |s: &mut State| s.set_sort(sort)),
                ),
                2.0,
                -2.0,
            );
            if i + 1 == SortBy::ALL.len() {
                item
            } else {
                col().w_full().child(item).child(hairline(k))
            }
        }));

    Dialog::new("sort-dialog", crate::t!("sort.dialog_title"))
        .open(true)
        .bottom_aligned()
        .fit()
        .width(460.0)
        .on_close(|s: &mut State| s.active_dialog = None)
        .child(list)
        .build(k, layer);
}

fn build_book_menu_dialog(s: &State, id: &str, k: &Kit, layer: &mut Vec<El>) {
    let Some(book) = s.book(id) else {
        return;
    };
    let fav = s.is_favorite(id);
    let finished = book.finished;
    let in_queue = s.queue.iter().any(|q| q == id);
    let author = book.author.clone();

    let header = row()
        .w_full()
        .center_y()
        .gap(12.0)
        .pb(10.0)
        .child(cover_art(book, s.cover(id), 48.0, k))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(book.title.clone())
                        .font(ts(15.0, 650.0).leading(19.0))
                        .color(k.c.text_base)
                        .reflow(),
                )
                .child(
                    text(book.author.clone())
                        .font(ts(13.0, 450.0).leading(17.0))
                        .color(k.c.text_muted)
                        .reflow(),
                ),
        );

    let id_detail = id.to_owned();
    let id_next = id.to_owned();
    let id_queue = id.to_owned();
    let id_fav = id.to_owned();
    let id_list = id.to_owned();
    let id_fin = id.to_owned();
    let id_share = id.to_owned();
    let author_label = if author.is_empty() {
        crate::t!("dialog.more_by_author").into()
    } else {
        crate::tf!("book.by_author", "author" => author)
    };

    let mut items = col().w_full().child(header).child(hairline(k));
    if !s.already_showing(id) {
        items = items.child(menu_row(
            "bm-details",
            crate::t!("dialog.book_details"),
            &hobel_icons::BOOK_OPEN,
            k,
            move |s, tx| s.open_book(id_detail.clone(), tx),
        ));
    }
    if !author.is_empty() {
        let author_nav = author.clone();
        items = items.child(menu_row(
            "bm-author",
            &author_label,
            &hobel_icons::USER,
            k,
            move |s, _| s.open_author(author_nav.clone()),
        ));
    }
    if !book.ebook_only {
        items = items
            .child(menu_row(
                "bm-play-next",
                crate::t!("dialog.play_next"),
                &hobel_icons::LIST_ORDERED,
                k,
                move |s, tx| s.play_next(id_next.clone(), tx),
            ))
            .child(menu_row(
                "bm-queue",
                if in_queue {
                    crate::t!("dialog.remove_up_next")
                } else {
                    crate::t!("dialog.add_to_queue")
                },
                &hobel_icons::LIST_MUSIC,
                k,
                move |s, tx| {
                    if in_queue {
                        s.remove_from_queue(&id_queue, tx);
                        s.active_dialog = None;
                    } else {
                        s.add_to_queue(vec![id_queue.clone()], tx);
                    }
                },
            ));
    }
    items = items
        .child(menu_row(
            "bm-fav",
            if fav {
                crate::t!("dialog.remove_favorites")
            } else {
                crate::t!("dialog.add_favorites")
            },
            &hobel_icons::HEART,
            k,
            move |s, tx| s.toggle_favorite(&id_fav, tx),
        ))
        .child(menu_row(
            "bm-list",
            crate::t!("library.add_to_list"),
            &hobel_icons::FOLDER_PLUS,
            k,
            move |s, _| s.active_dialog = Some(ActiveDialog::AddToList(vec![id_list.clone()])),
        ))
        .child(menu_row(
            "bm-finish",
            if finished {
                crate::t!("dialog.mark_unfinished")
            } else {
                crate::t!("dialog.mark_finished")
            },
            &hobel_icons::CHECK_CIRCLE_2,
            k,
            move |s, tx| s.mark_finished(vec![id_fin.clone()], !finished, tx),
        ))
        .child(menu_row(
            "bm-share",
            crate::t!("app.share"),
            &hobel_icons::SHARE_2,
            k,
            move |s, tx| {
                s.active_dialog = None;
                s.share(&id_share, tx);
            },
        ));
    #[cfg(not(target_arch = "wasm32"))]
    let id_download = id.to_owned();
    #[cfg(not(target_arch = "wasm32"))]
    let download_row = match s.download_status(id) {
        DownloadStatus::Unavailable => None,
        DownloadStatus::NotDownloaded => Some(menu_row(
            "bm-download",
            crate::t!("download.download"),
            &hobel_icons::DOWNLOAD,
            k,
            move |s, tx| s.download_book(id_download.clone(), tx),
        )),
        DownloadStatus::Waiting | DownloadStatus::Downloading(_) => Some(menu_row(
            "bm-download",
            crate::t!("download.cancel"),
            &hobel_icons::CLOUD_OFF,
            k,
            move |s, tx| s.remove_download(&id_download, tx),
        )),
        DownloadStatus::Downloaded => Some(menu_row(
            "bm-download",
            crate::t!("download.remove"),
            &hobel_icons::TRASH_2,
            k,
            move |s, tx| s.remove_download(&id_download, tx),
        )),
    };
    let list_remove = match s.nav.active_stack().current() {
        Route::Collection(CollectionKind::CustomList(list_id)) => s
            .custom_lists
            .iter()
            .find(|list| &list.id == list_id && list.book_ids.iter().any(|b| b == id))
            .map(|list| {
                let list_id = list.id.clone();
                let book_id = id.to_owned();
                menu_row(
                    "bm-list-remove",
                    &crate::tf!("dialog.remove_from_list", "name" => list.name),
                    &hobel_icons::TRASH_2,
                    k,
                    move |s, tx| {
                        s.active_dialog = None;
                        s.remove_from_list(&list_id, &book_id, tx);
                    },
                )
            }),
        _ => None,
    };
    let items = items.children(list_remove);
    #[cfg(not(target_arch = "wasm32"))]
    let items = items.children(download_row);

    Dialog::new("book-menu-dialog", crate::t!("dialog.book_options"))
        .open(true)
        .bottom_aligned()
        .fit()
        .width(460.0)
        .on_close(|s: &mut State| s.active_dialog = None)
        .child(items)
        .build(k, layer);
}

fn build_add_to_list_dialog(s: &State, ids: &[String], k: &Kit, layer: &mut Vec<El>) {
    let ids_fav = ids.to_vec();
    let mut list = col().w_full().gap(4.0).child(menu_row(
        "add-to-fav",
        crate::t!("library.favorites"),
        &hobel_icons::HEART,
        k,
        move |s, tx| s.add_books_to_favorites(ids_fav.clone(), tx),
    ));

    for custom in &s.custom_lists {
        let list_id = custom.id.clone();
        let target_ids = ids.to_vec();
        list = list.child(menu_row(
            &format!("add-list-{}", custom.id),
            &format!("{} ({})", custom.name, custom.book_ids.len()),
            &hobel_icons::LIST,
            k,
            move |s, tx| s.add_books_to_list(&list_id, target_ids.clone(), tx),
        ));
    }

    let ids_new = ids.to_vec();
    list = list.child(hairline(k)).child(menu_row(
        "add-new-list",
        crate::t!("dialog.create_new_list"),
        &hobel_icons::PLUS,
        k,
        move |s, _| {
            s.list_name_input = hobel::TextEdit::new("");
            s.active_dialog = Some(ActiveDialog::NewList(ids_new.clone()));
        },
    ));

    Dialog::new("add-to-list-dialog", crate::t!("library.add_to_list"))
        .open(true)
        .bottom_aligned()
        .fit()
        .width(460.0)
        .on_close(|s: &mut State| s.active_dialog = None)
        .child(list)
        .build(k, layer);
}

fn build_list_name_dialog(s: &State, rename_id: Option<&str>, k: &Kit, layer: &mut Vec<El>) {
    let title = if rename_id.is_some() {
        crate::t!("dialog.rename_list")
    } else {
        crate::t!("library.new_list")
    };
    let rename_submit = rename_id.map(str::to_owned);
    let rename_btn = rename_id.map(str::to_owned);

    let input = text_input(&s.list_name_input, ts(15.0, 450.0).leading(20.0))
        .key("list-name-input")
        .single_line()
        .w_full()
        .min_h(48.0)
        .px(14.0)
        .py(12.0)
        .radius(12.0)
        .fill(k.c.layer_02)
        .color(k.c.text_base)
        .placeholder(crate::t!("dialog.list_placeholder"), k.c.text_faint)
        .caret(k.c.text_accent, k.selection())
        .label(crate::t!("dialog.list_label"))
        .on_edit(|s: &mut State| &mut s.list_name_input)
        .on_submit(move |s: &mut State, tx| {
            if let Some(id) = &rename_submit {
                s.rename_list(id, tx);
            } else {
                s.create_list(tx);
            }
        });

    let save_label = if rename_btn.is_some() {
        crate::t!("app.save")
    } else {
        crate::t!("dialog.create_list")
    };
    let save = k.focus_ring(
        k.interactive(
            row()
                .key("save-list-name")
                .w_full()
                .min_h(48.0)
                .center()
                .radius(999.0)
                .fill(k.c.bg_accent)
                .role("button")
                .label(save_label)
                .cursor(Cursor::Pointer)
                .child(
                    text(save_label)
                        .font(ts(15.0, 650.0).leading(20.0))
                        .color(k.c.submit_fg)
                        .a11y_hidden(),
                )
                .on_press_tx(move |s: &mut State, tx| {
                    if let Some(id) = &rename_btn {
                        s.rename_list(id, tx);
                    } else {
                        s.create_list(tx);
                    }
                }),
        ),
        2.0,
        -2.0,
    );

    let content = col()
        .w_full()
        .gap(14.0)
        .child(body(crate::t!("dialog.list_help"), k))
        .child(input)
        .child(save);

    Dialog::new("list-name-dialog", title)
        .open(true)
        .fit()
        .width(420.0)
        .on_close(|s: &mut State| s.active_dialog = None)
        .child(content)
        .build(k, layer);
}

pub fn menu_row(
    key: &str,
    label: &str,
    symbol: &'static Icon,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .w_full()
                .min_h(50.0)
                .px(10.0)
                .gap(14.0)
                .center_y()
                .radius(10.0)
                .role("button")
                .label(label)
                .cursor(Cursor::Pointer)
                .child(icon(symbol, 20.0).color(k.c.text_base).a11y_hidden())
                .child(
                    text(label.to_string())
                        .font(ts(15.0, 500.0).leading(20.0))
                        .color(k.c.text_base)
                        .grow(1.0)
                        .reflow()
                        .a11y_hidden(),
                )
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
}

pub fn collection_title(s: &State, kind: &CollectionKind) -> String {
    match kind {
        CollectionKind::Favorites => crate::t!("library.favorites").into(),
        CollectionKind::Queue => crate::t!("library.up_next").into(),
        CollectionKind::RecentlyAdded => crate::t!("library.recently_added").into(),
        CollectionKind::InProgress => crate::t!("browse.route_in_progress").into(),
        CollectionKind::Series(name) => name.clone(),
        CollectionKind::Author(name) | CollectionKind::Narrator(name) => name.clone(),
        CollectionKind::Genre(name) => name.clone(),
        CollectionKind::CustomList(id) => s
            .custom_lists
            .iter()
            .find(|l| &l.id == id)
            .map(|l| l.name.clone())
            .unwrap_or_else(|| crate::t!("browse.route_custom_list").into()),
    }
}

pub fn route_title(s: &State, route: &Route) -> String {
    match route {
        Route::Root | Route::BookDetail(_) => String::new(),
        Route::Series => crate::t!("library.series").into(),
        Route::Authors => crate::t!("library.authors").into(),
        Route::Genres => crate::t!("library.genres").into(),
        Route::Collection(kind) => collection_title(s, kind),
    }
}

#[allow(dead_code)]
pub fn subtle_badge(label: impl Into<String>, color: Color) -> El {
    el().px(8.0)
        .py(3.0)
        .radius(999.0)
        .fill(color.alpha(0.18))
        .child(text(label).font(ts(11.5, 600.0).leading(14.0)).color(color))
}
