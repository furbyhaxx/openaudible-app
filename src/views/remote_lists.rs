use hobel::{Color, Cursor, Cx, El, Icon, ScrollSpec, Tx, col, icon, row, text, text_input};
use hobel_kit::{Dialog, EmptyState, Kit};

use super::dialogs::{menu_row, subtle_badge};
use super::{action, circle_icon_button, margins};
use crate::State;
use crate::model::{Book, Route, fmt_duration_short};
use crate::state::{RemoteList, RemoteListDialog, RemoteListItem, RemoteListKind};
use crate::theme::{Leading, Reflow, body, cover_art, hairline, heading, ts};

pub fn render_lists_section(s: &State, k: &Kit) -> El {
    let enabled_servers: Vec<&crate::sources::ServerSourceConfig> =
        s.server_sources.iter().filter(|srv| srv.enabled).collect();
    let lists = s.visible_remote_lists();
    if enabled_servers.is_empty() && lists.is_empty() {
        return col();
    }

    let mut section = col()
        .key("remote-lists-section")
        .w_full()
        .pt(8.0)
        .gap(12.0)
        .child(hairline(k))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(heading(crate::t!("remote_lists.section_title"), 18.0, k).grow(1.0))
                .child(circle_icon_button(
                    "refresh-remote-lists",
                    crate::t!("remote_lists.refresh_lists"),
                    &hobel_icons::REFRESH_CW,
                    k,
                    |s, tx| s.refresh_all_remote_lists(tx),
                )),
        );

    let playlist_source = enabled_servers
        .iter()
        .find(|srv| s.can_edit_remote_list(&srv.id, RemoteListKind::Playlist))
        .map(|srv| srv.id.clone());
    let collection_source = enabled_servers
        .iter()
        .find(|srv| s.can_edit_remote_list(&srv.id, RemoteListKind::Collection))
        .map(|srv| srv.id.clone());

    if playlist_source.is_some() || collection_source.is_some() {
        let mut create_row = row().w_full().flex_wrap().gap(8.0);
        if let Some(src_id) = playlist_source {
            create_row = create_row.child(pill_button(
                "new-remote-playlist",
                crate::t!("remote_lists.new_playlist"),
                &hobel_icons::PLUS,
                k,
                move |s, tx| {
                    s.open_new_remote_list_dialog(
                        src_id.clone(),
                        RemoteListKind::Playlist,
                        Vec::new(),
                        tx,
                    );
                },
            ));
        }
        if let Some(src_id) = collection_source {
            create_row = create_row.child(pill_button(
                "new-remote-collection",
                crate::t!("remote_lists.new_collection"),
                &hobel_icons::FOLDER_PLUS,
                k,
                move |s, tx| {
                    s.open_new_remote_list_dialog(
                        src_id.clone(),
                        RemoteListKind::Collection,
                        Vec::new(),
                        tx,
                    );
                },
            ));
        }
        section = section.child(create_row);
    }

    if !s.network_status.online() {
        section = section.child(notice_banner(
            "remote-lists-offline-notice",
            crate::t!("remote_lists.offline_read_only"),
            k,
        ));
    }

    if lists.is_empty() {
        return section.child(
            text(crate::t!("remote_lists.empty"))
                .key("remote-lists-empty")
                .font(ts(13.5, 450.0).leading(18.0))
                .color(k.c.text_muted)
                .wrap(),
        );
    }

    for list in lists {
        let src_open = list.source_id.clone();
        let id_open = list.id.clone();
        let src_ren = list.source_id.clone();
        let id_ren = list.id.clone();
        let src_del = list.source_id.clone();
        let id_del = list.id.clone();

        let can_edit = s.can_edit_remote_list(&list.source_id, list.kind);
        let can_delete = s.can_delete_remote_list(&list.source_id, list.kind);
        let read_only = list.kind == RemoteListKind::Collection
            && !s.can_manage_remote_list(&list.source_id, list.kind);

        let trailing = if can_edit || can_delete {
            let mut tr = row().center_y().gap(2.0);
            if can_edit {
                tr = tr.child(small_icon_btn(
                    &format!("rename-remote-list-{}", list.id),
                    &crate::tf!("library.rename_item", "name" => list.name),
                    &hobel_icons::PENCIL,
                    k.c.icon_muted,
                    false,
                    k,
                    move |s, tx| {
                        s.open_rename_remote_list_dialog(src_ren.clone(), id_ren.clone(), tx);
                    },
                ));
            }
            if can_delete {
                tr = tr.child(small_icon_btn(
                    &format!("delete-remote-list-{}", list.id),
                    &crate::tf!("library.delete_item", "name" => list.name),
                    &hobel_icons::TRASH_2,
                    k.c.icon_muted,
                    false,
                    k,
                    move |s, tx| {
                        s.open_delete_remote_list_dialog(src_del.clone(), id_del.clone(), tx);
                    },
                ));
            }
            Some(tr)
        } else if read_only {
            Some(
                row()
                    .center_y()
                    .gap(6.0)
                    .child(subtle_badge(
                        crate::t!("remote_lists.badge_read_only"),
                        k.c.text_muted,
                    ))
                    .child(
                        icon(&hobel_icons::CHEVRON_RIGHT, 18.0)
                            .color(k.c.icon_muted)
                            .a11y_hidden(),
                    ),
            )
        } else {
            None
        };

        let symbol = match list.kind {
            RemoteListKind::Collection => &hobel_icons::LIBRARY,
            RemoteListKind::Playlist => &hobel_icons::LIST_ORDERED,
        };
        section = section.child(remote_list_card(
            &format!("remote-list-{}-{}", list.source_id, list.id),
            &list.name,
            s.remote_list_summary(list),
            symbol,
            trailing,
            k,
            move |s| {
                s.open_route(Route::RemoteList {
                    source_id: src_open.clone(),
                    list_id: id_open.clone(),
                });
            },
        ));
    }

    section
}

