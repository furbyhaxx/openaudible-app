use hobel::{Autofill, Cursor, El, col, icon, row, text};
use hobel_kit::{Checkbox, Kit, RadioGroup, RadioItem};

use super::onboarding_parts::{
    back_bar, busy_status, choice_card, configured_pills, error_banner, form_field, hero_header,
    primary_cta, secondary_btn, secondary_btn_tx, step_header,
};
use super::viewport;
use crate::State;
use crate::local::GroupingMode;
use crate::sources::{SourceKind, grouping_hint, grouping_key, grouping_label};
use crate::state::OnboardingStep;
use crate::theme::{Leading, Reflow, body, eyebrow, heading, ts};

pub fn render(s: &State, k: &Kit, compact: bool) -> El {
    let content = match s.onboarding.step {
        OnboardingStep::Welcome => render_welcome(s, k, compact),
        OnboardingStep::AddLocal => render_add_local(s, k, compact),
        OnboardingStep::AddServer => render_add_server(s, k, compact),
        OnboardingStep::Libraries => render_libraries(s, k, compact),
        OnboardingStep::SubscribePodcast => render_subscribe_podcast(s, k, compact),
        OnboardingStep::Ready => render_ready(s, k, compact),
    };

    viewport(
        "onboarding",
        col()
            .w_full()
            .items_center()
            .px(if compact { 20.0 } else { 40.0 })
            .pt(if compact { 14.0 } else { 48.0 })
            .pb(44.0)
            .child(content),
    )
}

fn render_welcome(s: &State, k: &Kit, compact: bool) -> El {
    let sources = s.configured_sources();
    let web = cfg!(target_arch = "wasm32");

    let mut form = col()
        .w_full()
        .max_w(440.0)
        .gap(if compact { 14.0 } else { 18.0 });

    if s.onboarding.return_to_app {
        form = form.child(back_bar(crate::t!("onboarding.back_to_library"), k, |s| {
            s.close_onboarding()
        }));
    }

    form = form
        .child(hero_header(
            crate::t!("app.name"),
            if web {
                crate::t!("onboarding.web_subtitle")
            } else {
                crate::t!("onboarding.welcome_subtitle")
            },
            k,
            compact,
        ))
        .child(
            col()
                .w_full()
                .gap(10.0)
                .children((!web).then(|| {
                    choice_card(
                        "onboard-local",
                        crate::t!("onboarding.local_title"),
                        crate::t!("onboarding.local_desc"),
                        &hobel_icons::FOLDER,
                        false,
                        k,
                        |s| s.open_add_local_wizard(s.onboarding.return_to_app),
                    )
                }))
                .child(choice_card(
                    "onboard-server",
                    crate::t!("onboarding.server_title"),
                    crate::t!("onboarding.server_desc"),
                    &hobel_icons::SERVER,
                    false,
                    k,
                    |s| s.open_add_server_wizard(s.onboarding.return_to_app),
                ))
                .child(choice_card(
                    "use-demo",
                    crate::t!("onboarding.demo_title"),
                    crate::t!("onboarding.demo_desc"),
                    &hobel_icons::BOOK_HEADPHONES,
                    false,
                    k,
                    State::use_demo,
                )),
        );
    if !s.credential_errors.is_empty() {
        form = form.child(
            error_banner(&crate::t!("settings.credential_failure"), k)
                .key("credential-failure-warning"),
        );
    }

    if !sources.is_empty() {
        form = form.child(configured_pills(&sources, k)).child(primary_cta(
            "start-listening",
            crate::t!("onboarding.start_listening"),
            false,
            k,
            |s, _| s.close_onboarding(),
        ));
    }

    form
}

