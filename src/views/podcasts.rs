use hobel::{Align, Autofill, Cursor, El, col, icon, row, text};
use hobel_kit::{Checkbox, Chip, ChipVariant, EmptyState, Kit};

use super::book_row::audible_book_row;
use super::onboarding_parts::{busy_status, error_banner, form_field, primary_cta};
use super::{action, margins, viewport};
use crate::State;
use crate::api::{PodcastEpisode, PodcastShow};
use crate::model::fmt_duration_short;
use crate::theme::{
    Leading, Reflow, body, book_accent, cover_art, hairline, heading, numbers, surface, ts,
};

pub fn render(s: &State, k: &Kit, width: f32, bottom_pad: f32, _match_cover: bool) -> El {
    let pad = margins(width);
    let podcast_sources = s.podcast_sources();
    let shows = s.podcast_shows_all();
    let recent = s.podcast_recent_episodes(20);
    let can_manage = s.can_manage_any_podcast();

    let mut content = col()
        .key("library-podcasts")
        .w_full()
        .px(pad)
        .pt(10.0)
        .pb(bottom_pad)
        .gap(16.0);

    let mut strip = row()
        .key("podcasts-action-strip")
        .w_full()
        .center_y()
        .gap(8.0)
        .flex_wrap()
        .child(
            text(crate::tp!("count.podcasts", shows.len()))
                .font(ts(15.0, 700.0).leading(20.0))
                .font_features([(*b"tnum", 1)])
                .color(k.c.text_base)
                .grow(1.0),
        );

    if can_manage {
        strip = strip.child(action(
            "podcast-open-subscribe",
            if s.podcasts.subscribe.open {
                crate::t!("app.close")
            } else {
                crate::t!("podcast.subscribe_btn")
            },
            Some(if s.podcasts.subscribe.open {
                &hobel_icons::X
            } else {
                &hobel_icons::PLUS
            }),
            !s.podcasts.subscribe.open,
            k,
            |s, _| s.toggle_subscribe_panel(),
        ));
    }
    if !podcast_sources.is_empty() {
        strip = strip.child(action(
            "podcast-refresh-all",
            crate::t!("app.refresh"),
            Some(&hobel_icons::REFRESH_CW),
            false,
            k,
            State::refresh_library,
        ));
    }
    content = content.child(strip);

    if !podcast_sources.is_empty() && !can_manage {
        content = content.child(
            surface(k)
                .padding(14.0)
                .child(body(crate::t!("podcast.admin_required_hint"), k)),
        );
    }

    if s.podcasts.subscribe.open && can_manage {
        content = content.child(render_subscribe_panel(s, k, width < 640.0));
    }

    if podcast_sources.is_empty() && shows.is_empty() {
        let mut empty = EmptyState::new(crate::t!("podcast.no_sources_title"))
            .icon(&hobel_icons::PODCAST)
            .description(crate::t!("podcast.no_sources_desc"));
        empty = empty.action(crate::t!("settings.add_server"), |s: &mut State| {
            s.open_add_server_wizard(true);
        });
        content = content.child(empty.build(k));
    } else if shows.is_empty() {
        content = content.child(
            EmptyState::new(crate::t!("podcast.empty_title"))
                .icon(&hobel_icons::PODCAST)
                .description(crate::t!("podcast.empty_desc"))
                .build(k),
        );
    } else {
        let multi_source = podcast_sources.len() > 1;
        let mut list = col().key("podcast-shows-list").w_full().gap(10.0);
        for (source_id, source_name, show) in shows {
            list = list.child(show_row(s, source_id, source_name, show, multi_source, k));
        }
        content = content.child(list);

        if !recent.is_empty() {
            let mut episodes_col = col()
                .key("podcast-recent-episodes")
                .w_full()
                .gap(8.0)
                .pt(8.0)
                .child(heading(crate::t!("podcast.recent_episodes"), 19.0, k));
            for (i, idx) in recent.into_iter().enumerate() {
                if let Some(book) = s.books.get(idx) {
                    episodes_col = episodes_col.child(audible_book_row(s, book, k, false, false));
                    if i < 19 {
                        episodes_col = episodes_col.child(hairline(k));
                    }
                }
            }
            content = content.child(episodes_col);
        }
    }

    viewport("podcasts-viewport", content)
}

