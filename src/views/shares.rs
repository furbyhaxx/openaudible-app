use hobel::{Cursor, El, Icon, Tx, col, el, icon, row, text, text_input};
use hobel_kit::{Chip, ChipVariant, Dialog, Kit, Switch};

use super::action;
use crate::State;
use crate::model::now_ms;
use crate::state::{ShareConfirm, ShareExpiryOption};
use crate::theme::{Leading, Reflow, body, cover_art, eyebrow, hairline, ts};

pub fn build(s: &State, id: &str, k: &Kit, layer: &mut Vec<El>) {
    let Some(book) = s.book(id) else {
        return;
    };
    let id_owned = id.to_owned();
    let header = row()
        .w_full()
        .center_y()
        .gap(12.0)
        .pb(4.0)
        .child(cover_art(book, s.cover(id), 44.0, k))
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

    let mut content = col()
        .key("share-book-sheet")
        .w_full()
        .pb(12.0)
        .gap(14.0)
        .child(header);

    let Some((source_id, _, private_url)) = s.server_share_target(id) else {
        let local_id = id_owned.clone();
        content = content
            .child(hairline(k))
            .child(body(crate::t!("shares.local_only_desc"), k))
            .child(action(
                "share-local-copy",
                crate::t!("shares.share_title_author"),
                Some(&hobel_icons::SHARE_2),
                true,
                k,
                move |s, tx| s.share_private_link(&local_id, tx),
            ));
        Dialog::new("share-book-dialog", crate::t!("shares.dialog_title"))
            .open(true)
            .bottom_aligned()
            .fit()
            .width(520.0)
            .on_close(|s: &mut State| s.close_share_dialog())
            .child(content)
            .build(k, layer);
        return;
    };

    let signed_in = s.client_for(&source_id).is_some();
    let online = s.network_status.online();
    let busy = s.shares.busy;
    let now = now_ms();

    // 1. Private item link (always sign-in required, never embeds account tokens).
    let priv_id = id_owned.clone();
    let private_card = section_card(k)
        .key("share-private-section")
        .child(eyebrow(crate::t!("shares.private_section_title"), k))
        .child(body(crate::t!("shares.private_section_desc"), k))
        .child(url_preview("share-private-url", &private_url, k))
        .child(row().pt(2.0).gap(8.0).flex_wrap().child(small_btn(
            "share-copy-private",
            crate::t!("shares.copy_private"),
            &hobel_icons::SHARE_2,
            true,
            false,
            k,
            move |s, tx| s.share_private_link(&priv_id, tx),
        )));
    content = content.child(private_card);

    if let Some(err) = &s.shares.error {
        content = content.child(
            el().key("share-error")
                .w_full()
                .padding(12.0)
                .radius(12.0)
                .fill(k.c.danger.bg)
                .child(
                    text(err.clone())
                        .font(ts(13.5, 500.0).leading(18.0))
                        .color(k.c.danger.fg)
                        .wrap(),
                ),
        );
    }

    // 2. Public share (explicit opt-in, expiry, downloadable toggle, revocation).
    let active_share = s
        .shares
        .info
        .as_ref()
        .and_then(|i| i.public_share.as_ref())
        .filter(|share| !share.is_expired(now));

    let mut public_card = section_card(k)
        .key("share-public-section")
        .child(eyebrow(crate::t!("shares.public_section_title"), k))
        .child(body(crate::t!("shares.public_privacy_note"), k));

    if !signed_in {
        public_card = public_card.child(notice_box(
            "share-public-signin",
            crate::t!("shares.sign_in_required"),
            k,
        ));
    } else if !online {
        public_card = public_card.child(notice_box(
            "share-public-offline",
            crate::t!("shares.offline"),
            k,
        ));
    } else if s.shares.loading {
        public_card = public_card.child(notice_box(
            "share-public-loading",
            crate::t!("shares.loading"),
            k,
        ));
    } else if let Some(share) = active_share {
        let scope_text = format!(
            "{} · {}",
            s.format_share_expiry(share.expires_at_ms),
            if share.is_downloadable {
                crate::t!("shares.download_allowed")
            } else {
                crate::t!("shares.stream_only")
            }
        );
        public_card = public_card
            .child(url_preview("share-public-url", &share.url, k))
            .child(
                text(scope_text)
                    .font(ts(12.5, 600.0).leading(17.0))
                    .color(k.c.text_muted)
                    .wrap(),
            )
            .child(
                row()
                    .pt(2.0)
                    .gap(8.0)
                    .flex_wrap()
                    .child(small_btn(
                        "share-copy-public",
                        crate::t!("shares.copy_public"),
                        &hobel_icons::SHARE_2,
                        true,
                        busy,
                        k,
                        |s, tx| s.share_public_link(tx),
                    ))
                    .child(small_btn(
                        "share-play-public",
                        crate::t!("shares.play_public"),
                        &hobel_icons::PLAY,
                        false,
                        busy,
                        k,
                        |s, tx| s.play_active_public_share(tx),
                    ))
                    .children(
                        (s.shares.is_admin
                            && s.shares.confirm != Some(ShareConfirm::RevokePublicShare))
                        .then(|| {
                            small_btn(
                                "share-revoke-public",
                                crate::t!("shares.revoke_public"),
                                &hobel_icons::TRASH_2,
                                false,
                                busy,
                                k,
                                |s, _| s.request_share_confirm(ShareConfirm::RevokePublicShare),
                            )
                        }),
                    ),
            );
        if s.shares.confirm == Some(ShareConfirm::RevokePublicShare) {
            public_card = public_card.child(confirm_box(
                crate::t!("shares.confirm_revoke_body"),
                crate::t!("shares.confirm_revoke_btn"),
                true,
                busy,
                k,
            ));
        }
    } else if !s.shares.is_admin {
        public_card = public_card.child(notice_box(
            "share-public-no-admin",
            crate::t!("shares.admin_required"),
            k,
        ));
    } else {
        public_card = public_card
            .child(
                row()
                    .gap(6.0)
                    .flex_wrap()
                    .children(ShareExpiryOption::ALL.map(|opt| {
                        Chip::new(opt.label())
                            .variant(ChipVariant::Filter)
                            .selected(s.shares.expiry == opt)
                            .on_press(move |s: &mut State| s.set_share_expiry(opt))
                            .build(k)
                            .key(format!("share-exp-{}", opt.label()))
                            .min_h(44.0)
                            .min_w(44.0)
                    })),
            )
            .child(switch_row(
                "share-downloadable",
                crate::t!("shares.allow_download"),
                s.shares.downloadable,
                k,
                |s, _| s.toggle_share_downloadable(),
            ))
            .child(
                text_input(&s.shares.slug_input, ts(14.5, 450.0).leading(19.0))
                    .key("share-slug-input")
                    .single_line()
                    .w_full()
                    .min_h(44.0)
                    .px(12.0)
                    .py(10.0)
                    .radius(10.0)
                    .fill(k.c.layer_02)
                    .color(k.c.text_base)
                    .placeholder(crate::t!("shares.slug_placeholder"), k.c.text_faint)
                    .caret(k.c.text_accent, k.selection())
                    .label(crate::t!("shares.slug_label"))
                    .on_edit(|s: &mut State| &mut s.shares.slug_input),
            );
        if s.shares.confirm == Some(ShareConfirm::CreatePublicShare) {
            let scope = crate::tf!(
                "shares.confirm_create_body",
                "expiry" => s.shares.expiry.label(),
                "download" => if s.shares.downloadable {
                    crate::t!("shares.download_allowed")
                } else {
                    crate::t!("shares.stream_only")
                }
            );
            public_card = public_card.child(confirm_box(
                &scope,
                crate::t!("shares.confirm_create_btn"),
                false,
                busy,
                k,
            ));
        } else {
            public_card = public_card.child(row().pt(2.0).child(small_btn(
                "share-create-public",
                crate::t!("shares.create_public"),
                &hobel_icons::SHARE_2,
                false,
                busy,
                k,
                |s, _| s.request_share_confirm(ShareConfirm::CreatePublicShare),
            )));
        }
    }
    content = content.child(public_card);

    // 3. RSS feed (unauthenticated podcast feed).
    let active_rss = s.shares.info.as_ref().and_then(|i| i.rss_feed.as_ref());
    let mut rss_card = section_card(k)
        .key("share-rss-section")
        .child(eyebrow(crate::t!("shares.rss_section_title"), k))
        .child(body(crate::t!("shares.rss_privacy_note"), k));

    if let Some(feed) = active_rss {
        rss_card = rss_card
            .child(url_preview("share-rss-url", &feed.feed_url, k))
            .child(
                text(if feed.prevent_indexing {
                    crate::t!("shares.rss_blocked_indexing")
                } else {
                    crate::t!("shares.rss_allow_indexing")
                })
                .font(ts(12.5, 600.0).leading(17.0))
                .color(k.c.text_muted)
                .wrap(),
            )
            .child(
                row()
                    .pt(2.0)
                    .gap(8.0)
                    .flex_wrap()
                    .child(small_btn(
                        "share-copy-rss",
                        crate::t!("shares.copy_rss"),
                        &hobel_icons::SHARE_2,
                        true,
                        busy,
                        k,
                        |s, tx| s.share_rss_link(tx),
                    ))
                    .child(small_btn(
                        "share-play-rss",
                        crate::t!("shares.play_rss"),
                        &hobel_icons::PLAY,
                        false,
                        busy,
                        k,
                        |s, tx| s.play_active_rss_feed(tx),
                    ))
                    .children(
                        (s.shares.is_admin
                            && signed_in
                            && online
                            && s.shares.confirm != Some(ShareConfirm::CloseRssFeed))
                        .then(|| {
                            small_btn(
                                "share-close-rss",
                                crate::t!("shares.close_rss"),
                                &hobel_icons::TRASH_2,
                                false,
                                busy,
                                k,
                                |s, _| s.request_share_confirm(ShareConfirm::CloseRssFeed),
                            )
                        }),
                    ),
            );
        if s.shares.confirm == Some(ShareConfirm::CloseRssFeed) {
            rss_card = rss_card.child(confirm_box(
                crate::t!("shares.confirm_close_rss_body"),
                crate::t!("shares.confirm_close_rss_btn"),
                true,
                busy,
                k,
            ));
        }
    } else if signed_in && online && !s.shares.loading {
        if !s.shares.is_admin {
            rss_card = rss_card.child(notice_box(
                "share-rss-no-admin",
                crate::t!("shares.admin_required_rss"),
                k,
            ));
        } else {
            rss_card = rss_card
                .child(switch_row(
                    "share-rss-noindex",
                    crate::t!("shares.rss_prevent_indexing"),
                    s.shares.rss_prevent_indexing,
                    k,
                    |s, _| s.toggle_rss_prevent_indexing(),
                ))
                .child(
                    text_input(&s.shares.rss_slug_input, ts(14.5, 450.0).leading(19.0))
                        .key("share-rss-slug-input")
                        .single_line()
                        .w_full()
                        .min_h(44.0)
                        .px(12.0)
                        .py(10.0)
                        .radius(10.0)
                        .fill(k.c.layer_02)
                        .color(k.c.text_base)
                        .placeholder(crate::t!("shares.slug_placeholder"), k.c.text_faint)
                        .caret(k.c.text_accent, k.selection())
                        .label(crate::t!("shares.rss_slug_label"))
                        .on_edit(|s: &mut State| &mut s.shares.rss_slug_input),
                );
            if s.shares.confirm == Some(ShareConfirm::OpenRssFeed) {
                rss_card = rss_card.child(confirm_box(
                    crate::t!("shares.confirm_open_rss_body"),
                    crate::t!("shares.confirm_open_rss_btn"),
                    false,
                    busy,
                    k,
                ));
            } else {
                rss_card = rss_card.child(row().pt(2.0).child(small_btn(
                    "share-open-rss",
                    crate::t!("shares.open_rss"),
                    &hobel_icons::SHARE_2,
                    false,
                    busy,
                    k,
                    |s, _| s.request_share_confirm(ShareConfirm::OpenRssFeed),
                )));
            }
        }
    }
    content = content.child(rss_card);

    Dialog::new("share-book-dialog", crate::t!("shares.dialog_title"))
        .open(true)
        .bottom_aligned()
        .fit()
        .width(520.0)
        .on_close(|s: &mut State| s.close_share_dialog())
        .child(content)
        .build(k, layer);
}

