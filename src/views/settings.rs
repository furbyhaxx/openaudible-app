use hobel::{Cursor, El, Icon, Tx, col, icon, row, text};
use hobel_kit::{Chip, ChipVariant, Kit, SegmentedControl, Switch};

use super::{action, margins, viewport};
use crate::State;
use crate::i18n::LanguageMode;
#[cfg(not(target_arch = "wasm32"))]
use crate::model::fmt_bytes;
use crate::player::RATES;
use crate::sources::{LibrarySource, SourceKind, SourceStatus, grouping_label};
use crate::state::ThemeMode;
use crate::theme::{Leading, Reflow, body, eyebrow, hairline, heading, surface, ts};

pub fn render(s: &State, k: &Kit, width: f32, bottom_pad: f32, wallpaper_palette: bool) -> El {
    let themes = [ThemeMode::System, ThemeMode::Dark, ThemeMode::Light];
    let selected = themes.iter().position(|mode| *mode == s.theme_mode);

    let mut appearance = section(crate::t!("settings.appearance"), k)
        .child(body(crate::t!("settings.appearance_desc"), k))
        .child(
            SegmentedControl::new(
                &[
                    crate::t!("settings.theme_system"),
                    crate::t!("settings.theme_dark"),
                    crate::t!("settings.theme_light"),
                ],
                selected,
            )
            .label(crate::t!("settings.color_scheme"))
            .width(None)
            .on_pick(move |s: &mut State, index, tx| {
                s.set_theme(themes[index]);
                tx.set_system_bars_appearance(crate::theme::bar_appearance(s.theme_mode));
            })
            .build(k),
        );
    if wallpaper_palette {
        appearance = appearance.child(switch_row(
            "settings-wallpaper-colors",
            crate::t!("settings.wallpaper_colors"),
            crate::t!("settings.wallpaper_colors_desc"),
            s.wallpaper_colors,
            k,
            |s, _| s.set_wallpaper_colors(!s.wallpaper_colors),
        ));
    }

    let languages = LanguageMode::ALL;
    let language = section(crate::t!("settings.language"), k)
        .child(body(crate::t!("settings.language_desc"), k))
        .child(
            SegmentedControl::new(
                &[
                    crate::t!("settings.language_system"),
                    crate::t!("settings.language_en"),
                    crate::t!("settings.language_de"),
                ],
                Some(s.language_mode.index()),
            )
            .label(crate::t!("settings.language"))
            .width(None)
            .on_pick(move |s: &mut State, index, _| s.set_language(languages[index]))
            .build(k)
            .key("settings-language"),
        );

    let sources_card = render_sources_section(s, k);

    let rate = section(crate::t!("settings.default_speed"), k)
        .child(body(crate::t!("settings.default_speed_desc"), k))
        .child(
            row()
                .pt(2.0)
                .gap(6.0)
                .flex_wrap()
                .children(RATES.map(|rate| {
                    chip(
                        super::player_controls::format_rate(rate),
                        s.default_rate == rate,
                        k,
                        move |s| s.set_default_rate(rate),
                    )
                })),
        );

    let intervals =
        section(crate::t!("settings.skip_intervals"), k)
            .child(body(crate::t!("settings.skip_intervals_desc"), k))
            .child(row().pt(2.0).gap(6.0).flex_wrap().children(
                [(10, 15), (15, 30), (30, 60)].map(|skip| {
                    chip(
                        format!("−{}s / +{}s", skip.0, skip.1),
                        s.player.skip == skip,
                        k,
                        move |s| s.set_skip(skip),
                    )
                }),
            ));

    let progress_sync = section(crate::t!("settings.progress_sync"), k)
        .child(body(crate::t!("settings.progress_sync_desc"), k))
        .child(switch_row(
            "settings-progress-sync",
            crate::t!("settings.progress_sync_toggle"),
            crate::t!("settings.progress_sync_toggle_desc"),
            s.progress_sync_enabled(),
            k,
            |s, tx| s.set_progress_sync(!s.progress_sync_enabled(), tx),
        ));

    let updates_card = (!cfg!(target_arch = "wasm32")).then(|| render_updates_section(s, k));
    #[cfg(not(target_arch = "wasm32"))]
    let downloads_card = s
        .downloads
        .store
        .enabled()
        .then(|| render_downloads_section(s, k));
    #[cfg(target_arch = "wasm32")]
    let downloads_card = Some(render_web_downloads_section(k));

    let about = section(crate::t!("settings.about"), k)
        .child(
            text(crate::tf!(
                "settings.version_line",
                "version" => crate::updater::CURRENT_VERSION
            ))
            .font(ts(13.5, 600.0).leading(18.0))
            .color(k.c.text_base),
        )
        .child(
            text(crate::t!("settings.about_body"))
                .font(ts(14.0, 400.0).leading(20.0))
                .color(k.c.text_muted)
                .wrap(),
        );

    let stats = {
        let total_secs = s.stats.total_seconds();
        let total_mins = total_secs / 60;
        let hours = total_mins / 60;
        let mins = total_mins % 60;
        let listened_label = if hours > 0 {
            crate::tf!("time.listened_hm", "h" => hours, "m" => mins)
        } else if total_mins > 0 || total_secs == 0 {
            crate::tf!("time.listened_m", "m" => mins)
        } else {
            crate::tf!("settings.stats_listened_s", "s" => total_secs)
        };
        let streak = s.current_streak_days();
        let streak_label = crate::tp!("count.streak", streak as usize);
        let sessions_label = crate::tp!("settings.stats_sessions", s.stats.sessions as usize);
        let summary_line = format!("{streak_label} · {listened_label} · {sessions_label}");

        let today_secs = s.today_listened_seconds();
        let today_mins = today_secs / 60;
        let today_short = if today_mins >= 60 {
            crate::tf!("time.short_hm", "h" => today_mins / 60, "m" => today_mins % 60)
        } else if today_mins > 0 || today_secs == 0 {
            crate::tf!("time.short_m", "m" => today_mins)
        } else {
            crate::tf!("settings.stats_short_s", "s" => today_secs)
        };
        let today_label = crate::tf!("settings.stats_today", "time" => today_short);
        let finished_count = s.books.iter().filter(|b| b.finished).count();
        let finished_label = crate::tf!("settings.stats_finished", "count" => finished_count);
        let queued_label = crate::tf!("count.queued", "count" => s.queue.len());
        let best = s.stats.longest_streak().max(streak);
        let mut details = vec![today_label];
        if best > 0 {
            let best_days = crate::tp!("settings.stats_days", best as usize);
            details.push(crate::tf!("settings.stats_best_streak", "streak" => best_days));
        }
        details.push(finished_label);
        details.push(queued_label);

        section(crate::t!("settings.listening_stats"), k)
            .key("settings-listening-stats")
            .child(
                text(crate::t!("settings.stats_device_only"))
                    .font(k.ty.small)
                    .color(k.c.text_muted)
                    .wrap(),
            )
            .child(
                text(summary_line)
                    .key("settings-stats-summary")
                    .font(ts(14.5, 600.0).leading(20.0))
                    .color(k.c.text_base)
                    .wrap(),
            )
            .child(body(details.join(" · "), k).key("settings-stats-details"))
    };

    let sections = if width < 780.0 {
        col()
            .w_full()
            .gap(14.0)
            .child(sources_card)
            .child(stats)
            .children(downloads_card)
            .children(updates_card)
            .child(language)
            .child(appearance)
            .child(rate)
            .child(intervals)
            .child(progress_sync)
            .child(about)
    } else {
        row()
            .w_full()
            .items_start()
            .gap(16.0)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(16.0)
                    .child(stats)
                    .child(sources_card)
                    .children(downloads_card)
                    .children(updates_card)
                    .child(about),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(16.0)
                    .child(language)
                    .child(appearance)
                    .child(rate)
                    .child(intervals)
                    .child(progress_sync),
            )
    };

    let pad = margins(width);
    viewport(
        "settings",
        col()
            .w_full()
            .max_w(1040.0)
            .px(pad)
            .pt(8.0)
            .pb(bottom_pad)
            .child(sections),
    )
}

