use crate::theme::{Leading, Reflow, ts};
use hobel::{Color, Cursor, Cx, El, Icon, ScrollSpec, Tx, col, el, icon, row, text, text_input};
use hobel_kit::{ControlSize, Dialog, IconButton, IconButtonVariant, Kit};

use super::action;
use crate::State;
use crate::model::{CollectionKind, Route, SortBy, fmt_hms};
use crate::state::ActiveDialog;
use crate::state::download_manager::DownloadStatus;
use crate::theme::{body, cover_art, hairline};

pub fn mount(s: &State, k: &Kit, cx: &mut Cx<State>) {
    let Some(dialog) = s.active_dialog.as_ref() else {
        return;
    };
    let mut layer = Vec::new();
    let compact = cx.window_size().0 < 560.0;
    let [top_inset, _, bottom_inset, _] = cx.safe_area();
    let max_h = (cx.window_size().1 - top_inset - 24.0).max(240.0);
    match dialog {
        ActiveDialog::Sort => build_sort_dialog(s, k, compact, bottom_inset, max_h, &mut layer),
        ActiveDialog::Filter => super::filter_sheet::build(s, k, &mut layer),
        ActiveDialog::ResetProgress(id) => {
            let synced = s.progress_sync_enabled()
                && (s.server_copies.contains_key(id)
                    || s.book(id).is_some_and(|b| b.remote_id.is_some()));
            let message = if synced {
                crate::t!("dialog.reset_sync")
            } else {
                crate::t!("dialog.reset_local")
            };
            let id = id.clone();
            Dialog::new("reset-progress", crate::t!("dialog.reset"))
                .open(true)
                .fit()
                .width(420.0)
                .on_close(|s: &mut State| s.active_dialog = None)
                .child(
                    col()
                        .padding(16.0)
                        .gap(12.0)
                        .child(body(message, k))
                        .child(action(
                            "confirm-reset",
                            crate::t!("dialog.reset"),
                            None,
                            true,
                            k,
                            move |s, tx| s.reset_progress(&id, tx),
                        ))
                        .child(action(
                            "cancel-reset",
                            crate::t!("app.cancel"),
                            None,
                            false,
                            k,
                            |s, _| s.active_dialog = None,
                        )),
                )
                .build(k, &mut layer);
        }
        ActiveDialog::BookMenu(id) => {
            build_book_menu_dialog(s, id, k, compact, bottom_inset, max_h, &mut layer)
        }
        ActiveDialog::AddToList(ids) => {
            build_add_to_list_dialog(s, ids, k, compact, bottom_inset, max_h, &mut layer)
        }
        ActiveDialog::NewList(_) => build_list_name_dialog(s, None, k, &mut layer),
        ActiveDialog::RenameList(list_id) => {
            build_list_name_dialog(s, Some(list_id), k, &mut layer)
        }
        ActiveDialog::ShareBook(id) => super::shares::build(s, id, k, &mut layer),
        ActiveDialog::OpenShareLink => super::shares::build_open_link(s, k, &mut layer),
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

fn build_sort_dialog(
    s: &State,
    k: &Kit,
    compact: bool,
    bottom_inset: f32,
    max_h: f32,
    layer: &mut Vec<El>,
) {
    let list = col()
        .w_full()
        .children(SortBy::ALL.into_iter().enumerate().map(|(i, sort)| {
            let selected = s.sort_by == sort;
            let item = k.focus_ring(
                k.interactive(
                    row()
                        .key(format!("sort-opt-{i}"))
                        .w_full()
                        .min_h(44.0)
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

    mount_sheet_or_dialog(
        "sort-dialog",
        &crate::t!("sort.dialog_title"),
        list,
        460.0,
        compact,
        bottom_inset,
        max_h,
        k,
        layer,
    );
}

fn build_book_menu_dialog(
    s: &State,
    id: &str,
    k: &Kit,
    compact: bool,
    bottom_inset: f32,
    max_h: f32,
    layer: &mut Vec<El>,
) {
    let Some(book) = s.book(id) else {
        return;
    };
    let fav = s.is_favorite(id);
    let finished = book.finished;
    let in_queue = s.queue.iter().any(|q| q == id);
    let authors = book.author_entries();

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
    let mut items = col().w_full().child(header).child(hairline(k));
    if !s.already_showing(id) {
        items = items.child(menu_row(
            "bm-details",
            crate::t!("dialog.book_details"),
            &hobel_icons::BOOK_OPEN,
            k,
            move |s, tx| s.open_book(id_detail.clone(), tx),
        ));
        if book.has_readable_ebook() {
            let id_read = id.to_owned();
            let read_label = if book.reading_in_progress() {
                crate::t!("book.continue_reading")
            } else {
                crate::t!("book.read")
            };
            items = items.child(menu_row(
                "bm-read",
                read_label,
                &hobel_icons::BOOK_OPEN,
                k,
                move |s, tx| s.open_reader(id_read.clone(), tx),
            ));
        }
    }
    for (i, person) in authors.into_iter().enumerate() {
        let key = if i == 0 {
            "bm-author".to_owned()
        } else {
            format!("bm-author-{i}")
        };
        let label = crate::tf!("book.by_author", "author" => person.name);
        let author_nav = person.name;
        items = items.child(menu_row(
            &key,
            &label,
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
        .child(progress_actions(s, id, k))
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
                s.open_share_dialog(&id_share, tx);
            },
        ));
    let id_download = id.to_owned();
    let (download_retry_row, download_row) = match s.download_status(id) {
        DownloadStatus::Unavailable => (None, None),
        DownloadStatus::NotDownloaded => (
            None,
            Some(menu_row(
                "bm-download",
                crate::t!("download.download"),
                &hobel_icons::DOWNLOAD,
                k,
                move |s, tx| s.download_book(id_download.clone(), tx),
            )),
        ),
        DownloadStatus::Preparing
        | DownloadStatus::Queued
        | DownloadStatus::WaitingForWifi
        | DownloadStatus::Downloading(_) => (
            None,
            Some(menu_row(
                "bm-download",
                crate::t!("download.cancel"),
                &hobel_icons::CLOUD_OFF,
                k,
                move |s, tx| s.remove_download(&id_download, tx),
            )),
        ),
        DownloadStatus::Failed => {
            let id_retry = id_download.clone();
            (
                Some(menu_row(
                    "bm-download-retry",
                    crate::t!("download.retry"),
                    &hobel_icons::REFRESH_CW,
                    k,
                    move |s, tx| s.retry_download(&id_retry, tx),
                )),
                Some(menu_row(
                    "bm-download",
                    crate::t!("download.remove"),
                    &hobel_icons::TRASH_2,
                    k,
                    move |s, tx| s.remove_download(&id_download, tx),
                )),
            )
        }
        DownloadStatus::Downloaded => (
            None,
            Some(menu_row(
                "bm-download",
                crate::t!("download.remove"),
                &hobel_icons::TRASH_2,
                k,
                move |s, tx| s.remove_download(&id_download, tx),
            )),
        ),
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
        Route::RemoteList { source_id, list_id } => s
            .remote_list(source_id, list_id)
            .filter(|list| s.can_edit_remote_list(source_id, list.kind))
            .and_then(|list| {
                let item = s.remote_identity_for(id, source_id)?;
                list.items
                    .iter()
                    .any(|entry| entry.item_ref() == item)
                    .then(|| {
                        let sid = list.source_id.clone();
                        let lid = list.id.clone();
                        let name = list.name.clone();
                        menu_row(
                            "bm-list-remove",
                            &crate::tf!("dialog.remove_from_list", "name" => name),
                            &hobel_icons::TRASH_2,
                            k,
                            move |s, tx| {
                                s.active_dialog = None;
                                s.remove_item_from_remote_list(&sid, &lid, item.clone(), tx);
                            },
                        )
                    })
            }),
        _ => None,
    };
    let items = items.children(list_remove);
    let items = items.children(download_retry_row).children(download_row);

    mount_sheet_or_dialog(
        "book-menu-dialog",
        &crate::t!("dialog.book_options"),
        items,
        460.0,
        compact,
        bottom_inset,
        max_h,
        k,
        layer,
    );
}

fn build_add_to_list_dialog(
    s: &State,
    ids: &[String],
    k: &Kit,
    compact: bool,
    bottom_inset: f32,
    max_h: f32,
    layer: &mut Vec<El>,
) {
    let ids_fav = ids.to_vec();
    let mut list = col().w_full().gap(4.0).child(menu_row(
        "add-to-fav",
        crate::t!("library.favorites"),
        &hobel_icons::HEART,
        k,
        move |s, tx| s.add_books_to_favorites(ids_fav.clone(), tx),
    ));
    list = list.children(super::remote_lists::add_to_list_section(s, ids, k));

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

    mount_sheet_or_dialog(
        "add-to-list-dialog",
        &crate::t!("library.add_to_list"),
        list,
        460.0,
        compact,
        bottom_inset,
        max_h,
        k,
        layer,
    );
}

#[allow(clippy::too_many_arguments)]
fn mount_sheet_or_dialog(
    key: &str,
    title: &str,
    body_el: El,
    width: f32,
    compact: bool,
    bottom_inset: f32,
    max_h: f32,
    k: &Kit,
    layer: &mut Vec<El>,
) {
    if !compact {
        Dialog::new(key, title)
            .open(true)
            .fit()
            .width(width)
            .on_close(|s: &mut State| s.active_dialog = None)
            .child(body_el)
            .build(k, layer);
        return;
    }
    let title_font = ts(17.0, 650.0).leading(22.0);
    let close_label = hobel::labels::label(hobel::Label::Close);
    let close_btn = IconButton::new(k.glyph.close)
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Regular)
        .label(close_label)
        .on_press(|s: &mut State| s.active_dialog = None)
        .build(k)
        .key("close")
        .min_w(44.0)
        .min_h(44.0);
    let header = row()
        .key("header")
        .w_full()
        .pt(14.0)
        .pb(8.0)
        .px(16.0)
        .center_y()
        .gap(8.0)
        .child(
            text(title.to_owned())
                .font(title_font)
                .color(k.c.text_base)
                .wrap()
                .grow(1.0)
                .shrink(),
        )
        .child(close_btn);
    let body = col()
        .key("body")
        .w_full()
        .shrink()
        .min_h(0.0)
        .px(16.0)
        .pb(16.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_edge_fade(12.0)
        .child(body_el);
    let panel = k.elevate(
        col()
            .key(format!("{key}-dialog"))
            .role("dialog")
            .label(title.to_owned())
            .w_full()
            .max_h(max_h)
            .shrink()
            .min_h(0.0)
            .pb(bottom_inset)
            .corners([22.0, 22.0, 0.0, 0.0])
            .continuous_corners()
            .fill(k.c.layer_01)
            .child(header)
            .child(body)
            .token_motion(k.motion.overlay)
            .modal(true, |s: &mut State| s.active_dialog = None)
            .modal_click_outside(true),
        &k.elevation.overlay,
    );
    layer.push(
        el().key(format!("{key}-scrim"))
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(k.c.scrim)
            .token_motion(k.motion.overlay)
            .a11y_hidden(),
    );
    layer.push(
        col()
            .key(format!("{key}-layer"))
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .justify_end()
            .items_center()
            .child(panel),
    );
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

pub(super) fn progress_actions(s: &State, id: &str, k: &Kit) -> El {
    let hide_id = id.to_owned();
    let reset_id = id.to_owned();
    let label = if s.hidden_from_continue(id) {
        crate::t!("dialog.show_continue")
    } else {
        crate::t!("dialog.hide_continue")
    };
    col()
        .w_full()
        .child(menu_row(
            "toggle-continue",
            label,
            &hobel_icons::LIST,
            k,
            move |s, tx| {
                s.toggle_continue_visibility(&hide_id);
                if s.player_panel == crate::state::PlayerPanel::Overflow {
                    s.set_player_panel(crate::state::PlayerPanel::Main, tx);
                }
            },
        ))
        .child(menu_row(
            "reset-position",
            crate::t!("dialog.reset"),
            &hobel_icons::ROTATE_CCW,
            k,
            move |s, tx| {
                s.close_player(tx);
                s.active_dialog = Some(ActiveDialog::ResetProgress(reset_id.clone()));
            },
        ))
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
        Route::Reader(_) => crate::t!("book.read").into(),
        Route::Root | Route::BookDetail(_) => String::new(),
        Route::PodcastShow(source_id, show_id) => s
            .podcast_show(source_id, show_id)
            .map(|show| show.title.clone())
            .unwrap_or_else(|| crate::t!("podcast.show_title").into()),
        Route::Series => crate::t!("library.series").into(),
        Route::Authors => crate::t!("library.authors").into(),
        Route::Narrators => crate::t!("library.narrators").into(),
        Route::Genres => crate::t!("library.genres").into(),
        Route::Collection(kind) => collection_title(s, kind),
        Route::RemoteList { source_id, list_id } => s.remote_list_title(source_id, list_id),
        Route::ServerAdmin(source_id) => s.admin_screen_title(source_id),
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