pub fn render_detail(
    s: &State,
    source_id: &str,
    list_id: &str,
    k: &Kit,
    width: f32,
    bottom_pad: f32,
) -> El {
    let pad = margins(width);
    let Some(list) = s.remote_list(source_id, list_id) else {
        return col()
            .key("remote-list-missing")
            .w_full()
            .grow(1.0)
            .pb(bottom_pad)
            .child(
                EmptyState::new(crate::t!("remote_lists.deleted_on_server"))
                    .icon(&hobel_icons::LIST_ORDERED)
                    .build(k),
            );
    };

    let editable = s.can_edit_remote_list(source_id, list.kind);
    let deletable = s.can_delete_remote_list(source_id, list.kind);
    let busy = s.is_remote_list_busy(source_id, list_id);
    let block_reason = s.remote_edit_block_reason(source_id, list.kind);

    let playable_ids: Vec<String> = list
        .items
        .iter()
        .filter_map(|item| {
            s.resolve_remote_list_item(source_id, item)
                .filter(|b| !b.ebook_only)
                .map(|b| b.id.clone())
        })
        .collect();
    let has_playable = !playable_ids.is_empty();

    let kind_label = match list.kind {
        RemoteListKind::Collection => crate::t!("remote_lists.kind_collection"),
        RemoteListKind::Playlist => crate::t!("remote_lists.kind_playlist"),
    };
    let source_name = s.remote_source_name(source_id);

    let mut header = col()
        .w_full()
        .pt(10.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .flex_wrap()
                .center_y()
                .gap(8.0)
                .child(subtle_badge(
                    format!("{kind_label} · {source_name}"),
                    k.c.text_accent,
                ))
                .children(
                    (list.kind == RemoteListKind::Collection
                        && !s.can_manage_remote_list(source_id, list.kind))
                    .then(|| {
                        subtle_badge(crate::t!("remote_lists.badge_read_only"), k.c.text_muted)
                    }),
                ),
        )
        .child(
            text(s.remote_list_summary(list))
                .key("remote-list-summary")
                .font(ts(13.5, 500.0).leading(18.0))
                .color(k.c.text_muted),
        );

    if !list.description.trim().is_empty() {
        header = header.child(body(list.description.clone(), k));
    }
    if let Some(reason) = block_reason {
        header = header.child(notice_banner("remote-list-block-notice", reason, k));
    }

    let src_play = source_id.to_owned();
    let id_play = list_id.to_owned();
    let queue_ids = playable_ids;
    let src_ren = source_id.to_owned();
    let id_ren = list_id.to_owned();
    let src_del = source_id.to_owned();
    let id_del = list_id.to_owned();

    let mut actions = row().w_full().flex_wrap().gap(8.0).child(action(
        "remote-list-play",
        crate::t!("remote_lists.play_list"),
        Some(&super::glyphs::PLAY),
        true,
        k,
        move |s, tx| {
            if has_playable {
                s.play_remote_list(&src_play, &id_play, 0, tx);
            } else {
                s.toast(crate::t!("remote_lists.nothing_playable"), tx);
            }
        },
    ));
    if has_playable {
        actions = actions.child(action(
            "remote-list-queue",
            crate::t!("remote_lists.add_to_queue"),
            Some(&hobel_icons::LIST_MUSIC),
            false,
            k,
            move |s, tx| s.add_to_queue(queue_ids.clone(), tx),
        ));
    }
    if editable {
        actions = actions.child(action(
            "remote-list-rename",
            crate::t!("remote_lists.rename_action"),
            Some(&hobel_icons::PENCIL),
            false,
            k,
            move |s, tx| s.open_rename_remote_list_dialog(src_ren.clone(), id_ren.clone(), tx),
        ));
    }
    if deletable {
        actions = actions.child(action(
            "remote-list-delete",
            crate::t!("app.remove"),
            Some(&hobel_icons::TRASH_2),
            false,
            k,
            move |s, tx| s.open_delete_remote_list_dialog(src_del.clone(), id_del.clone(), tx),
        ));
    }
    header = header.child(actions);

    let mut items_col = col().key("remote-list-items").w_full().pb(bottom_pad);
    if list.items.is_empty() {
        items_col = items_col.child(
            EmptyState::new(crate::t!("remote_lists.empty_title"))
                .icon(&hobel_icons::BOOK_OPEN)
                .description(crate::t!("remote_lists.empty_desc"))
                .build(k),
        );
    } else {
        let total = list.items.len();
        for (idx, item) in list.items.iter().enumerate() {
            let row_el = match s.resolve_remote_list_item(source_id, item) {
                Some(book) => {
                    render_available_row(s, list, idx, total, item, book, editable, busy, k)
                }
                None => render_unavailable_row(list, idx, total, item, editable, busy, k),
            };
            items_col = items_col.child(row_el);
            if idx + 1 < total {
                items_col = items_col.child(hairline(k));
            }
        }
    }

    col()
        .key("remote-list-view")
        .w_full()
        .h_full()
        .min_h(0.0)
        .px(pad)
        .gap(12.0)
        .scroll(ScrollSpec::default())
        .child(header)
        .child(items_col)
}