fn render_updates_section(s: &State, k: &Kit) -> El {
    use crate::updater::{InstallMode, UpdateStatus};

    let web = cfg!(target_arch = "wasm32");
    let mode_index = usize::from(s.updater.enabled);

    let mode = InstallMode::current(s.updater.enabled);
    let check_text = match &s.updater.status {
        UpdateStatus::Idle => crate::tf!(
            "updater.status_idle",
            "version" => crate::updater::CURRENT_VERSION
        ),
        UpdateStatus::Checking => crate::t!("updater.status_checking").into(),
        UpdateStatus::UpToDate => crate::tf!(
            "updater.status_up_to_date",
            "version" => crate::updater::CURRENT_VERSION
        ),
        UpdateStatus::NoCompatibleBuild { version } => {
            crate::tf!("updater.no_build", "version" => version)
        }
        UpdateStatus::Downloading { version } => {
            crate::tf!("updater.status_downloading", "version" => version)
        }
        UpdateStatus::Installed { version } => {
            crate::tf!("updater.status_installed", "version" => version)
        }
        UpdateStatus::Error(err) => err.clone(),
    };
    let check_color = match &s.updater.status {
        UpdateStatus::Downloading { .. } | UpdateStatus::Installed { .. } => k.c.text_accent,
        UpdateStatus::Error(_) => k.c.danger.fg,
        _ => k.c.text_muted,
    };

    // A downloaded update outranks the latest check result, which only adds a second line.
    let ready = s.updater.staged.as_ref().map(|staged| {
        let version = &staged.release.version;
        if staged.permission_needed {
            return crate::tf!("updater.status_permission", "version" => version);
        }
        match mode {
            InstallMode::ExplicitOnly => {
                crate::tf!("updater.status_ready_android", "version" => version)
            }
            InstallMode::OnClose => {
                crate::tf!("updater.status_ready_desktop_auto", "version" => version)
            }
            InstallMode::Manual => {
                crate::tf!("updater.status_ready_desktop_manual", "version" => version)
            }
        }
    });
    let status_line = |label: String, color| {
        text(label)
            .font(ts(13.5, 600.0).leading(18.0))
            .color(color)
            .wrap()
    };

    let mut card = section(crate::t!("updater.title"), k).child(body(crate::t!("updater.desc"), k));
    match ready {
        Some(ready) => {
            card = card.child(status_line(ready, k.c.text_accent));
            if !matches!(
                s.updater.status,
                UpdateStatus::Idle | UpdateStatus::UpToDate
            ) {
                card = card.child(status_line(check_text, check_color));
            }
        }
        None => card = card.child(status_line(check_text, check_color)),
    }

    if !web {
        let mode_hint = match mode {
            _ if !s.updater.enabled => crate::t!("updater.mode_hint_manual"),
            InstallMode::ExplicitOnly => crate::t!("updater.mode_hint_auto_android"),
            _ => crate::t!("updater.mode_hint_auto_desktop"),
        };
        card = card.child(
            SegmentedControl::new(
                &[
                    crate::t!("updater.mode_manual"),
                    crate::t!("updater.mode_auto"),
                ],
                Some(mode_index),
            )
            .label(crate::t!("updater.mode_label"))
            .width(None)
            .on_pick(|s: &mut State, index, tx| s.set_auto_update_enabled(index == 1, tx))
            .build(k)
            .key("settings-auto-update"),
        );
        card = card.child(body(mode_hint, k));

        let mut actions = row().pt(4.0).gap(8.0).flex_wrap();
        if let Some((release, _)) = s.updater.ready_release() {
            actions = actions.child(action(
                "settings-install-update",
                &crate::tf!("updater.install_version", "version" => release.version),
                Some(&hobel_icons::DOWNLOAD),
                true,
                k,
                |s, tx| s.install_staged_update(tx),
            ));
            actions = actions.child(action(
                "settings-skip-update",
                crate::t!("updater.skip"),
                None,
                false,
                k,
                |s, tx| s.skip_staged_update(tx),
            ));
        }
        let mut check_btn = hobel_kit::Button::new(crate::t!("updater.check_now"))
            .variant(hobel_kit::ButtonVariant::Neutral)
            .icon(&hobel_icons::REFRESH_CW)
            .disabled(s.updater.is_busy());
        if !s.updater.is_busy() {
            check_btn = check_btn.on_press_tx(|s: &mut State, tx| s.check_for_updates(true, tx));
        }
        actions = actions.child(
            check_btn
                .build(k)
                .key("settings-check-updates")
                .min_h(44.0)
                .min_w(44.0)
                .radius(999.0),
        );
        card = card.child(actions);
    }

    card
}