fn render_add_local(s: &State, k: &Kit, compact: bool) -> El {
    let busy = s.onboarding.busy;
    let grouping = s.onboarding.local_grouping;
    let blue = k.c.border_active;

    let browse_btn = k.focus_ring(
        k.interactive(
            row()
                .key("browse-local-folder")
                .w_full()
                .min_h(48.0)
                .px(16.0)
                .gap(10.0)
                .center()
                .radius(14.0)
                .continuous_corners()
                .fill(k.c.layer_02)
                .border(1.25, k.c.border_strong)
                .role("button")
                .label(crate::t!("onboarding.browse_folder"))
                .disabled(busy)
                .cursor(if busy {
                    Cursor::Default
                } else {
                    Cursor::Pointer
                })
                .child(
                    icon(&hobel_icons::FOLDER_OPEN, 18.0)
                        .color(k.c.text_accent)
                        .a11y_hidden(),
                )
                .child(
                    text(crate::t!("onboarding.browse_folder_ellipsis"))
                        .font(ts(15.0, 600.0).leading(20.0))
                        .color(k.c.text_base)
                        .a11y_hidden(),
                )
                .on_press_tx(State::browse_local_folder),
        ),
        2.0,
        -2.0,
    );

    let modes = [
        GroupingMode::Auto,
        GroupingMode::PerFile,
        GroupingMode::PerDirectory,
    ];
    let grouping_row = row()
        .w_full()
        .gap(8.0)
        .children(modes.into_iter().map(|mode| {
            let active = grouping == mode;
            let key_suffix = grouping_key(mode);
            let label = grouping_label(mode);
            k.focus_ring(
                k.interactive(
                    row()
                        .key(format!("grouping-{key_suffix}"))
                        .grow(1.0)
                        .min_h(44.0)
                        .px(10.0)
                        .center()
                        .radius(12.0)
                        .continuous_corners()
                        .fill(if active {
                            blue.alpha(if k.dark { 0.22 } else { 0.14 })
                        } else {
                            k.c.layer_02
                        })
                        .border(1.25, if active { blue } else { k.c.border_muted })
                        .role("button")
                        .label(crate::tf!("grouping.label_a11y", "label" => label))
                        .checked(active)
                        .cursor(Cursor::Pointer)
                        .child(
                            text(label)
                                .font(ts(13.5, 600.0).leading(18.0))
                                .color(k.c.text_base)
                                .reflow()
                                .a11y_hidden(),
                        )
                        .on_press(move |s: &mut State| s.set_local_grouping(mode)),
                ),
                2.0,
                -2.0,
            )
        }));

    col()
        .w_full()
        .max_w(440.0)
        .gap(if compact { 12.0 } else { 14.0 })
        .child(back_bar(crate::t!("app.back"), k, State::onboarding_back))
        .child(step_header(
            &hobel_icons::FOLDER,
            crate::t!("onboarding.add_local_title"),
            crate::t!("onboarding.add_local_subtitle"),
            k,
            compact,
        ))
        .child(browse_btn)
        .child(form_field(
            &s.onboarding.local_path,
            crate::t!("onboarding.folder_path"),
            crate::t!("onboarding.folder_path_placeholder"),
            "local-folder-path",
            None,
            busy,
            k,
            |s| &mut s.onboarding.local_path,
            Some(State::submit_local_source),
        ))
        .child(form_field(
            &s.onboarding.local_name,
            crate::t!("onboarding.library_name"),
            crate::t!("onboarding.library_name_placeholder"),
            "local-folder-name",
            None,
            busy,
            k,
            |s| &mut s.onboarding.local_name,
            Some(State::submit_local_source),
        ))
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(
                    text(crate::t!("onboarding.layout_grouping"))
                        .font(ts(13.0, 500.0).leading(17.0))
                        .color(k.c.text_muted),
                )
                .child(grouping_row)
                .child(
                    text(grouping_hint(grouping))
                        .font(ts(12.5, 400.0).leading(17.0))
                        .color(k.c.text_muted)
                        .wrap(),
                ),
        )
        .child(
            col()
                .w_full()
                .pt(4.0)
                .gap(8.0)
                .child(primary_cta(
                    "scan-add-local",
                    if busy {
                        crate::t!("onboarding.scanning")
                    } else {
                        crate::t!("onboarding.scan_add_folder")
                    },
                    busy,
                    k,
                    State::submit_local_source,
                ))
                .children(s.onboarding.error.as_ref().map(|err| error_banner(err, k)))
                .children(busy.then(|| busy_status(s.onboarding.status_msg.as_deref(), k))),
        )
}