#[allow(clippy::too_many_arguments)]
fn render_available_row(
    s: &State,
    list: &RemoteList,
    idx: usize,
    total: usize,
    item: &RemoteListItem,
    book: &Book,
    editable: bool,
    busy: bool,
    k: &Kit,
) -> El {
    let book_id = book.id.clone();
    let is_episode = book.episode_id.is_some();
    let src_tap = list.source_id.clone();
    let lid_tap = list.id.clone();
    let src_play = list.source_id.clone();
    let lid_play = list.id.clone();

    let subtitle = if book.author.is_empty() {
        book.narrator.clone()
    } else {
        book.author.clone()
    };

    let main = k.focus_ring(
        k.interactive(
            row()
                .key(format!("remote-item-{idx}"))
                .grow(1.0)
                .min_w(0.0)
                .min_h(68.0)
                .py(8.0)
                .gap(12.0)
                .center_y()
                .radius(12.0)
                .role("button")
                .label(book.title.clone())
                .cursor(Cursor::Pointer)
                .child(cover_art(book, s.cover(&book.id), 54.0, k))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(3.0)
                        .child(
                            text(book.title.clone())
                                .w_full()
                                .font(ts(15.0, 650.0).leading(19.0))
                                .color(k.c.text_base)
                                .wrap()
                                .max_lines(2)
                                .a11y_hidden(),
                        )
                        .child(
                            row()
                                .w_full()
                                .center_y()
                                .gap(6.0)
                                .children(is_episode.then(|| {
                                    subtle_badge(
                                        crate::t!("remote_lists.badge_episode"),
                                        k.c.text_accent,
                                    )
                                }))
                                .children((!subtitle.is_empty()).then(|| {
                                    text(subtitle)
                                        .font(ts(13.0, 450.0).leading(17.0))
                                        .color(k.c.text_muted)
                                        .reflow()
                                        .a11y_hidden()
                                })),
                        )
                        .child(
                            text(fmt_duration_short(book.duration))
                                .font(ts(12.5, 450.0).leading(16.0))
                                .color(k.c.text_muted)
                                .a11y_hidden(),
                        ),
                )
                .on_press_tx(move |s: &mut State, tx| {
                    if is_episode {
                        s.play_remote_list(&src_tap, &lid_tap, idx, tx);
                    } else {
                        s.open_book(book_id.clone(), tx);
                    }
                }),
        ),
        2.0,
        -2.0,
    );

    let mut trailing = row().center_y().gap(2.0);
    if !book.ebook_only {
        trailing = trailing.child(small_icon_btn(
            &format!("remote-item-play-{idx}"),
            &crate::tf!("remote_lists.play_from_here", "title" => book.title),
            &super::glyphs::PLAY,
            k.c.text_accent,
            false,
            k,
            move |s, tx| s.play_remote_list(&src_play, &lid_play, idx, tx),
        ));
    }
    if editable {
        trailing = append_edit_controls(trailing, list, idx, total, item, &book.title, busy, k);
    }

    row()
        .w_full()
        .center_y()
        .gap(4.0)
        .child(main)
        .child(trailing)
}

