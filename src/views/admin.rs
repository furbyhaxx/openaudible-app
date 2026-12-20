use hobel::{Cursor, El, Icon, TextEdit, Tx, col, icon, row, text, text_input};
use hobel_kit::{Kit, SegmentedControl};

use super::{action, margins, viewport};
use crate::State;
use crate::api::admin::{AdminPermissions, MetadataDiff};
use crate::model::fmt_bytes;
use crate::state::admin::{AdminTab, PersistedUploadJob, UploadJobStatus};
use crate::theme::{Leading, Reflow, body, eyebrow, hairline, heading, surface, ts};

pub fn render(s: &State, source_id: &str, k: &Kit, width: f32, bottom_pad: f32) -> El {
    let pad = margins(width);
    let Some(src) = s.server_sources.iter().find(|cfg| cfg.id == source_id) else {
        return viewport(
            "server-admin",
            col()
                .w_full()
                .max_w(860.0)
                .px(pad)
                .pt(12.0)
                .pb(bottom_pad)
                .child(
                    surface(k)
                        .padding(18.0)
                        .child(body(crate::t!("settings.account_gone"), k)),
                ),
        );
    };

    let signed_in = s.server_sessions.contains_key(source_id);
    if !src.enabled || !signed_in {
        return viewport(
            "server-admin",
            col()
                .w_full()
                .max_w(860.0)
                .px(pad)
                .pt(12.0)
                .pb(bottom_pad)
                .child(surface(k).padding(18.0).gap(8.0).child(body(
                    if !src.enabled {
                        crate::t!("admin.error_source_paused")
                    } else {
                        crate::t!("toast.sign_in_reconnect")
                    },
                    k,
                ))),
        );
    }

    let perms = s.admin_permissions(source_id);
    let sid_refresh = source_id.to_owned();

    let mut header = surface(k)
        .key("admin-header")
        .padding(18.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(12.0)
                .flex_wrap()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(heading(src.name.clone(), 18.0, k))
                        .child(body(
                            crate::tf!(
                                "admin.account_role_line",
                                "user" => src.username,
                                "role" => role_label(&perms),
                            ),
                            k,
                        )),
                )
                .child(action(
                    "admin-refresh",
                    crate::t!("app.refresh"),
                    Some(&hobel_icons::REFRESH_CW),
                    false,
                    k,
                    move |s, tx| s.refresh_admin_overview(&sid_refresh, tx),
                )),
        )
        .child(permission_badges(&perms, k));

    if !s.progress_sync_enabled() {
        header = header.child(info_banner(
            "admin-sync-off-note",
            crate::t!("admin.sync_disabled_note"),
            k,
        ));
    }
    if let Some(status) = &s.admin.status {
        header = header.child(info_banner("admin-status-banner", status, k));
    }
    if let Some(err) = &s.admin.error {
        header = header.child(error_banner("admin-error-banner", err, k));
    }

    let tabs = SegmentedControl::new(
        &[
            crate::t!("admin.tab_metadata"),
            crate::t!("admin.tab_upload"),
            crate::t!("admin.tab_libraries"),
        ],
        Some(s.admin.tab.index()),
    )
    .label(crate::t!("admin.sections_label"))
    .width(None)
    .on_pick(|s: &mut State, idx, _| {
        if let Some(tab) = AdminTab::ALL.get(idx).copied() {
            s.set_admin_tab(tab);
        }
    })
    .build(k)
    .key("admin-tabs");

    let active_body = match s.admin.tab {
        AdminTab::Metadata => render_metadata_tab(s, source_id, &perms, k),
        AdminTab::Upload => render_upload_tab(s, &perms, k),
        AdminTab::Libraries => render_libraries_tab(s, &perms, k),
    };

    viewport(
        "server-admin",
        col()
            .w_full()
            .max_w(960.0)
            .px(pad)
            .pt(8.0)
            .pb(bottom_pad)
            .gap(14.0)
            .child(header)
            .child(tabs)
            .child(active_body),
    )
}

fn role_label(perms: &AdminPermissions) -> &'static str {
    if perms.is_admin() {
        crate::t!("admin.role_admin")
    } else if perms.can_manage_any() {
        crate::t!("admin.role_editor")
    } else {
        crate::t!("admin.role_listener")
    }
}