pub fn render_show(
    s: &State,
    source_id: &str,
    show_id: &str,
    k: &Kit,
    width: f32,
    top_inset: f32,
    bottom_pad: f32,
) -> El {
    let Some(show) = s.podcast_show(source_id, show_id) else {
        return EmptyState::new(crate::t!("podcast.show_not_found")).build(k);
    };
    let pad = margins(width);
    let compact = width < 640.0;
    let source_name = s
        .server_sources
        .iter()
        .find(|src| src.id == source_id)
        .map_or("", |src| src.name.as_str());
    let cover_key = format!("{source_id}:{show_id}");
    let placeholder = show.placeholder_book(source_id, source_name);
    let pixels = s.cover(&cover_key);
    let (grad_top, grad_bottom) = book_accent(&placeholder, pixels, k);
    let cover_size = if compact { 180.0 } else { 220.0 };
    let cover = cover_art(&placeholder, pixels, cover_size, k);

    let mut meta = vec![crate::tp!(
        "count.episodes",
        show.episodes.len().max(show.num_episodes)
    )];
    if !show.language.is_empty() {
        meta.push(show.language.clone());
    }
    let meta_line = meta.join(" · ");

    let sid = source_id.to_owned();
    let pid = show_id.to_owned();
    let sid_check = source_id.to_owned();
    let pid_check = show_id.to_owned();
    let mut actions = row().w_full().gap(8.0).flex_wrap().child(action(
        "podcast-refresh-show",
        crate::t!("app.refresh"),
        Some(&hobel_icons::REFRESH_CW),
        false,
        k,
        move |s, tx| s.refresh_podcast_show(&sid, &pid, tx),
    ));
    if s.can_manage_podcasts(source_id) && show.feed_url.is_some() {
        actions = actions.child(action(
            "podcast-check-new",
            crate::t!("podcast.check_new_episodes"),
            Some(&hobel_icons::CLOUD_DOWNLOAD),
            true,
            k,
            move |s, tx| s.check_new_podcast_episodes(&sid_check, &pid_check, tx),
        ));
    }

    let hero_top_pad = top_inset + if compact { 64.0 } else { 72.0 };
    let hero = if compact {
        let mut info = col().w_full().items_center().gap(6.0);
        info = info.child(
            heading(show.title.clone(), 24.0, k)
                .w_full()
                .align(Align::Center),
        );
        if !show.author.is_empty() {
            info = info.child(
                text(show.author.clone())
                    .font(ts(15.0, 500.0).leading(20.0))
                    .color(k.c.text_muted)
                    .w_full()
                    .align(Align::Center)
                    .wrap(),
            );
        }
        info = info.child(
            text(meta_line)
                .font(ts(13.5, 450.0).leading(18.0))
                .color(k.c.text_muted)
                .w_full()
                .align(Align::Center),
        );
        col()
            .w_full()
            .pt(hero_top_pad)
            .pb(20.0)
            .px(pad)
            .gap(16.0)
            .items_center()
            .gradient(grad_top, grad_bottom)
            .child(cover)
            .child(info)
            .child(actions)
    } else {
        let mut info = col().grow(1.0).min_w(0.0).gap(8.0);
        info = info.child(heading(show.title.clone(), 32.0, k));
        if !show.author.is_empty() {
            info = info.child(
                text(show.author.clone())
                    .font(ts(16.0, 500.0).leading(21.0))
                    .color(k.c.text_muted),
            );
        }
        info = info
            .child(
                text(meta_line)
                    .font(ts(14.0, 450.0).leading(19.0))
                    .color(k.c.text_muted),
            )
            .child(col().w_full().pt(6.0).child(actions));
        col()
            .w_full()
            .pt(hero_top_pad)
            .pb(28.0)
            .px(pad)
            .gradient(grad_top, grad_bottom)
            .child(
                row()
                    .w_full()
                    .max_w(960.0)
                    .items_center()
                    .gap(28.0)
                    .child(cover)
                    .child(info),
            )
    };

    let mut body_col = col().w_full().px(pad).pt(12.0).pb(bottom_pad).gap(20.0);

    if let Some(downloads) = s.podcasts.server_downloads.get(&cover_key)
        && !downloads.is_empty()
    {
        body_col = body_col.child(
            surface(k)
                .padding(14.0)
                .gap(4.0)
                .child(heading(crate::t!("podcast.server_downloads"), 15.0, k))
                .child(body(
                    crate::tp!("podcast.server_downloads_count", downloads.len()),
                    k,
                )),
        );
    }

    if !show.description.is_empty() {
        body_col = body_col.child(
            col()
                .w_full()
                .max_w(780.0)
                .gap(6.0)
                .child(heading(crate::t!("book.description"), 19.0, k))
                .child(body(&show.description, k)),
        );
    }

    let mut episodes_section = col()
        .key("podcast-show-episodes")
        .w_full()
        .max_w(960.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(heading(crate::t!("podcast.episodes"), 20.0, k))
                .child(numbers(
                    show.episodes.len().to_string(),
                    k.c.text_muted,
                    13.0,
                )),
        );

    if s.podcasts.loading_show.as_deref() == Some(&cover_key) && show.episodes.is_empty() {
        episodes_section = episodes_section.child(body(crate::t!("podcast.loading_episodes"), k));
    } else if show.episodes.is_empty() {
        episodes_section = episodes_section.child(body(crate::t!("podcast.no_episodes"), k));
    } else {
        for (i, episode) in show.episodes.iter().enumerate() {
            let book_id = format!("{source_id}:{show_id}:{}", episode.id);
            if episode.has_audio()
                && let Some(book) = s.book(&book_id)
            {
                episodes_section =
                    episodes_section.child(audible_book_row(s, book, k, false, false));
            } else {
                episodes_section = episodes_section.child(unplayable_episode_row(episode, k));
            }
            if i + 1 < show.episodes.len() {
                episodes_section = episodes_section.child(hairline(k));
            }
        }
    }

    body_col = body_col.child(episodes_section);

    viewport(
        "podcast-show-detail",
        col().w_full().child(hero).child(body_col),
    )
}