fn render_add_server(s: &State, k: &Kit, compact: bool) -> El {
    let reconnecting = s.onboarding.reconnect.is_some();
    let key = s.onboarding.use_key;
    let busy = s.onboarding.busy;
    let locked = busy || reconnecting;
    let waiting_oidc = s.onboarding.oidc_pending();
    let gap = if compact { 8.0 } else { 12.0 };
    let (title, subtitle) = if reconnecting {
        (
            crate::t!("onboarding.reconnect_title"),
            crate::t!("onboarding.reconnect_subtitle"),
        )
    } else {
        (
            crate::t!("onboarding.connect_server"),
            crate::t!("onboarding.connect_server_subtitle"),
        )
    };
    let trimmed_url = s.onboarding.server_url.text.trim();
    let normalized_url = crate::api::Client::new(trimmed_url)
        .ok()
        .map(|client| client.base().as_str().trim_end_matches('/').to_owned());
    let status = s
        .onboarding
        .server_status
        .as_ref()
        .filter(|st| normalized_url.as_deref() == Some(st.server.as_str()));
    let supports_local = status.is_none_or(|st| st.supports_local());
    let supports_oidc = status.is_some_and(|st| st.supports_oidc());
    let oidc_label = status
        .and_then(|st| st.oidc_button_label().map(str::to_owned))
        .unwrap_or_else(|| crate::t!("onboarding.sign_in_oidc").to_owned());
    let show_password_form = key || supports_local;

    let mut fields = col()
        .w_full()
        .gap(if compact { 8.0 } else { 10.0 })
        .child(form_field(
            &s.onboarding.server_name,
            crate::t!("onboarding.server_name"),
            "Home ABS",
            "server-name",
            None,
            locked,
            k,
            |s| &mut s.onboarding.server_name,
            None,
        ))
        .child(form_field(
            &s.onboarding.server_url,
            crate::t!("onboarding.server_url"),
            "https://audiobooks.example.com",
            "server-url",
            Some(Autofill::Url),
            locked,
            k,
            |s| &mut s.onboarding.server_url,
            None,
        ));

    if key {
        fields = fields.child(form_field(
            &s.onboarding.api_key,
            crate::t!("onboarding.api_key"),
            crate::t!("onboarding.api_key"),
            "api-key",
            None,
            busy,
            k,
            |s| &mut s.onboarding.api_key,
            Some(State::submit_server_source),
        ));
    } else if supports_local {
        fields = fields
            .child(form_field(
                &s.onboarding.username,
                crate::t!("onboarding.username"),
                crate::t!("onboarding.username"),
                "username",
                Some(Autofill::Username),
                locked,
                k,
                |s| &mut s.onboarding.username,
                None,
            ))
            .child(form_field(
                &s.onboarding.password,
                crate::t!("onboarding.password"),
                crate::t!("onboarding.password"),
                "password",
                Some(Autofill::CurrentPassword),
                busy,
                k,
                |s| &mut s.onboarding.password,
                Some(State::submit_server_source),
            ));
    } else {
        fields = fields.child(body(crate::t!("onboarding.local_disabled"), k));
    }

    let mut actions = col().w_full().pt(4.0).gap(8.0);
    if waiting_oidc {
        actions = actions
            .child(busy_status(s.onboarding.status_msg.as_deref(), k))
            .child(secondary_btn(
                "oidc-cancel",
                crate::t!("onboarding.oidc_cancel"),
                &hobel_icons::X,
                k,
                State::cancel_oidc_sign_in,
            ));
    } else {
        if supports_oidc && !supports_local && !key {
            actions = actions.child(primary_cta(
                "sign-in-oidc",
                &oidc_label,
                busy,
                k,
                State::start_oidc_sign_in,
            ));
        } else if show_password_form {
            actions = actions.child(primary_cta(
                "sign-in",
                if busy {
                    crate::t!("onboarding.connecting")
                } else {
                    crate::t!("onboarding.test_connect")
                },
                busy,
                k,
                State::submit_server_source,
            ));
        }
        if let Some(error) = &s.onboarding.error {
            actions = actions.child(error_banner(error, k));
        }
        if !busy {
            if supports_oidc && (supports_local || key) {
                actions = actions.child(secondary_btn_tx(
                    "sign-in-oidc",
                    &oidc_label,
                    &hobel_icons::LOG_IN,
                    k,
                    State::start_oidc_sign_in,
                ));
            } else if status.is_none() && normalized_url.is_some() && !s.onboarding.status_checking
            {
                actions = actions.child(secondary_btn(
                    "check-server-methods",
                    crate::t!("onboarding.check_methods"),
                    &hobel_icons::REFRESH_CW,
                    k,
                    State::check_server_methods,
                ));
            }
            actions = actions.child(secondary_btn(
                "login-method",
                if key {
                    crate::t!("onboarding.use_password")
                } else {
                    crate::t!("onboarding.use_key")
                },
                &hobel_icons::USER,
                k,
                State::switch_login_method,
            ));
        }
        if busy {
            actions = actions.child(busy_status(s.onboarding.status_msg.as_deref(), k));
        } else if s.onboarding.status_checking {
            actions = actions.child(busy_status(
                Some(crate::t!("onboarding.checking_methods")),
                k,
            ));
        }
    }

    col()
        .w_full()
        .max_w(400.0)
        .gap(gap)
        .child(back_bar(crate::t!("app.back"), k, State::onboarding_back))
        .child(
            col()
                .w_full()
                .gap(2.0)
                .child(heading(title, if compact { 22.0 } else { 26.0 }, k))
                .child(body(subtitle, k)),
        )
        .child(fields)
        .child(actions)
}