pub fn build_open_link(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let busy = s.shares.open_link_busy;
    let mut content = col()
        .key("open-share-link-body")
        .w_full()
        .gap(12.0)
        .child(body(crate::t!("shares.open_link_desc"), k))
        .child(
            text_input(&s.shares.open_link_input, ts(14.5, 450.0).leading(19.0))
                .key("open-share-link-input")
                .single_line()
                .w_full()
                .min_h(48.0)
                .px(14.0)
                .py(12.0)
                .radius(12.0)
                .fill(k.c.layer_02)
                .color(k.c.text_base)
                .placeholder(crate::t!("shares.open_link_placeholder"), k.c.text_faint)
                .caret(k.c.text_accent, k.selection())
                .label(crate::t!("shares.open_link_title"))
                .on_edit(|s: &mut State| &mut s.shares.open_link_input)
                .on_submit(|s: &mut State, tx| s.open_public_link_from_input(tx)),
        );
    if let Some(err) = &s.shares.open_link_error {
        content = content.child(
            text(err.clone())
                .font(ts(13.5, 500.0).leading(18.0))
                .color(k.c.danger.fg)
                .wrap(),
        );
    }
    content = content.child(small_btn(
        "open-share-link-play",
        if busy {
            crate::t!("book.opening")
        } else {
            crate::t!("shares.open_link_play")
        },
        &hobel_icons::PLAY,
        true,
        busy,
        k,
        |s, tx| s.open_public_link_from_input(tx),
    ));

    Dialog::new(
        "open-share-link-dialog",
        crate::t!("shares.open_link_title"),
    )
    .open(true)
    .fit()
    .width(440.0)
    .on_close(|s: &mut State| s.close_share_dialog())
    .child(content)
    .build(k, layer);
}