pub(super) fn render_subscribe_panel(s: &State, k: &Kit, compact: bool) -> El {
    let sub = &s.podcasts.subscribe;
    let busy = sub.busy;
    let sources = s.podcast_sources();
    let max_w = if compact { 440.0 } else { 540.0 };

    let mut panel = surface(k)
        .key("podcast-subscribe-panel")
        .w_full()
        .max_w(max_w)
        .padding(18.0)
        .gap(12.0)
        .child(heading(crate::t!("podcast.subscribe_title"), 19.0, k))
        .child(body(crate::t!("podcast.subscribe_desc"), k));

    if sources.len() > 1 {
        panel = panel.child(
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .children(sources.into_iter().map(|src| {
                    let active = sub.source_id.as_deref() == Some(src.id.as_str());
                    let sid = src.id.clone();
                    Chip::new(src.name.clone())
                        .variant(ChipVariant::Filter)
                        .selected(active)
                        .on_press(move |s: &mut State| s.select_subscribe_source(sid.clone()))
                        .build(k)
                        .key(format!("podcast-sub-src-{}", src.id))
                        .min_h(44.0)
                })),
        );
    }

    panel = panel
        .child(form_field(
            &sub.feed_url,
            crate::t!("podcast.feed_url_label"),
            "https://example.com/feed.xml",
            "podcast-feed-url",
            Some(Autofill::Url),
            busy,
            k,
            |s| &mut s.podcasts.subscribe.feed_url,
            Some(State::fetch_podcast_feed),
        ))
        .child(action(
            "podcast-fetch-feed",
            crate::t!("podcast.fetch_feed"),
            Some(&hobel_icons::PODCAST),
            true,
            k,
            State::fetch_podcast_feed,
        ))
        .child(hairline(k))
        .child(form_field(
            &sub.search_query,
            crate::t!("podcast.directory_label"),
            crate::t!("podcast.directory_placeholder"),
            "podcast-dir-query",
            None,
            busy,
            k,
            |s| &mut s.podcasts.subscribe.search_query,
            Some(State::search_podcast_directory),
        ))
        .child(action(
            "podcast-dir-search",
            crate::t!("podcast.search_directory"),
            Some(&hobel_icons::SEARCH),
            false,
            k,
            State::search_podcast_directory,
        ));

    if !sub.search_results.is_empty() {
        let mut hits = col().w_full().gap(6.0);
        for (i, hit) in sub.search_results.iter().take(6).enumerate() {
            hits = hits.child(
                k.focus_ring(
                    k.interactive(
                        row()
                            .key(format!("podcast-dir-hit-{i}"))
                            .w_full()
                            .min_h(44.0)
                            .px(12.0)
                            .py(8.0)
                            .gap(8.0)
                            .center_y()
                            .radius(10.0)
                            .fill(k.c.layer_02)
                            .role("button")
                            .label(hit.title.clone())
                            .cursor(Cursor::Pointer)
                            .child(
                                col()
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .gap(2.0)
                                    .a11y_hidden()
                                    .child(
                                        text(hit.title.clone())
                                            .font(ts(14.0, 650.0).leading(18.0))
                                            .color(k.c.text_base)
                                            .reflow(),
                                    )
                                    .child(
                                        text(hit.artist_name.clone())
                                            .font(ts(12.0, 450.0).leading(16.0))
                                            .color(k.c.text_muted)
                                            .reflow(),
                                    ),
                            )
                            .on_press_tx(move |s: &mut State, tx| {
                                s.pick_podcast_search_result(i, tx);
                            }),
                    ),
                    2.0,
                    -2.0,
                ),
            );
        }
        panel = panel.child(hits);
    }

    if let Some(err) = &sub.error {
        panel = panel.child(error_banner(err, k));
    }
    if busy {
        panel = panel.child(busy_status(sub.status_msg.as_deref(), k));
    }

    if let Some(preview) = &sub.preview {
        let mut preview_col = col()
            .key("podcast-feed-preview")
            .w_full()
            .gap(10.0)
            .pt(6.0)
            .child(hairline(k))
            .child(heading(preview.title.clone(), 17.0, k));
        if !preview.author.is_empty() {
            preview_col = preview_col.child(body(&preview.author, k));
        }
        if !preview.description.is_empty() {
            preview_col = preview_col.child(body(&preview.description, k).max_lines(3));
        }
        preview_col = preview_col.child(
            Checkbox::new(sub.auto_download)
                .label(crate::t!("podcast.auto_download_episodes"))
                .disabled(busy)
                .on_toggle(State::toggle_subscribe_auto_download)
                .build(k)
                .key("podcast-auto-download")
                .min_h(44.0),
        );
        if !preview.episodes.is_empty() {
            preview_col = preview_col.child(
                text(crate::tp!("count.episodes", preview.episodes.len()))
                    .font(ts(13.0, 600.0).leading(17.0))
                    .color(k.c.text_muted),
            );
            let mut ep_list = col().w_full().gap(4.0);
            for (i, ep) in preview.episodes.iter().take(10).enumerate() {
                let checked = sub.selected_episodes.get(i).copied().unwrap_or(false);
                let mut item = Checkbox::new(checked)
                    .label(ep.title.clone())
                    .disabled(busy)
                    .on_toggle(move |s: &mut State| s.toggle_subscribe_episode(i));
                if let Some(dur) = ep.duration {
                    item = item.description(fmt_duration_short(dur));
                }
                ep_list =
                    ep_list.child(item.build(k).key(format!("podcast-sub-ep-{i}")).min_h(44.0));
            }
            preview_col = preview_col.child(ep_list);
        }
        preview_col = preview_col.child(primary_cta(
            "podcast-confirm-subscribe",
            if busy {
                crate::t!("podcast.subscribing")
            } else {
                crate::t!("podcast.subscribe_confirm")
            },
            busy,
            k,
            State::confirm_subscribe_podcast,
        ));
        panel = panel.child(preview_col);
    }

    panel
}