fn render_libraries(s: &State, k: &Kit, compact: bool) -> El {
    let busy = s.onboarding.busy;
    let mut view = col()
        .w_full()
        .max_w(400.0)
        .gap(if compact { 8.0 } else { 12.0 })
        .child(back_bar(crate::t!("app.back"), k, State::onboarding_back));
    let Some(choice) = s.onboarding.libraries.as_ref() else {
        return view
            .children(s.onboarding.error.as_ref().map(|err| error_banner(err, k)))
            .children(busy.then(|| busy_status(s.onboarding.status_msg.as_deref(), k)));
    };

    let multiple = choice.multiple();
    let (title, subtitle) = if multiple {
        (
            crate::t!("onboarding.libraries_title"),
            crate::t!("onboarding.libraries_subtitle"),
        )
    } else {
        (
            crate::t!("onboarding.library_title"),
            crate::t!("onboarding.library_subtitle"),
        )
    };
    view = view.child(
        col()
            .w_full()
            .gap(2.0)
            .child(heading(title, if compact { 22.0 } else { 26.0 }, k))
            .child(body(subtitle, k)),
    );
    if let Some(name) = &choice.missing {
        view = view.child(error_banner(
            &crate::tf!("onboarding.library_missing", "name" => name),
            k,
        ));
    }

    let offered: Vec<_> = choice
        .libraries
        .iter()
        .enumerate()
        .map(|(index, library)| {
            let taken = choice.taken[index];
            let selected = choice.selected[index];
            let note = if taken {
                Some(
                    if library.media_type == "book" || library.media_type == "podcast" {
                        crate::t!("onboarding.library_taken").to_owned()
                    } else {
                        crate::t!("onboarding.unsupported_library").to_owned()
                    },
                )
            } else if library.media_type == "podcast" {
                Some(crate::t!("onboarding.podcast_library_desc").to_owned())
            } else {
                None
            };
            (
                index,
                library.id.as_str(),
                library.name.as_str(),
                library.media_type.as_str(),
                taken,
                selected,
                note,
            )
        })
        .collect();
    let has_books = offered.iter().any(|item| item.3 == "book");
    let has_podcasts = offered.iter().any(|item| item.3 == "podcast");
    let list = if multiple {
        let mut list = col().w_full().gap(6.0);
        if has_books {
            if has_podcasts {
                list = list.child(eyebrow(crate::t!("onboarding.audiobook_libraries"), k));
            }
            for &(index, id, name, media_type, taken, selected, ref note) in &offered {
                if media_type != "book" {
                    continue;
                }
                let mut item = Checkbox::new(selected)
                    .label(name)
                    .disabled(taken || busy)
                    .on_toggle(move |s: &mut State| s.toggle_library(index));
                if let Some(note) = note {
                    item = item.description(note);
                }
                list = list.child(item.build(k).key(format!("library-{id}")).min_h(44.0));
            }
        }
        if has_podcasts {
            list = list.child(
                col()
                    .w_full()
                    .pt(if has_books { 8.0 } else { 0.0 })
                    .child(eyebrow(crate::t!("onboarding.podcast_libraries"), k)),
            );
            for &(index, id, name, media_type, taken, selected, ref note) in &offered {
                if media_type != "podcast" {
                    continue;
                }
                let mut item = Checkbox::new(selected)
                    .label(name)
                    .disabled(taken || busy)
                    .on_toggle(move |s: &mut State| s.toggle_library(index));
                if let Some(note) = note {
                    item = item.description(note);
                }
                list = list.child(item.build(k).key(format!("library-{id}")).min_h(44.0));
            }
        }
        for &(index, id, name, media_type, taken, selected, ref note) in &offered {
            if media_type == "book" || media_type == "podcast" {
                continue;
            }
            let mut item = Checkbox::new(selected)
                .label(name)
                .disabled(taken || busy)
                .on_toggle(move |s: &mut State| s.toggle_library(index));
            if let Some(note) = note {
                item = item.description(note);
            }
            list = list.child(item.build(k).key(format!("library-{id}")).min_h(44.0));
        }
        list
    } else {
        let mut group = RadioGroup::new().label(title).disabled(busy);
        for &(index, _, name, _, taken, selected, ref note) in &offered {
            let mut item = RadioItem::new(name, selected)
                .disabled(taken)
                .on_select(move |s: &mut State| s.toggle_library(index));
            if let Some(note) = note {
                item = item.description(note);
            }
            group = group.item(item);
        }
        col().w_full().child(group.build(k))
    };
    let any_selected = choice.selected.iter().any(|on| *on);

    view.child(list).child(
        col()
            .w_full()
            .pt(4.0)
            .gap(8.0)
            .child(primary_cta(
                "library-confirm",
                if busy {
                    crate::t!("onboarding.connecting")
                } else if multiple {
                    crate::t!("onboarding.library_add_selected")
                } else {
                    crate::t!("onboarding.library_use")
                },
                busy || !any_selected,
                k,
                State::confirm_libraries,
            ))
            .children(s.onboarding.error.as_ref().map(|err| error_banner(err, k)))
            .children(busy.then(|| busy_status(s.onboarding.status_msg.as_deref(), k))),
    )
}