fn render_sources_section(s: &State, k: &Kit) -> El {
    let sources = s.configured_sources();
    let web = cfg!(target_arch = "wasm32");

    let mut card = section(crate::t!("settings.library_sources"), k);
    if !s.credential_errors.is_empty() {
        card = card.child(
            body(crate::t!("settings.credential_failure"), k).key("credential-failure-warning"),
        );
    }
    if s.demo_mode {
        card = card.child(action(
            "leave-demo",
            crate::t!("settings.leave_demo"),
            None,
            false,
            k,
            |s, _| s.leave_demo(),
        ));
    }
    if sources.is_empty() {
        card = card
            .child(eyebrow(crate::t!("settings.demo_eyebrow"), k))
            .child(body(crate::t!("settings.demo_desc"), k));
    } else {
        let mut list = col().w_full().gap(10.0);
        for (idx, src) in sources.iter().enumerate() {
            list = list.child(source_row(s, src, k));
            if idx + 1 < sources.len() {
                list = list.child(hairline(k));
            }
        }
        card = card.child(list);
    }

    let mut add_row = row().pt(6.0).gap(8.0).flex_wrap();
    if !web {
        add_row = add_row.child(action(
            "settings-add-local",
            crate::t!("settings.add_local"),
            Some(&hobel_icons::FOLDER_PLUS),
            false,
            k,
            |s, _| s.open_add_local_wizard(true),
        ));
    }
    add_row = add_row
        .child(action(
            "settings-add-server",
            crate::t!("settings.add_server"),
            Some(&hobel_icons::SERVER),
            false,
            k,
            |s, _| s.open_add_server_wizard(true),
        ))
        .child(action(
            "settings-refresh",
            if sources.is_empty() {
                crate::t!("home.refresh_library")
            } else {
                crate::t!("settings.refresh_all")
            },
            Some(&hobel_icons::REFRESH_CW),
            false,
            k,
            State::refresh_library,
        ))
        .child(action(
            "settings-open-share-link",
            crate::t!("shares.open_link_btn"),
            Some(&hobel_icons::SHARE_2),
            false,
            k,
            |s, _| s.open_public_link_dialog(),
        ));

    card.child(add_row)
}