fn permission_badges(perms: &AdminPermissions, k: &Kit) -> El {
    let entries = [
        (crate::t!("admin.perm_metadata"), perms.can_edit_metadata()),
        (crate::t!("admin.perm_upload"), perms.can_upload()),
        (
            crate::t!("admin.perm_libraries"),
            perms.can_manage_libraries(),
        ),
        (crate::t!("admin.perm_delete"), perms.can_delete()),
    ];
    row()
        .w_full()
        .gap(6.0)
        .flex_wrap()
        .children(entries.into_iter().map(|(label, allowed)| {
            let bg = if allowed {
                k.c.bg_accent.alpha(0.16)
            } else {
                k.c.layer_02
            };
            let fg = if allowed {
                k.c.text_accent
            } else {
                k.c.text_muted
            };
            row().px(10.0).py(4.0).radius(999.0).fill(bg).child(
                text(if allowed {
                    format!("✓ {label}")
                } else {
                    format!("× {label}")
                })
                .font(ts(12.0, 600.0).leading(16.0))
                .color(fg),
            )
        }))
}

fn render_metadata_tab(s: &State, source_id: &str, perms: &AdminPermissions, k: &Kit) -> El {
    if !perms.can_edit_metadata() && !perms.can_delete() {
        return surface(k)
            .key("admin-metadata-denied")
            .padding(18.0)
            .gap(8.0)
            .child(heading(crate::t!("admin.tab_metadata"), 17.0, k))
            .child(body(crate::t!("admin.permission_metadata_denied"), k));
    }

    let books = s.admin_source_books(source_id);
    let mut picker = surface(k)
        .key("admin-item-picker")
        .padding(18.0)
        .gap(10.0)
        .child(heading(crate::t!("admin.pick_book_title"), 17.0, k))
        .child(field_box(
            &s.admin.item_filter,
            crate::t!("admin.filter_books"),
            crate::t!("admin.filter_books_placeholder"),
            "admin-item-filter",
            false,
            k,
            |s| &mut s.admin.item_filter,
        ));

    if books.is_empty() {
        picker = picker.child(body(crate::t!("admin.no_books_match"), k));
    } else {
        let max_shown = books.len().min(30);
        let mut list = col().w_full().gap(6.0);
        for (idx, book) in books.into_iter().take(max_shown).enumerate() {
            let selected = s.admin.selected_book_id.as_deref() == Some(book.id.as_str());
            let bid = book.id.clone();
            let sid = source_id.to_owned();
            let title = book.title.clone();
            let author = book.author.clone();
            list = list.child(choice_row(
                &format!("admin-pick-item-{idx}"),
                &title,
                &author,
                selected,
                k,
                move |s, tx| s.select_admin_item(&sid, &bid, tx),
            ));
        }
        picker = picker.child(list);
    }

    let mut out = col().w_full().gap(14.0).child(picker);

    if s.admin.meta_loading {
        out = out.child(
            surface(k)
                .padding(18.0)
                .child(body(crate::t!("admin.loading_item"), k)),
        );
        return out;
    }

    let Some(orig) = &s.admin.meta_original else {
        return out;
    };

    let draft = s.admin_meta_draft();
    let diffs = orig.diff(&draft);
    let busy = s.admin.busy;
    let editable = perms.can_edit_metadata();

    let mut editor = surface(k)
        .key("admin-metadata-editor")
        .padding(18.0)
        .gap(12.0)
        .child(heading(orig.title.clone(), 17.0, k));

    if let Some(conflict) = &s.admin.meta_conflict {
        editor = editor.child(
            col()
                .key("admin-meta-conflict")
                .w_full()
                .padding(12.0)
                .gap(8.0)
                .radius(10.0)
                .fill(k.c.danger.bg)
                .child(
                    text(crate::t!("admin.conflict_notice"))
                        .font(ts(13.5, 600.0).leading(18.0))
                        .color(k.c.danger.fg)
                        .wrap(),
                )
                .child(body(
                    crate::tf!(
                        "admin.conflict_server_title",
                        "title" => conflict.title,
                        "authors" => conflict.authors,
                    ),
                    k,
                ))
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .flex_wrap()
                        .child(small_btn(
                            "admin-meta-reload-server",
                            crate::t!("admin.reload_server_copy"),
                            &hobel_icons::REFRESH_CW,
                            false,
                            busy,
                            k,
                            |s, _| s.accept_server_metadata_copy(),
                        ))
                        .child(small_btn(
                            "admin-meta-force-save",
                            crate::t!("admin.overwrite_server"),
                            &hobel_icons::CHECK,
                            true,
                            busy,
                            k,
                            |s, tx| s.save_admin_metadata(true, tx),
                        )),
                ),
        );
    }

    if editable {
        editor = editor
            .child(field_box(
                &s.admin.meta_title,
                crate::t!("admin.field_title"),
                crate::t!("admin.field_title"),
                "admin-meta-title",
                busy,
                k,
                |s| &mut s.admin.meta_title,
            ))
            .child(field_box(
                &s.admin.meta_subtitle,
                crate::t!("admin.field_subtitle"),
                crate::t!("admin.field_subtitle"),
                "admin-meta-subtitle",
                busy,
                k,
                |s| &mut s.admin.meta_subtitle,
            ))
            .child(field_box(
                &s.admin.meta_authors,
                crate::t!("admin.field_authors"),
                crate::t!("admin.csv_hint"),
                "admin-meta-authors",
                busy,
                k,
                |s| &mut s.admin.meta_authors,
            ))
            .child(field_box(
                &s.admin.meta_narrators,
                crate::t!("admin.field_narrators"),
                crate::t!("admin.csv_hint"),
                "admin-meta-narrators",
                busy,
                k,
                |s| &mut s.admin.meta_narrators,
            ))
            .child(field_box(
                &s.admin.meta_series,
                crate::t!("admin.field_series"),
                crate::t!("admin.series_hint"),
                "admin-meta-series",
                busy,
                k,
                |s| &mut s.admin.meta_series,
            ))
            .child(field_box(
                &s.admin.meta_genres,
                crate::t!("admin.field_genres"),
                crate::t!("admin.csv_hint"),
                "admin-meta-genres",
                busy,
                k,
                |s| &mut s.admin.meta_genres,
            ))
            .child(
                row()
                    .w_full()
                    .gap(10.0)
                    .flex_wrap()
                    .child(col().grow(1.0).min_w(120.0).child(field_box(
                        &s.admin.meta_year,
                        crate::t!("admin.field_year"),
                        "2024",
                        "admin-meta-year",
                        busy,
                        k,
                        |s| &mut s.admin.meta_year,
                    )))
                    .child(col().grow(1.0).min_w(120.0).child(field_box(
                        &s.admin.meta_language,
                        crate::t!("admin.field_language"),
                        "en",
                        "admin-meta-language",
                        busy,
                        k,
                        |s| &mut s.admin.meta_language,
                    ))),
            )
            .child(field_box(
                &s.admin.meta_description,
                crate::t!("admin.field_description"),
                crate::t!("admin.field_description"),
                "admin-meta-description",
                busy,
                k,
                |s| &mut s.admin.meta_description,
            ))
            .child(preview_diff_panel(&diffs, k));

        if s.admin.meta_confirm_open {
            editor = editor.child(
                col()
                    .key("admin-meta-confirm-panel")
                    .w_full()
                    .padding(12.0)
                    .gap(8.0)
                    .radius(10.0)
                    .fill(k.c.layer_02)
                    .child(heading(crate::t!("admin.preview_confirm_title"), 15.0, k))
                    .child(body(crate::t!("admin.preview_confirm_body"), k))
                    .child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .flex_wrap()
                            .child(small_btn(
                                "admin-meta-cancel-confirm",
                                crate::t!("app.cancel"),
                                &hobel_icons::X,
                                false,
                                busy,
                                k,
                                |s, _| s.cancel_metadata_preview(),
                            ))
                            .child(small_btn(
                                "admin-meta-save",
                                crate::t!("admin.confirm_save"),
                                &hobel_icons::CHECK,
                                false,
                                busy,
                                k,
                                |s, tx| s.save_admin_metadata(false, tx),
                            )),
                    ),
            );
        } else {
            editor = editor.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .flex_wrap()
                    .child(action(
                        "admin-meta-review",
                        crate::t!("admin.review_save"),
                        Some(&hobel_icons::CHECK),
                        true,
                        k,
                        |s, tx| s.open_metadata_preview(tx),
                    ))
                    .child(small_btn(
                        "admin-meta-reset",
                        crate::t!("admin.reset_draft"),
                        &hobel_icons::X,
                        false,
                        busy,
                        k,
                        |s, _| s.reset_metadata_draft(),
                    )),
            );
        }
    }

    if perms.can_delete() {
        editor = editor.child(hairline(k));
        if s.admin.meta_delete_confirm {
            editor = editor.child(
                col()
                    .key("admin-item-delete-panel")
                    .w_full()
                    .padding(12.0)
                    .gap(8.0)
                    .radius(10.0)
                    .fill(k.c.danger.bg)
                    .child(heading(
                        crate::tf!("admin.delete_item_confirm_title", "title" => orig.title),
                        15.0,
                        k,
                    ))
                    .child(body(crate::t!("admin.delete_item_confirm_body"), k))
                    .child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .flex_wrap()
                            .child(small_btn(
                                "admin-item-delete-cancel",
                                crate::t!("app.cancel"),
                                &hobel_icons::X,
                                false,
                                busy,
                                k,
                                |s, _| s.cancel_delete_admin_item(),
                            ))
                            .child(small_btn(
                                "admin-item-delete-confirm",
                                crate::t!("admin.delete_item_action"),
                                &hobel_icons::TRASH_2,
                                true,
                                busy,
                                k,
                                |s, tx| s.confirm_delete_admin_item(tx),
                            )),
                    ),
            );
        } else {
            editor = editor.child(row().w_full().child(small_btn(
                "admin-item-delete",
                crate::t!("admin.delete_item_action"),
                &hobel_icons::TRASH_2,
                true,
                busy,
                k,
                |s, _| s.request_delete_admin_item(),
            )));
        }
    }

    out.child(editor)
}