fn render_unavailable_row(
    list: &RemoteList,
    idx: usize,
    total: usize,
    item: &RemoteListItem,
    editable: bool,
    busy: bool,
    k: &Kit,
) -> El {
    let title = if !item.title.trim().is_empty() {
        item.title.clone()
    } else {
        crate::tf!("remote_lists.unavailable_fallback", "id" => item.library_item_id)
    };
    let mut badges = row().center_y().gap(6.0).child(subtle_badge(
        crate::t!("remote_lists.badge_unavailable"),
        k.c.text_muted,
    ));
    if item.is_episode() {
        badges = badges.child(subtle_badge(
            crate::t!("remote_lists.badge_episode"),
            k.c.text_muted,
        ));
    }
    if !item.subtitle.trim().is_empty() {
        badges = badges.child(
            text(item.subtitle.clone())
                .font(ts(12.5, 450.0).leading(16.0))
                .color(k.c.text_muted)
                .reflow(),
        );
    }

    let mut row_el = row()
        .key(format!("remote-item-unavailable-{idx}"))
        .w_full()
        .min_h(68.0)
        .py(8.0)
        .gap(12.0)
        .center_y()
        .child(
            row()
                .size(54.0, 54.0)
                .center()
                .radius(12.0)
                .continuous_corners()
                .fill(k.c.layer_02)
                .border(0.75, k.c.border_muted)
                .a11y_hidden()
                .child(icon(&hobel_icons::CLOUD_OFF, 22.0).color(k.c.text_muted)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(4.0)
                .child(
                    text(title.clone())
                        .w_full()
                        .font(ts(15.0, 600.0).leading(19.0))
                        .color(k.c.text_muted)
                        .wrap()
                        .max_lines(2),
                )
                .child(badges),
        );

    if editable {
        row_el = row_el.child(append_edit_controls(
            row().center_y().gap(2.0),
            list,
            idx,
            total,
            item,
            &title,
            busy,
            k,
        ));
    }
    row_el
}

#[allow(clippy::too_many_arguments)]
fn append_edit_controls(
    mut trailing: El,
    list: &RemoteList,
    idx: usize,
    total: usize,
    item: &RemoteListItem,
    title: &str,
    busy: bool,
    k: &Kit,
) -> El {
    let src_up = list.source_id.clone();
    let lid_up = list.id.clone();
    let src_dn = list.source_id.clone();
    let lid_dn = list.id.clone();
    let src_rm = list.source_id.clone();
    let lid_rm = list.id.clone();
    let item_ref = item.item_ref();

    trailing = trailing
        .child(small_icon_btn(
            &format!("remote-item-up-{idx}"),
            &crate::tf!("remote_lists.move_up", "title" => title),
            &hobel_icons::CHEVRON_UP,
            k.c.icon_muted,
            busy || idx == 0,
            k,
            move |s, tx| s.move_remote_list_item(&src_up, &lid_up, idx, idx - 1, tx),
        ))
        .child(small_icon_btn(
            &format!("remote-item-down-{idx}"),
            &crate::tf!("remote_lists.move_down", "title" => title),
            &hobel_icons::CHEVRON_DOWN,
            k.c.icon_muted,
            busy || idx + 1 >= total,
            k,
            move |s, tx| s.move_remote_list_item(&src_dn, &lid_dn, idx, idx + 1, tx),
        ))
        .child(small_icon_btn(
            &format!("remote-item-remove-{idx}"),
            &crate::tf!("remote_lists.remove_item", "title" => title),
            &hobel_icons::TRASH_2,
            k.c.icon_muted,
            busy,
            k,
            move |s, tx| s.remove_item_from_remote_list(&src_rm, &lid_rm, item_ref.clone(), tx),
        ));
    trailing
}

pub fn add_to_list_section(s: &State, ids: &[String], k: &Kit) -> Option<El> {
    let enabled_servers: Vec<&crate::sources::ServerSourceConfig> =
        s.server_sources.iter().filter(|srv| srv.enabled).collect();
    if enabled_servers.is_empty() {
        return None;
    }

    let mut out = col().w_full().gap(4.0).child(hairline(k)).child(
        text(crate::t!("remote_lists.server_lists_header"))
            .font(ts(12.5, 650.0).leading(16.0))
            .color(k.c.text_muted)
            .px(10.0)
            .pt(6.0),
    );

    let mut any_row = false;
    for list in s.visible_remote_lists() {
        if !s.can_edit_remote_list(&list.source_id, list.kind) {
            continue;
        }
        let has_match = ids.iter().any(|id| {
            s.remote_identity_for(id, &list.source_id)
                .is_some_and(|r| list.kind == RemoteListKind::Playlist || r.episode_id.is_none())
        });
        if !has_match {
            continue;
        }
        any_row = true;
        let sid = list.source_id.clone();
        let lid = list.id.clone();
        let target_ids = ids.to_vec();
        let symbol = match list.kind {
            RemoteListKind::Collection => &hobel_icons::LIBRARY,
            RemoteListKind::Playlist => &hobel_icons::LIST_ORDERED,
        };
        let label = format!(
            "{} ({}) · {}",
            list.name,
            list.items.len(),
            s.remote_source_name(&list.source_id)
        );
        out = out.child(menu_row(
            &format!("add-remote-list-{}", list.id),
            &label,
            symbol,
            k,
            move |s, tx| s.add_books_to_remote_list(&sid, &lid, target_ids.clone(), tx),
        ));
    }

    for srv in enabled_servers {
        let has_any = ids
            .iter()
            .any(|id| s.remote_identity_for(id, &srv.id).is_some());
        let has_book = ids.iter().any(|id| {
            s.remote_identity_for(id, &srv.id)
                .is_some_and(|r| r.episode_id.is_none())
        });
        if has_any && s.can_edit_remote_list(&srv.id, RemoteListKind::Playlist) {
            any_row = true;
            let sid = srv.id.clone();
            let target_ids = ids.to_vec();
            out = out.child(menu_row(
                &format!("add-new-remote-playlist-{}", srv.id),
                crate::t!("remote_lists.create_new_playlist"),
                &hobel_icons::PLUS,
                k,
                move |s, tx| {
                    s.open_new_remote_list_dialog(
                        sid.clone(),
                        RemoteListKind::Playlist,
                        target_ids.clone(),
                        tx,
                    );
                },
            ));
        }
        if has_book && s.can_edit_remote_list(&srv.id, RemoteListKind::Collection) {
            any_row = true;
            let sid = srv.id.clone();
            let target_ids = ids.to_vec();
            out = out.child(menu_row(
                &format!("add-new-remote-collection-{}", srv.id),
                crate::t!("remote_lists.create_new_collection"),
                &hobel_icons::FOLDER_PLUS,
                k,
                move |s, tx| {
                    s.open_new_remote_list_dialog(
                        sid.clone(),
                        RemoteListKind::Collection,
                        target_ids.clone(),
                        tx,
                    );
                },
            ));
        }
    }

    if !any_row {
        out = out.child(
            text(crate::t!("remote_lists.no_eligible_lists"))
                .font(ts(13.0, 450.0).leading(17.0))
                .color(k.c.text_muted)
                .px(10.0)
                .py(6.0)
                .wrap(),
        );
    }

    Some(out)
}

pub fn mount(s: &State, k: &Kit, cx: &mut Cx<State>) {
    let mut layer = Vec::new();
    if let Some(dialog) = s.remote_lists.dialog.as_ref() {
        match dialog {
            RemoteListDialog::New { kind, .. } => {
                let title = match kind {
                    RemoteListKind::Playlist => crate::t!("remote_lists.new_playlist_title"),
                    RemoteListKind::Collection => crate::t!("remote_lists.new_collection_title"),
                };
                build_name_dialog(s, title, crate::t!("dialog.create_list"), k, &mut layer);
            }
            RemoteListDialog::Rename { .. } => {
                build_name_dialog(
                    s,
                    crate::t!("remote_lists.rename_list"),
                    crate::t!("app.save"),
                    k,
                    &mut layer,
                );
            }
            RemoteListDialog::ConfirmDelete { source_id, list_id } => {
                let name = s.remote_list_title(source_id, list_id);
                let content = col()
                    .w_full()
                    .gap(14.0)
                    .child(body(crate::t!("remote_lists.confirm_delete_body"), k))
                    .child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .child(
                                action(
                                    "remote-delete-cancel",
                                    crate::t!("app.cancel"),
                                    None,
                                    false,
                                    k,
                                    |s, _| s.remote_lists.dialog = None,
                                )
                                .grow(1.0),
                            )
                            .child(
                                action(
                                    "remote-delete-confirm",
                                    crate::t!("remote_lists.delete_list"),
                                    Some(&hobel_icons::TRASH_2),
                                    true,
                                    k,
                                    |s, tx| s.submit_remote_list_dialog(tx),
                                )
                                .grow(1.0),
                            ),
                    );
                Dialog::new(
                    "remote-list-delete-dialog",
                    crate::tf!("remote_lists.confirm_delete_title", "name" => name),
                )
                .open(true)
                .fit()
                .width(420.0)
                .on_close(|s: &mut State| s.remote_lists.dialog = None)
                .child(content)
                .build(k, &mut layer);
            }
        }
    }

    if let Some(conflict) = s.remote_lists.conflict.as_ref() {
        let content = col()
            .w_full()
            .gap(14.0)
            .child(body(
                crate::tf!(
                    "remote_lists.conflict_body",
                    "name" => conflict.server_list.name
                ),
                k,
            ))
            .child(
                col()
                    .w_full()
                    .gap(8.0)
                    .child(
                        action(
                            "remote-conflict-use-server",
                            crate::t!("remote_lists.conflict_use_server"),
                            None,
                            true,
                            k,
                            |s, tx| s.resolve_remote_list_conflict_use_server(tx),
                        )
                        .w_full(),
                    )
                    .child(
                        action(
                            "remote-conflict-apply-mine",
                            crate::t!("remote_lists.conflict_apply_mine"),
                            None,
                            false,
                            k,
                            |s, tx| s.resolve_remote_list_conflict_apply_mine(tx),
                        )
                        .w_full(),
                    ),
            );
        Dialog::new(
            "remote-list-conflict-dialog",
            crate::t!("remote_lists.conflict_title"),
        )
        .open(true)
        .fit()
        .width(420.0)
        .on_close(|s: &mut State| s.remote_lists.conflict = None)
        .child(content)
        .build(k, &mut layer);
    }

    for overlay in layer {
        cx.push_overlay(overlay);
    }
}