fn source_row(s: &State, src: &LibrarySource, k: &Kit) -> El {
    let (badge_icon, kind_meta) = match src.kind {
        SourceKind::Local => (
            &hobel_icons::FOLDER,
            src.grouping
                .map(|g| crate::tf!("settings.source_local_grouped", "grouping" => grouping_label(g)))
                .unwrap_or_else(|| crate::t!("settings.source_local").into()),
        ),
        SourceKind::Server => {
            let mut parts = vec![
                if src.media_type == "podcast" {
                    crate::t!("subtab.podcasts").to_string()
                } else {
                    crate::t!("settings.source_server").to_string()
                },
            ];
            if let Some(lib) = &src.library_name {
                parts.push(lib.clone());
            }
            if let Some(user) = &src.username {
                parts.push(format!("@{user}"));
            }
            let icon_sym = if src.media_type == "podcast" {
                &hobel_icons::PODCAST
            } else {
                &hobel_icons::SERVER
            };
            (icon_sym, parts.join(" · "))
        }
        SourceKind::Demo => (&hobel_icons::BOOK_HEADPHONES, crate::t!("app.demo").into()),
    };

    let signed_in_srv = src.kind == SourceKind::Server && s.server_sessions.contains_key(&src.id);
    let status_text = if !src.enabled {
        crate::t!("app.paused").into()
    } else if matches!(src.status, SourceStatus::Error(_)) {
        if src.kind == SourceKind::Server && !signed_in_srv {
            crate::t!("settings.source_reconnect_needed").into()
        } else {
            crate::t!("settings.source_error").into()
        }
    } else {
        src.status.summary_for(&src.media_type)
    };
    let error_detail = (src.enabled)
        .then(|| match &src.status {
            SourceStatus::Error(msg) => Some(msg.clone()),
            _ => None,
        })
        .flatten();
    let status_color = match &src.status {
        SourceStatus::Error(_) if src.enabled => k.c.danger.fg,
        SourceStatus::Ready { .. } | SourceStatus::Enriching { .. } if src.enabled => {
            k.c.text_accent
        }
        _ => k.c.text_muted,
    };
    let progress_bar = src
        .enabled
        .then(|| src.status.progress_ratio())
        .flatten()
        .map(|frac| {
            row()
                .w_full()
                .h(4.0)
                .radius(999.0)
                .fill(k.c.layer_03)
                .a11y_hidden()
                .child(
                    hobel::el()
                        .w_frac(frac.max(0.03))
                        .h_full()
                        .radius(999.0)
                        .fill(k.c.bg_accent),
                )
        });

    let enabled = src.enabled;

    col()
        .key(format!("source-row-{}", src.id))
        .w_full()
        .gap(8.0)
        .py(4.0)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(12.0)
                .child(
                    row()
                        .size(38.0, 38.0)
                        .center()
                        .radius(11.0)
                        .continuous_corners()
                        .fill(if enabled {
                            k.c.bg_accent.alpha(0.16)
                        } else {
                            k.c.layer_02
                        })
                        .a11y_hidden()
                        .child(icon(badge_icon, 18.0).color(if enabled {
                            k.c.text_accent
                        } else {
                            k.c.icon_muted
                        })),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            row()
                                .w_full()
                                .center_y()
                                .gap(8.0)
                                .child(
                                    text(src.name.clone())
                                        .font(ts(15.0, 650.0).leading(19.0))
                                        .color(if enabled {
                                            k.c.text_base
                                        } else {
                                            k.c.text_muted
                                        })
                                        .reflow(),
                                )
                                .child(
                                    text(status_text)
                                        .font(ts(12.0, 600.0).leading(16.0))
                                        .color(status_color)
                                        .reflow(),
                                )
                                .children(
                                    (src.kind == SourceKind::Server
                                        && src.enabled
                                        && s.server_sessions.contains_key(&src.id))
                                    .then(|| match s.event_status(&src.id) {
                                        crate::state::EventStatus::Live => Some((
                                            crate::t!("settings.events_live"),
                                            k.c.text_accent,
                                        )),
                                        crate::state::EventStatus::Reconnecting => Some((
                                            crate::t!("settings.events_reconnecting"),
                                            k.c.text_muted,
                                        )),
                                        _ => None,
                                    })
                                    .flatten()
                                    .map(|(label, color)| {
                                        text(label)
                                            .key(format!("source-events-{}", src.id))
                                            .font(ts(11.5, 600.0).leading(15.0))
                                            .color(color)
                                            .reflow()
                                    }),
                                ),
                        )
                        .child(
                            text(kind_meta)
                                .font(ts(12.5, 450.0).leading(16.0))
                                .color(k.c.text_muted)
                                .wrap(),
                        )
                        .child(
                            text(src.detail.clone())
                                .key(format!("source-detail-{}", src.id))
                                .font(ts(12.5, 450.0).leading(16.0))
                                .color(k.c.text_muted)
                                .wrap(),
                        ),
                ),
        )
        .children(error_detail.map(|msg| {
            row()
                .key(format!("source-error-{}", src.id))
                .w_full()
                .padding(10.0)
                .radius(10.0)
                .continuous_corners()
                .fill(k.c.danger.bg)
                .border(0.75, k.c.danger.fg.alpha(0.35))
                .gap(8.0)
                .child(
                    icon(&hobel_icons::ALERT_CIRCLE, 15.0)
                        .color(k.c.danger.fg)
                        .a11y_hidden(),
                )
                .child(
                    text(msg)
                        .font(ts(12.5, 500.0).leading(17.0))
                        .color(k.c.danger.fg)
                        .wrap()
                        .grow(1.0)
                        .min_w(0.0),
                )
        }))
        .children(progress_bar)
        .child(source_actions(s, src, k))
}