fn preview_diff_panel(diffs: &[MetadataDiff], k: &Kit) -> El {
    let mut box_el = col()
        .key("admin-meta-preview")
        .w_full()
        .padding(12.0)
        .gap(6.0)
        .radius(10.0)
        .fill(k.c.layer_02)
        .child(eyebrow(crate::t!("admin.preview_changes"), k));
    if diffs.is_empty() {
        return box_el.child(body(crate::t!("admin.no_metadata_changes"), k));
    }
    for diff in diffs {
        let field = crate::i18n::text(hobel_i18n::Key::named(crate::i18n::KEYS, diff.field_key));
        let before = if diff.before.is_empty() {
            "—"
        } else {
            &diff.before
        };
        let after = if diff.after.is_empty() {
            "—"
        } else {
            &diff.after
        };
        box_el = box_el.child(
            text(format!("{field}: {before} → {after}"))
                .font(ts(13.0, 500.0).leading(18.0))
                .color(k.c.text_base)
                .wrap(),
        );
    }
    box_el
}

fn render_upload_tab(s: &State, perms: &AdminPermissions, k: &Kit) -> El {
    if !perms.can_upload() {
        return surface(k)
            .key("admin-upload-denied")
            .padding(18.0)
            .gap(8.0)
            .child(heading(crate::t!("admin.tab_upload"), 17.0, k))
            .child(body(crate::t!("admin.permission_upload_denied"), k));
    }

    let uploading = s.admin.upload_active_job.is_some();
    let mut form = surface(k)
        .key("admin-upload-card")
        .padding(18.0)
        .gap(12.0)
        .child(heading(crate::t!("admin.upload_title"), 17.0, k))
        .child(body(crate::t!("admin.upload_desc"), k));

    if s.admin.libraries.is_empty() {
        form = form.child(body(crate::t!("admin.no_libraries"), k));
    } else {
        let lib_chips =
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .children(s.admin.libraries.iter().enumerate().map(|(i, lib)| {
                    let selected = s.admin.upload_library_id.as_deref() == Some(lib.id.as_str());
                    let lid = lib.id.clone();
                    small_choice_chip(
                        &format!("admin-upload-lib-{i}"),
                        &lib.name,
                        selected,
                        k,
                        move |s, _| s.select_upload_library(lid.clone()),
                    )
                }));
        form = form
            .child(eyebrow(crate::t!("admin.target_library"), k))
            .child(lib_chips);

        if let Some(selected_lib) = s
            .admin
            .upload_library_id
            .as_deref()
            .and_then(|id| s.admin.libraries.iter().find(|l| l.id == id))
            && !selected_lib.folders.is_empty()
        {
            let folder_chips = row().w_full().gap(6.0).flex_wrap().children(
                selected_lib.folders.iter().enumerate().map(|(i, f)| {
                    let selected = s.admin.upload_folder_id.as_deref() == Some(f.id.as_str());
                    let fid = f.id.clone();
                    small_choice_chip(
                        &format!("admin-upload-folder-{i}"),
                        &f.full_path,
                        selected,
                        k,
                        move |s, _| s.select_upload_folder(fid.clone()),
                    )
                }),
            );
            form = form
                .child(eyebrow(crate::t!("admin.target_folder"), k))
                .child(folder_chips);
        }
    }

    form = form
        .child(field_box(
            &s.admin.upload_title,
            crate::t!("admin.field_title"),
            crate::t!("admin.field_title"),
            "admin-upload-title",
            uploading,
            k,
            |s| &mut s.admin.upload_title,
        ))
        .child(field_box(
            &s.admin.upload_author,
            crate::t!("admin.field_authors"),
            crate::t!("admin.field_authors"),
            "admin-upload-author",
            uploading,
            k,
            |s| &mut s.admin.upload_author,
        ))
        .child(field_box(
            &s.admin.upload_series,
            crate::t!("admin.field_series"),
            crate::t!("admin.series_hint"),
            "admin-upload-series",
            uploading,
            k,
            |s| &mut s.admin.upload_series,
        ))
        .child(row().w_full().gap(8.0).flex_wrap().child(small_btn(
            "admin-upload-pick",
            crate::t!("admin.pick_audio_files"),
            &hobel_icons::FILE_PLUS,
            false,
            uploading,
            k,
            |s, tx| s.pick_upload_files(tx),
        )));

    if !s.admin.upload_staged_files.is_empty() {
        let mut files_col = col().w_full().gap(6.0);
        for (idx, file) in s.admin.upload_staged_files.iter().enumerate() {
            let size = file.size().map(fmt_bytes).unwrap_or_default();
            let label = if size.is_empty() {
                file.name().to_owned()
            } else {
                format!("{} ({size})", file.name())
            };
            files_col = files_col.child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .px(10.0)
                    .py(6.0)
                    .radius(8.0)
                    .fill(k.c.layer_02)
                    .child(
                        text(label)
                            .font(ts(13.0, 500.0).leading(17.0))
                            .color(k.c.text_base)
                            .grow(1.0)
                            .reflow(),
                    )
                    .child(small_btn(
                        &format!("admin-upload-remove-file-{idx}"),
                        crate::t!("app.remove"),
                        &hobel_icons::X,
                        false,
                        uploading,
                        k,
                        move |s, _| s.remove_staged_upload_file(idx),
                    )),
            );
        }
        form = form.child(files_col);
    }

    if uploading {
        form = form.child(row().w_full().gap(8.0).flex_wrap().child(small_btn(
            "admin-upload-cancel",
            crate::t!("admin.cancel_upload"),
            &hobel_icons::X,
            true,
            false,
            k,
            |s, tx| s.cancel_active_upload(tx),
        )));
    } else {
        form = form.child(row().w_full().gap(8.0).child(action(
            "admin-upload-submit",
            crate::t!("admin.upload_submit"),
            Some(&hobel_icons::UPLOAD),
            true,
            k,
            |s, tx| s.start_upload(tx),
        )));
    }

    let mut out = col().w_full().gap(14.0).child(form);

    let active_src = s.admin.active_source.as_deref();
    let jobs: Vec<(usize, &PersistedUploadJob)> = s
        .admin
        .upload_jobs
        .iter()
        .enumerate()
        .filter(|(_, job)| active_src.is_none_or(|sid| job.source_id == sid))
        .collect();
    if !jobs.is_empty() {
        let mut recovery = surface(k)
            .key("admin-upload-recovery")
            .padding(18.0)
            .gap(10.0)
            .child(heading(crate::t!("admin.upload_recovery_title"), 17.0, k));
        for (idx, job) in jobs {
            let status_text = match job.status {
                UploadJobStatus::Staged => crate::t!("admin.upload_status_staged"),
                UploadJobStatus::Uploading => crate::t!("admin.upload_status_uploading"),
                UploadJobStatus::Interrupted => crate::t!("admin.upload_status_interrupted"),
                UploadJobStatus::Failed => crate::t!("admin.upload_status_failed"),
            };
            let jid_retry = job.id.clone();
            let jid_discard = job.id.clone();
            let is_this_active = s.admin.upload_active_job.as_deref() == Some(job.id.as_str());
            let mut job_card = col()
                .key(format!("admin-upload-job-{idx}"))
                .w_full()
                .padding(12.0)
                .gap(6.0)
                .radius(10.0)
                .fill(k.c.layer_02)
                .child(
                    text(format!(
                        "{} · {} · {}",
                        job.title, job.library_name, status_text
                    ))
                    .font(ts(14.0, 600.0).leading(18.0))
                    .color(k.c.text_base)
                    .wrap(),
                );
            if let Some(err) = &job.error {
                job_card = job_card.child(body(err.clone(), k));
            }
            if !is_this_active {
                job_card = job_card.child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .flex_wrap()
                        .child(small_btn(
                            &format!("admin-upload-retry-{idx}"),
                            crate::t!("admin.retry_upload"),
                            &hobel_icons::REFRESH_CW,
                            false,
                            uploading,
                            k,
                            move |s, tx| s.retry_upload_job(&jid_retry, tx),
                        ))
                        .child(small_btn(
                            &format!("admin-upload-discard-{idx}"),
                            crate::t!("admin.discard_upload"),
                            &hobel_icons::TRASH_2,
                            true,
                            false,
                            k,
                            move |s, _| s.discard_upload_job(&jid_discard),
                        )),
                );
            }
            recovery = recovery.child(job_card);
        }
        out = out.child(recovery);
    }

    out
}