fn render_ready(s: &State, k: &Kit, compact: bool) -> El {
    let sources = s.configured_sources();
    let episode_count = s.books.iter().filter(|b| b.is_episode()).count();
    let book_count = s.books.len().saturating_sub(episode_count);
    let books_str = if episode_count > 0 && book_count == 0 {
        crate::tp!("count.episodes", episode_count)
    } else {
        crate::tp!("count.audiobooks", book_count.max(s.books.len()))
    };
    let sources_str = crate::tp!("count.sources", sources.len());
    let subtitle = crate::tf!(
        "onboarding.ready_subtitle",
        "books" => books_str,
        "sources" => sources_str,
    );

    let mut cards = col().w_full().gap(8.0);
    for src in &sources {
        let icon_sym = match src.kind {
            SourceKind::Local => &hobel_icons::FOLDER,
            SourceKind::Server if src.media_type == "podcast" => &hobel_icons::PODCAST,
            SourceKind::Server => &hobel_icons::SERVER,
            SourceKind::Demo => &hobel_icons::BOOK_HEADPHONES,
        };
        cards = cards.child(
            row()
                .key(format!("ready-src-{}", src.id))
                .w_full()
                .px(14.0)
                .py(12.0)
                .gap(12.0)
                .center_y()
                .radius(14.0)
                .continuous_corners()
                .fill(k.c.layer_01)
                .border(1.0, k.c.border_muted)
                .child(
                    row()
                        .size(36.0, 36.0)
                        .center()
                        .radius(10.0)
                        .fill(k.c.bg_accent.alpha(0.16))
                        .a11y_hidden()
                        .child(icon(icon_sym, 18.0).color(k.c.text_accent)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(src.name.clone())
                                .font(ts(15.0, 650.0).leading(19.0))
                                .color(k.c.text_base)
                                .reflow(),
                        )
                        .child(
                            text(format!(
                                "{} · {}",
                                src.status.summary_for(&src.media_type),
                                src.detail
                            ))
                            .font(ts(12.5, 450.0).leading(16.0))
                            .color(k.c.text_muted)
                            .reflow(),
                        ),
                )
                .child(
                    icon(&hobel_icons::CHECK_CIRCLE_2, 18.0)
                        .color(k.c.text_accent)
                        .a11y_hidden(),
                ),
        );
    }

    let podcast_section = s.has_podcast_sources().then(|| {
        let mut box_col = col()
            .key("onboarding-podcasts-section")
            .w_full()
            .gap(8.0)
            .pt(4.0)
            .child(eyebrow(crate::t!("onboarding.podcasts_section_title"), k));
        if s.can_manage_any_podcast() {
            box_col = box_col.child(secondary_btn(
                "ready-subscribe-podcast",
                crate::t!("onboarding.podcast_subscribe_cta"),
                &hobel_icons::PODCAST,
                k,
                State::open_onboarding_podcast_subscribe,
            ));
        } else {
            box_col = box_col.child(body(crate::t!("podcast.admin_required_hint"), k));
        }
        box_col
    });

    col()
        .w_full()
        .max_w(440.0)
        .gap(if compact { 14.0 } else { 18.0 })
        .child(hero_header(
            crate::t!("onboarding.ready_title"),
            &subtitle,
            k,
            compact,
        ))
        .children((!s.credential_errors.is_empty()).then(|| {
            error_banner(&crate::t!("settings.credential_failure"), k)
                .key("credential-failure-warning")
        }))
        .child(cards)
        .children(podcast_section)
        .child(
            row()
                .w_full()
                .flex_wrap()
                .gap(8.0)
                .children((!cfg!(target_arch = "wasm32")).then(|| {
                    secondary_btn(
                        "ready-add-local",
                        crate::t!("onboarding.add_another_local"),
                        &hobel_icons::FOLDER_PLUS,
                        k,
                        |s| s.open_add_local_wizard(false),
                    )
                }))
                .child(secondary_btn(
                    "ready-add-server",
                    crate::t!("onboarding.add_another_server"),
                    &hobel_icons::SERVER,
                    k,
                    |s| s.open_add_server_wizard(false),
                )),
        )
        .child(primary_cta(
            "start-listening",
            crate::t!("onboarding.start_listening"),
            false,
            k,
            |s, _| s.close_onboarding(),
        ))
}

fn render_subscribe_podcast(s: &State, k: &Kit, compact: bool) -> El {
    col()
        .w_full()
        .max_w(440.0)
        .gap(if compact { 12.0 } else { 16.0 })
        .child(back_bar(crate::t!("app.back"), k, State::onboarding_back))
        .child(step_header(
            &hobel_icons::PODCAST,
            crate::t!("podcast.subscribe_title"),
            crate::t!("podcast.subscribe_desc"),
            k,
            compact,
        ))
        .child(super::podcasts::render_subscribe_panel(s, k, compact))
}