fn source_actions(s: &State, src: &LibrarySource, k: &Kit) -> El {
    if s.confirming_remove(&src.id) || s.confirming_sign_out(&src.id) {
        return confirm_panel(s, src, k);
    }
    let toggle_id = src.id.clone();
    let refresh_id = src.id.clone();
    let remove_id = src.id.clone();
    let is_local = src.kind == SourceKind::Local;
    let enabled = src.enabled;
    let server = src.kind == SourceKind::Server;
    let signed_in = s.server_sessions.contains_key(&src.id);
    let can_manage = server && signed_in && s.can_manage_server(&src.id);
    let admin_id = src.id.clone();
    let reconnect_id = src.id.clone();
    let library_id = src.id.clone();
    let sign_out_id = src.id.clone();

    row()
        .w_full()
        .gap(6.0)
        .flex_wrap()
        .child(small_action_btn(
            &format!("src-toggle-{}", src.id),
            if enabled {
                crate::t!("app.pause")
            } else {
                crate::t!("app.enable")
            },
            if enabled {
                &hobel_icons::EYE_OFF
            } else {
                &hobel_icons::EYE
            },
            false,
            k,
            move |s, tx| s.toggle_source_enabled(&toggle_id, tx),
        ))
        .child(small_action_btn_state(
            &format!("src-refresh-{}", src.id),
            if enabled && matches!(src.status, SourceStatus::Error(_)) {
                crate::t!("download.retry")
            } else if is_local {
                crate::t!("app.rescan")
            } else {
                crate::t!("app.refresh")
            },
            &hobel_icons::REFRESH_CW,
            false,
            !enabled,
            k,
            move |s, tx| {
                if is_local {
                    s.scan_local_source(&refresh_id, tx);
                } else {
                    s.refresh_server_source(&refresh_id, tx);
                }
            },
        ))
        .children((server && !signed_in).then(|| {
            small_action_btn(
                &format!("src-reconnect-{}", src.id),
                crate::t!("settings.sign_in_again"),
                &hobel_icons::LOG_IN,
                false,
                k,
                move |s, _| s.begin_reconnect(&reconnect_id),
            )
        }))
        .children((server && signed_in).then(|| {
            small_action_btn(
                &format!("src-library-{}", src.id),
                crate::t!("settings.change_library"),
                &hobel_icons::BOOK_HEADPHONES,
                false,
                k,
                move |s, _| s.begin_switch_library(&library_id),
            )
        }))
        .children(can_manage.then(|| {
            small_action_btn(
                &format!("src-admin-{}", src.id),
                crate::t!("admin.manage_server"),
                &hobel_icons::SLIDERS_HORIZONTAL,
                false,
                k,
                move |s, tx| s.open_server_admin(&admin_id, tx),
            )
        }))
        .children((server && signed_in).then(|| {
            small_action_btn(
                &format!("src-signout-{}", src.id),
                crate::t!("settings.sign_out"),
                &hobel_icons::LOG_OUT,
                false,
                k,
                move |s, _| s.request_sign_out(&sign_out_id),
            )
        }))
        .child(small_action_btn(
            &format!("src-remove-{}", src.id),
            crate::t!("app.remove"),
            &hobel_icons::TRASH_2,
            true,
            k,
            move |s, _| s.request_remove(&remove_id),
        ))
}