fn build_name_dialog(s: &State, title: &str, save_label: &str, k: &Kit, layer: &mut Vec<El>) {
    let input = text_input(&s.remote_lists.name_input, ts(15.0, 450.0).leading(20.0))
        .key("remote-list-name-input")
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
        .on_edit(|s: &mut State| &mut s.remote_lists.name_input)
        .on_submit(|s: &mut State, tx| s.submit_remote_list_dialog(tx));

    let save = k.focus_ring(
        k.interactive(
            row()
                .key("save-remote-list-name")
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
                .on_press_tx(|s: &mut State, tx| s.submit_remote_list_dialog(tx)),
        ),
        2.0,
        -2.0,
    );

    let content = col()
        .w_full()
        .gap(14.0)
        .child(body(crate::t!("remote_lists.name_help"), k))
        .child(input)
        .child(save);

    Dialog::new("remote-list-name-dialog", title)
        .open(true)
        .fit()
        .width(420.0)
        .on_close(|s: &mut State| s.remote_lists.dialog = None)
        .child(content)
        .build(k, layer);
}

fn remote_list_card(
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

fn pill_button(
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
                .min_h(44.0)
                .px(14.0)
                .gap(8.0)
                .center()
                .radius(999.0)
                .fill(k.c.layer_01)
                .border(1.25, k.c.border_strong)
                .role("button")
                .label(label)
                .cursor(Cursor::Pointer)
                .child(icon(symbol, 16.0).color(k.c.text_base).a11y_hidden())
                .child(
                    text(label.to_string())
                        .font(ts(14.0, 600.0).leading(18.0))
                        .color(k.c.text_base)
                        .a11y_hidden(),
                )
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
}

fn small_icon_btn(
    key: &str,
    label: &str,
    symbol: &'static Icon,
    color: Color,
    disabled: bool,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let base = row()
        .key(key)
        .size(44.0, 44.0)
        .center()
        .radius(999.0)
        .role("button")
        .label(label)
        .child(
            icon(symbol, 16.0)
                .color(if disabled { k.c.text_faint } else { color })
                .a11y_hidden(),
        );
    if disabled {
        base.disabled(true)
    } else {
        k.focus_ring(
            k.interactive(base.cursor(Cursor::Pointer).on_press_tx(f)),
            2.0,
            -2.0,
        )
    }
}

fn notice_banner(key: &str, message: &str, k: &Kit) -> El {
    row()
        .key(key)
        .w_full()
        .px(12.0)
        .py(10.0)
        .radius(12.0)
        .fill(k.c.layer_02)
        .border(0.75, k.c.border_muted)
        .child(
            text(message)
                .font(ts(13.0, 450.0).leading(17.5))
                .color(k.c.text_muted)
                .wrap(),
        )
}