fn render_libraries_tab(s: &State, perms: &AdminPermissions, k: &Kit) -> El {
    if !perms.can_manage_libraries() {
        return surface(k)
            .key("admin-libraries-denied")
            .padding(18.0)
            .gap(8.0)
            .child(heading(crate::t!("admin.tab_libraries"), 17.0, k))
            .child(body(crate::t!("admin.permission_libraries_denied"), k));
    }

    let busy = s.admin.busy;
    let mut existing = surface(k)
        .key("admin-libraries-list")
        .padding(18.0)
        .gap(10.0)
        .child(heading(crate::t!("admin.libraries_title"), 17.0, k));

    if s.admin.libraries.is_empty() {
        existing = existing.child(body(crate::t!("admin.no_libraries"), k));
    } else {
        for (idx, lib) in s.admin.libraries.iter().enumerate() {
            let folders: Vec<&str> = lib.folders.iter().map(|f| f.full_path.as_str()).collect();
            let lid_scan = lib.id.clone();
            let lid_rename = lib.id.clone();
            let lname_rename = lib.name.clone();
            let lid_del = lib.id.clone();
            let lname_del = lib.name.clone();
            let renaming_this = s.admin.renaming_lib_id.as_deref() == Some(lib.id.as_str());
            let confirming_del = s
                .admin
                .confirm_delete_lib
                .as_ref()
                .is_some_and(|(id, _)| id == &lib.id);

            let mut card = col()
                .key(format!("admin-lib-row-{idx}"))
                .w_full()
                .padding(12.0)
                .gap(8.0)
                .radius(10.0)
                .fill(k.c.layer_02)
                .child(heading(lib.name.clone(), 15.0, k))
                .child(body(
                    format!(
                        "{} · {} · {}",
                        lib.media_type,
                        lib.provider,
                        folders.join(", ")
                    ),
                    k,
                ));

            if renaming_this {
                card = card
                    .child(field_box(
                        &s.admin.rename_lib_input,
                        crate::t!("admin.library_name"),
                        crate::t!("admin.library_name"),
                        "admin-lib-rename-input",
                        busy,
                        k,
                        |s| &mut s.admin.rename_lib_input,
                    ))
                    .child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .flex_wrap()
                            .child(small_btn(
                                "admin-lib-rename-cancel",
                                crate::t!("app.cancel"),
                                &hobel_icons::X,
                                false,
                                busy,
                                k,
                                |s, _| s.cancel_rename_library(),
                            ))
                            .child(small_btn(
                                "admin-lib-rename-save",
                                crate::t!("app.save"),
                                &hobel_icons::CHECK,
                                false,
                                busy,
                                k,
                                |s, tx| s.confirm_rename_library(tx),
                            )),
                    );
            } else if confirming_del {
                card = card
                    .child(body(
                        crate::tf!("admin.delete_library_confirm_body", "name" => lib.name),
                        k,
                    ))
                    .child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .flex_wrap()
                            .child(small_btn(
                                "admin-lib-delete-cancel",
                                crate::t!("app.cancel"),
                                &hobel_icons::X,
                                false,
                                busy,
                                k,
                                |s, _| s.cancel_delete_library(),
                            ))
                            .child(small_btn(
                                "admin-lib-delete-confirm",
                                crate::t!("admin.delete_library_action"),
                                &hobel_icons::TRASH_2,
                                true,
                                busy,
                                k,
                                |s, tx| s.confirm_delete_library(tx),
                            )),
                    );
            } else {
                card = card.child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .flex_wrap()
                        .child(small_btn(
                            &format!("admin-lib-scan-{idx}"),
                            crate::t!("admin.scan_library"),
                            &hobel_icons::REFRESH_CW,
                            false,
                            busy,
                            k,
                            move |s, tx| s.scan_admin_library(&lid_scan, tx),
                        ))
                        .child(small_btn(
                            &format!("admin-lib-rename-{idx}"),
                            crate::t!("admin.rename_library"),
                            &hobel_icons::PENCIL,
                            false,
                            busy,
                            k,
                            move |s, _| s.begin_rename_library(&lid_rename, &lname_rename),
                        ))
                        .child(small_btn(
                            &format!("admin-lib-delete-{idx}"),
                            crate::t!("admin.delete_library_action"),
                            &hobel_icons::TRASH_2,
                            true,
                            busy,
                            k,
                            move |s, _| s.request_delete_library(&lid_del, &lname_del),
                        )),
                );
            }
            existing = existing.child(card);
        }
    }

    let providers = ["audible", "itunes", "openlibrary", "audiobookcovers"];
    let mut create = surface(k)
        .key("admin-lib-create-section")
        .padding(18.0)
        .gap(10.0)
        .child(heading(crate::t!("admin.create_library_title"), 17.0, k))
        .child(field_box(
            &s.admin.new_lib_name,
            crate::t!("admin.library_name"),
            crate::t!("admin.library_name_placeholder"),
            "admin-new-lib-name",
            busy,
            k,
            |s| &mut s.admin.new_lib_name,
        ))
        .child(field_box(
            &s.admin.new_lib_path,
            crate::t!("admin.server_folder_path"),
            "/audiobooks",
            "admin-new-lib-path",
            busy,
            k,
            |s| &mut s.admin.new_lib_path,
        ))
        .child(row().w_full().gap(8.0).flex_wrap().child(small_btn(
            "admin-new-lib-browse",
            crate::t!("admin.browse_server_folders"),
            &hobel_icons::FOLDER_OPEN,
            false,
            busy,
            k,
            |s, tx| s.browse_server_folders(tx),
        )));

    if !s.admin.server_dirs.is_empty() {
        create = create.child(row().w_full().gap(6.0).flex_wrap().children(
            s.admin.server_dirs.iter().enumerate().map(|(i, dir)| {
                let selected = s.admin.new_lib_path.text.trim() == dir.as_str();
                let path = dir.clone();
                small_choice_chip(
                    &format!("admin-server-dir-{i}"),
                    dir,
                    selected,
                    k,
                    move |s, _| s.pick_server_dir(&path),
                )
            }),
        ));
    }

    create =
        create
            .child(eyebrow(crate::t!("admin.metadata_provider"), k))
            .child(row().w_full().gap(6.0).flex_wrap().children(
                providers.into_iter().enumerate().map(|(i, p)| {
                    let selected = s.admin.new_lib_provider == p;
                    small_choice_chip(
                        &format!("admin-provider-{i}"),
                        p,
                        selected,
                        k,
                        move |s, _| s.set_new_lib_provider(p),
                    )
                }),
            ))
            .child(row().w_full().pt(4.0).child(action(
                "admin-lib-create",
                crate::t!("admin.create_library_action"),
                Some(&hobel_icons::PLUS),
                true,
                k,
                |s, tx| s.create_server_library(tx),
            )));

    col().w_full().gap(14.0).child(existing).child(create)
}