/// States what the pending sign-out or removal does and what it costs, before anything changes.
fn confirm_panel(s: &State, src: &LibrarySource, k: &Kit) -> El {
    let removing = s.confirming_remove(&src.id);
    let unsent = s.unsent_positions(&src.id);
    let updates = crate::tp!("count.unsent_updates", unsent);
    let title = if removing {
        crate::tf!("settings.confirm_remove_title", "name" => src.name)
    } else {
        crate::tf!("settings.confirm_sign_out_title", "name" => src.name)
    };
    let mut body_text = match (removing, src.kind) {
        (true, SourceKind::Server) => crate::t!("settings.confirm_remove_server_body").to_owned(),
        (true, _) => crate::t!("settings.confirm_remove_local_body").to_owned(),
        (false, _) => crate::t!("settings.confirm_sign_out_body").to_owned(),
    };
    if unsent > 0 {
        body_text.push(' ');
        body_text.push_str(&if removing {
            crate::tf!("settings.confirm_remove_pending", "updates" => updates)
        } else {
            crate::tf!("settings.confirm_sign_out_pending", "updates" => updates)
        });
    }

    col()
        .key(format!("src-confirm-{}", src.id))
        .w_full()
        .gap(8.0)
        .role("group")
        .label(&title)
        .child(heading(&title, 15.0, k))
        .child(body(body_text, k))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .child(small_action_btn(
                    &format!("src-confirm-cancel-{}", src.id),
                    crate::t!("app.cancel"),
                    &hobel_icons::X,
                    false,
                    k,
                    |s, _| s.cancel_account_action(),
                ))
                .child(small_action_btn(
                    &format!("src-confirm-ok-{}", src.id),
                    if removing {
                        crate::t!("settings.confirm_remove_action")
                    } else {
                        crate::t!("settings.sign_out")
                    },
                    if removing {
                        &hobel_icons::TRASH_2
                    } else {
                        &hobel_icons::LOG_OUT
                    },
                    removing,
                    k,
                    |s, tx| s.confirm_account_action(tx),
                )),
        )
}

fn small_action_btn(
    key: &str,
    label: &str,
    symbol: &'static Icon,
    danger: bool,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    small_action_btn_state(key, label, symbol, danger, false, k, f)
}

fn small_action_btn_state(
    key: &str,
    label: &str,
    symbol: &'static Icon,
    danger: bool,
    disabled: bool,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let fg = if disabled {
        k.c.text_faint
    } else if danger {
        k.c.danger.fg
    } else {
        k.c.text_base
    };
    let bg = if disabled {
        k.c.layer_02.alpha(0.5)
    } else if danger {
        k.c.danger.bg
    } else {
        k.c.layer_02
    };
    let btn = row()
        .key(key)
        .min_h(44.0)
        .min_w(44.0)
        .px(12.0)
        .gap(6.0)
        .center()
        .radius(10.0)
        .continuous_corners()
        .fill(bg)
        .role("button")
        .label(label)
        .disabled(disabled)
        .focusable(!disabled)
        .cursor(if disabled {
            Cursor::Default
        } else {
            Cursor::Pointer
        })
        .child(
            icon(symbol, 14.0)
                .color(if disabled { k.c.icon_faint } else { fg })
                .a11y_hidden(),
        )
        .child(
            text(label.to_string())
                .font(ts(13.0, 600.0).leading(17.0))
                .color(fg)
                .a11y_hidden(),
        );
    if disabled {
        btn
    } else {
        k.focus_ring(k.interactive(btn.on_press_tx(f)), 2.0, -2.0)
    }
}