fn section_card(k: &Kit) -> El {
    col()
        .w_full()
        .padding(14.0)
        .gap(8.0)
        .radius(14.0)
        .fill(k.c.layer_01)
}

fn url_preview(key: &str, url: &str, k: &Kit) -> El {
    el().key(key)
        .w_full()
        .px(10.0)
        .py(8.0)
        .radius(10.0)
        .fill(k.c.layer_02)
        .child(
            text(url.to_owned())
                .font(ts(12.5, 500.0).leading(17.0))
                .color(k.c.text_base)
                .wrap(),
        )
}

fn notice_box(key: &str, msg: &str, k: &Kit) -> El {
    el().key(key)
        .w_full()
        .px(10.0)
        .py(8.0)
        .radius(10.0)
        .fill(k.c.layer_02)
        .child(
            text(msg.to_owned())
                .font(ts(13.0, 500.0).leading(18.0))
                .color(k.c.text_muted)
                .wrap(),
        )
}

fn switch_row(
    key: &str,
    label: &str,
    checked: bool,
    k: &Kit,
    toggle: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(
            text(label.to_owned())
                .font(ts(14.0, 500.0).leading(19.0))
                .color(k.c.text_base)
                .grow(1.0)
                .reflow()
                .a11y_hidden(),
        )
        .child(
            Switch::new(checked)
                .label(label)
                .hide_label()
                .on_toggle_tx(toggle)
                .build(k)
                .min_h(44.0)
                .key(key),
        )
}