fn field_box(
    edit: &TextEdit,
    label: &str,
    placeholder: &str,
    key: &str,
    disabled: bool,
    k: &Kit,
    on_edit: fn(&mut State) -> &mut TextEdit,
) -> El {
    col()
        .w_full()
        .gap(4.0)
        .child(
            text(label.to_string())
                .font(ts(13.0, 500.0).leading(17.0))
                .color(k.c.text_muted),
        )
        .child(
            text_input(edit, ts(15.0, 450.0).leading(20.0))
                .key(key)
                .single_line()
                .w_full()
                .min_h(44.0)
                .px(12.0)
                .py(10.0)
                .radius(10.0)
                .fill(k.c.layer_02)
                .color(k.c.text_base)
                .placeholder(placeholder, k.c.text_faint)
                .caret(k.c.text_accent, k.selection())
                .label(label)
                .disabled(disabled)
                .on_edit(on_edit),
        )
}

fn choice_row(
    key: &str,
    title: &str,
    subtitle: &str,
    selected: bool,
    k: &Kit,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let fill = if selected {
        k.c.bg_accent.alpha(0.16)
    } else {
        k.c.layer_02
    };
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .w_full()
                .min_h(46.0)
                .px(12.0)
                .py(8.0)
                .gap(10.0)
                .center_y()
                .radius(10.0)
                .fill(fill)
                .role("button")
                .label(title)
                .checked(selected)
                .cursor(Cursor::Pointer)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .a11y_hidden()
                        .child(
                            text(title.to_string())
                                .font(ts(14.0, 600.0).leading(18.0))
                                .color(k.c.text_base)
                                .reflow(),
                        )
                        .children((!subtitle.is_empty()).then(|| {
                            text(subtitle.to_string())
                                .font(ts(12.5, 450.0).leading(16.0))
                                .color(k.c.text_muted)
                                .reflow()
                        })),
                )
                .children(selected.then(|| {
                    icon(&hobel_icons::CHECK, 16.0)
                        .color(k.c.text_accent)
                        .a11y_hidden()
                }))
                .on_press_tx(on_press),
        ),
        2.0,
        -2.0,
    )
}