fn section(title: &str, k: &Kit) -> El {
    surface(k)
        .padding(18.0)
        .gap(8.0)
        .child(heading(title, 18.0, k))
}

fn chip(label: String, selected: bool, k: &Kit, f: impl Fn(&mut State) + 'static) -> El {
    Chip::new(label.clone())
        .variant(ChipVariant::Filter)
        .selected(selected)
        .on_press(f)
        .build(k)
        .key(label)
        .min_h(44.0)
        .min_w(44.0)
}

/// A setting that turns on and off: label and explanation on the left, the switch on the right.
fn switch_row(
    key: &str,
    label: &str,
    description: &str,
    checked: bool,
    k: &Kit,
    toggle: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    row()
        .w_full()
        .pt(4.0)
        .gap(12.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .a11y_hidden()
                .child(
                    text(label.to_string())
                        .font(k.ty.body_medium)
                        .color(k.c.text_base),
                )
                .child(
                    text(description.to_string())
                        .font(k.ty.small)
                        .color(k.c.text_muted)
                        .wrap(),
                ),
        )
        .child(
            Switch::new(checked)
                .label(label)
                .hide_label()
                .on_toggle_tx(toggle)
                .build(k)
                .description(description)
                .min_h(44.0)
                .key(key),
        )
}

#[cfg(target_arch = "wasm32")]
fn render_web_downloads_section(k: &Kit) -> El {
    section(crate::t!("settings.downloads"), k)
        .key("settings-downloads")
        .child(body(crate::t!("settings.downloads_web_desc"), k))
}

#[cfg(not(target_arch = "wasm32"))]
fn render_downloads_section(s: &State, k: &Kit) -> El {
    let (downloads, cache) = s.downloads.store.usage();
    let entries = s.download_entries();
    let mut card = section(crate::t!("settings.downloads"), k)
        .key("settings-downloads")
        .child(body(crate::t!("settings.downloads_desc"), k))
        .child(
            text(crate::tf!(
                "settings.downloads_usage",
                "downloads" => fmt_bytes(downloads),
                "cache" => fmt_bytes(cache),
                "limit" => fmt_bytes(crate::downloads::CACHE_LIMIT_BYTES),
            ))
            .font(ts(13.5, 500.0).leading(18.0))
            .font_features([(*b"tnum", 1)])
            .color(k.c.text_base)
            .wrap(),
        )
        .children(cfg!(target_os = "android").then(|| {
            switch_row(
                "settings-mobile-downloads",
                crate::t!("settings.mobile_downloads"),
                crate::t!("settings.mobile_downloads_desc"),
                s.downloads.allow_mobile,
                k,
                |s, _| s.set_mobile_downloads(!s.downloads.allow_mobile),
            )
        }))
        .child(row().pt(4.0).child(action(
            "settings-clear-cache",
            crate::t!("settings.clear_cache"),
            Some(&hobel_icons::TRASH_2),
            false,
            k,
            |s, tx| s.clear_listening_cache(tx),
        )))
        .child(hairline(k));

    if entries.is_empty() {
        card = card.child(body(crate::t!("settings.downloads_empty"), k));
    } else {
        let rows = entries
            .into_iter()
            .map(|entry| download_entry_row(entry, k));
        card = card.child(
            col()
                .key("settings-downloads-list")
                .w_full()
                .gap(8.0)
                .children(rows),
        );
        if s.downloads.confirm_remove_all {
            let title = crate::t!("settings.confirm_remove_downloads_title");
            card = card.child(
                col()
                    .key("settings-remove-all-confirm")
                    .w_full()
                    .pt(4.0)
                    .gap(8.0)
                    .role("group")
                    .label(title)
                    .child(heading(title, 15.0, k))
                    .child(body(crate::t!("settings.confirm_remove_downloads_body"), k))
                    .child(
                        row()
                            .w_full()
                            .gap(6.0)
                            .flex_wrap()
                            .child(small_action_btn(
                                "settings-remove-all-cancel",
                                crate::t!("app.cancel"),
                                &hobel_icons::X,
                                false,
                                k,
                                |s, _| s.cancel_remove_all_downloads(),
                            ))
                            .child(small_action_btn(
                                "settings-remove-all-ok",
                                crate::t!("settings.confirm_remove_downloads_action"),
                                &hobel_icons::TRASH_2,
                                true,
                                k,
                                |s, tx| s.confirm_remove_all_downloads(tx),
                            )),
                    ),
            );
        } else {
            card = card.child(row().pt(4.0).child(small_action_btn(
                "settings-remove-all-downloads",
                crate::t!("settings.remove_all_downloads"),
                &hobel_icons::TRASH_2,
                true,
                k,
                |s, _| s.request_remove_all_downloads(),
            )));
        }
    }
    card
}