fn confirm_box(message: &str, confirm_label: &str, danger: bool, busy: bool, k: &Kit) -> El {
    col()
        .key("share-confirm-box")
        .w_full()
        .padding(12.0)
        .gap(10.0)
        .radius(12.0)
        .fill(if danger { k.c.danger.bg } else { k.c.layer_02 })
        .child(
            text(message.to_owned())
                .font(ts(13.5, 500.0).leading(18.0))
                .color(if danger { k.c.danger.fg } else { k.c.text_base })
                .wrap(),
        )
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .child(small_btn(
                    "share-confirm-action",
                    confirm_label,
                    &hobel_icons::CHECK_CIRCLE_2,
                    !danger,
                    busy,
                    k,
                    |s, tx| s.confirm_share_action(tx),
                ))
                .child(small_btn(
                    "share-cancel-confirm",
                    crate::t!("app.cancel"),
                    &hobel_icons::X,
                    false,
                    busy,
                    k,
                    |s, _| s.cancel_share_confirm(),
                )),
        )
}

fn small_btn(
    key: &str,
    label: &str,
    symbol: &'static Icon,
    primary: bool,
    disabled: bool,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let fill = if primary { k.c.bg_accent } else { k.c.layer_02 };
    let fg = if primary {
        k.c.submit_fg
    } else {
        k.c.text_base
    };
    let mut btn = row()
        .key(key)
        .min_h(44.0)
        .px(14.0)
        .gap(8.0)
        .center()
        .radius(999.0)
        .fill(if disabled {
            k.c.layer_02.alpha(0.5)
        } else {
            fill
        })
        .role("button")
        .label(label)
        .disabled(disabled)
        .cursor(if disabled {
            Cursor::Default
        } else {
            Cursor::Pointer
        })
        .child(
            icon(symbol, 16.0)
                .color(if disabled { k.c.icon_faint } else { fg })
                .a11y_hidden(),
        )
        .child(
            text(label.to_owned())
                .font(ts(13.5, 650.0).leading(18.0))
                .color(if disabled { k.c.text_faint } else { fg })
                .a11y_hidden(),
        );
    if !disabled {
        btn = k.focus_ring(k.interactive(btn.on_press_tx(f)), 2.0, -2.0);
    }
    btn
}