fn show_row(
    s: &State,
    source_id: &str,
    source_name: &str,
    show: &PodcastShow,
    multi_source: bool,
    k: &Kit,
) -> El {
    let cover_key = format!("{source_id}:{}", show.id);
    let placeholder = show.placeholder_book(source_id, source_name);
    let ep_count = crate::tp!("count.episodes", show.episodes.len().max(show.num_episodes));
    let mut sub = if show.author.is_empty() {
        ep_count
    } else {
        format!("{} · {ep_count}", show.author)
    };
    if multi_source && !source_name.is_empty() {
        sub = format!("{sub} · {source_name}");
    }
    let sid = source_id.to_owned();
    let pid = show.id.clone();

    k.focus_ring(
        k.interactive(
            row()
                .key(format!("podcast-show-{source_id}-{}", show.id))
                .w_full()
                .min_h(76.0)
                .px(12.0)
                .py(10.0)
                .gap(12.0)
                .center_y()
                .radius(14.0)
                .continuous_corners()
                .fill(k.c.layer_01)
                .border(1.0, k.c.border_muted)
                .role("button")
                .label(show.title.clone())
                .description(sub.clone())
                .cursor(Cursor::Pointer)
                .child(cover_art(&placeholder, s.cover(&cover_key), 58.0, k))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(3.0)
                        .a11y_hidden()
                        .child(
                            text(show.title.clone())
                                .font(ts(15.5, 650.0).leading(20.0))
                                .color(k.c.text_base)
                                .wrap()
                                .max_lines(2),
                        )
                        .child(
                            text(sub)
                                .font(ts(13.0, 450.0).leading(17.0))
                                .color(k.c.text_muted)
                                .reflow(),
                        ),
                )
                .child(
                    icon(&hobel_icons::CHEVRON_RIGHT, 18.0)
                        .color(k.c.icon_muted)
                        .a11y_hidden(),
                )
                .on_press_tx(move |s: &mut State, tx| {
                    s.open_podcast_show(sid.clone(), pid.clone(), tx);
                }),
        ),
        2.0,
        -2.0,
    )
}

fn unplayable_episode_row(episode: &PodcastEpisode, k: &Kit) -> El {
    let mut meta = vec![crate::t!("podcast.not_on_server").to_owned()];
    if episode.duration > 0.0 {
        meta.push(fmt_duration_short(episode.duration));
    }
    if !episode.pub_date.is_empty() {
        meta.push(episode.pub_date.clone());
    }
    row()
        .key(format!("podcast-ep-unavail-{}", episode.id))
        .w_full()
        .min_h(64.0)
        .py(8.0)
        .gap(12.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(
                    text(episode.title.clone())
                        .font(ts(15.0, 600.0).leading(19.5))
                        .color(k.c.text_muted)
                        .wrap()
                        .max_lines(2),
                )
                .child(
                    text(meta.join(" · "))
                        .font(ts(12.5, 450.0).leading(16.5))
                        .color(k.c.text_muted)
                        .reflow(),
                ),
        )
}