#[cfg(not(target_arch = "wasm32"))]
fn download_entry_row(entry: crate::state::download_manager::DownloadEntry, k: &Kit) -> El {
    use crate::state::download_manager::DownloadStatus;

    let status_text = match entry.status {
        DownloadStatus::Preparing => crate::t!("download.preparing").to_owned(),
        DownloadStatus::Queued => crate::t!("download.queued").to_owned(),
        DownloadStatus::WaitingForWifi => crate::t!("download.waiting_wifi").to_owned(),
        DownloadStatus::Downloading(Some(share)) => {
            crate::tf!("download.downloading", "percent" => (share * 100.0).clamp(0.0, 100.0).round() as u32)
        }
        DownloadStatus::Downloading(None) => crate::t!("download.downloading_unknown").to_owned(),
        DownloadStatus::Failed => entry.error.as_deref().map_or_else(
            || crate::t!("download.failed").to_owned(),
            |e| crate::tf!("settings.download_item_failed", "error" => e),
        ),
        DownloadStatus::Downloaded => crate::t!("download.downloaded").to_owned(),
        DownloadStatus::Unavailable | DownloadStatus::NotDownloaded => String::new(),
    };
    let detail = if entry.status == DownloadStatus::Failed {
        status_text
    } else if let Some(total) = entry.total_bytes
        && entry.status != DownloadStatus::Downloaded
    {
        crate::tf!(
            "settings.download_item_progress",
            "status" => status_text,
            "done" => fmt_bytes(entry.bytes_on_disk),
            "total" => fmt_bytes(total),
        )
    } else if entry.bytes_on_disk > 0 {
        crate::tf!(
            "settings.download_item_bytes",
            "status" => status_text,
            "bytes" => fmt_bytes(entry.bytes_on_disk),
        )
    } else {
        status_text
    };

    let book_id = entry.book_id;
    let mut actions = row().gap(6.0).flex_wrap();
    match entry.status {
        DownloadStatus::Failed => {
            let retry_id = book_id.clone();
            let rem_id = book_id.clone();
            actions = actions
                .child(small_action_btn(
                    &format!("dl-retry-{book_id}"),
                    crate::t!("download.retry"),
                    &hobel_icons::REFRESH_CW,
                    false,
                    k,
                    move |s, tx| s.retry_download(&retry_id, tx),
                ))
                .child(small_action_btn(
                    &format!("dl-remove-{book_id}"),
                    crate::t!("download.remove"),
                    &hobel_icons::TRASH_2,
                    true,
                    k,
                    move |s, tx| s.remove_download(&rem_id, tx),
                ));
        }
        DownloadStatus::Downloaded => {
            let rem_id = book_id.clone();
            actions = actions.child(small_action_btn(
                &format!("dl-remove-{book_id}"),
                crate::t!("download.remove"),
                &hobel_icons::TRASH_2,
                true,
                k,
                move |s, tx| s.remove_download(&rem_id, tx),
            ));
        }
        DownloadStatus::Preparing
        | DownloadStatus::Queued
        | DownloadStatus::WaitingForWifi
        | DownloadStatus::Downloading(_) => {
            let cancel_id = book_id.clone();
            actions = actions.child(small_action_btn(
                &format!("dl-cancel-{book_id}"),
                crate::t!("download.cancel"),
                &hobel_icons::X,
                false,
                k,
                move |s, tx| s.remove_download(&cancel_id, tx),
            ));
        }
        DownloadStatus::Unavailable | DownloadStatus::NotDownloaded => {}
    }

    col()
        .key(format!("dl-row-{book_id}"))
        .w_full()
        .py(4.0)
        .gap(6.0)
        .child(
            text(entry.title)
                .font(k.ty.body_medium)
                .color(k.c.text_base)
                .wrap()
                .max_lines(2),
        )
        .child(
            text(detail)
                .font(k.ty.small)
                .font_features([(*b"tnum", 1)])
                .color(k.c.text_muted)
                .wrap(),
        )
        .child(actions)
}