fn small_choice_chip(
    key: &str,
    label: &str,
    selected: bool,
    k: &Kit,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let bg = if selected {
        k.c.bg_accent.alpha(0.18)
    } else {
        k.c.layer_02
    };
    let fg = if selected {
        k.c.text_accent
    } else {
        k.c.text_base
    };
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .min_h(44.0)
                .min_w(44.0)
                .px(12.0)
                .center()
                .radius(10.0)
                .fill(bg)
                .role("button")
                .label(label)
                .checked(selected)
                .cursor(Cursor::Pointer)
                .child(
                    text(label.to_string())
                        .font(ts(13.0, 600.0).leading(17.0))
                        .color(fg)
                        .a11y_hidden(),
                )
                .on_press_tx(on_press),
        ),
        2.0,
        -2.0,
    )
}

fn small_btn(
    key: &str,
    label: &str,
    symbol: &'static Icon,
    danger: bool,
    disabled: bool,
    k: &Kit,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let fg = if danger { k.c.danger.fg } else { k.c.text_base };
    let bg = if danger { k.c.danger.bg } else { k.c.layer_03 };
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .min_h(44.0)
                .min_w(44.0)
                .px(12.0)
                .gap(6.0)
                .center()
                .radius(10.0)
                .fill(bg)
                .role("button")
                .label(label)
                .disabled(disabled)
                .cursor(if disabled {
                    Cursor::Default
                } else {
                    Cursor::Pointer
                })
                .child(icon(symbol, 14.0).color(fg).a11y_hidden())
                .child(
                    text(label.to_string())
                        .font(ts(13.0, 600.0).leading(17.0))
                        .color(fg)
                        .a11y_hidden(),
                )
                .on_press_tx(on_press),
        ),
        2.0,
        -2.0,
    )
}

fn info_banner(key: &str, message: &str, k: &Kit) -> El {
    row()
        .key(key)
        .w_full()
        .px(12.0)
        .py(8.0)
        .radius(10.0)
        .fill(k.c.layer_02)
        .role("status")
        .label(message)
        .child(
            text(message.to_string())
                .font(ts(13.0, 500.0).leading(18.0))
                .color(k.c.text_muted)
                .wrap()
                .a11y_hidden(),
        )
}

fn error_banner(key: &str, message: &str, k: &Kit) -> El {
    row()
        .key(key)
        .w_full()
        .px(12.0)
        .py(8.0)
        .radius(10.0)
        .fill(k.c.danger.bg)
        .role("alert")
        .label(message)
        .child(
            text(message.to_string())
                .font(ts(13.0, 600.0).leading(18.0))
                .color(k.c.danger.fg)
                .wrap()
                .a11y_hidden(),
        )
}
