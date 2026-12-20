mod admin;
mod book_row;
mod browse;
mod car_mode;
mod cards;
mod detail;
mod dialogs;
mod filter_sheet;
mod glyphs;
mod home;
mod library;
mod library_books;
mod library_listen;
mod library_lists;
mod mini_player;
mod now_playing;
mod onboarding;
mod onboarding_parts;
mod player_controls;
mod player_panels;
mod player_queue;
mod podcasts;
mod reader;
mod receiver_panel;
mod remote_lists;
mod search;
mod settings;
mod shares;

use hobel::{Color, Cursor, Cx, El, Icon, ScrollSpec, Tx, col, el, icon, row, text};
use hobel_kit::{
    Button, ButtonVariant, EmptyState, IconButton, IconButtonVariant, Kit, NavDestination,
    NavigationBar, Navigator, Scaffold, SheetDetent, Spinner, Toast, ToastRegion, TopAppBar,
};

use crate::State;
use crate::model::{AppTab, Route};
use crate::state::CatalogIssue;
use crate::theme;
use crate::theme::{Leading, Reflow, ts};

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let screen = screen(s, cx);
    let system_dark = cx.env().system_dark;
    let ground = theme::system_bar_ground(
        cfg!(target_os = "android"),
        system_dark,
        s.theme_mode.dark(system_dark),
    );
    theme::guard_system_bars(screen, cx.safe_area(), ground)
}

fn screen(s: &State, cx: &mut Cx<State>) -> El {
    s.begin_cover_frame();
    crate::i18n::sync_locale(s.language_mode, cx.system_languages());
    let k = theme::kit(s, cx);
    let width = cx.window_size().0;
    let [top_inset, right, _, left] = cx.safe_area();
    let compact = width < 720.0;
    let stack = s.nav.active_stack();
    let in_reader = matches!(stack.current(), Route::Reader(_));
    let usable = (width - left - right - if compact || in_reader { 0.0 } else { 224.0 }).max(220.0);
    let has_player = s.player.book().is_some();
    let bottom_pad = if compact { 24.0 } else { 32.0 };

    if !s.is_library_ready() {
        let root = Scaffold::<State>::new(onboarding::render(s, &k, compact)).build(&k, cx);
        mount_toast(s, &k, cx, compact, false);
        return root;
    }

    let tab = *s.nav.active_tab();
    let bar = top_bar(s, tab, stack.current(), &k);
    let mut tabs = NavigationBar::new(crate::t!("app.navigation"), tab.key())
        .docked()
        .header(
            row()
                .w_full()
                .px(16.0)
                .pt(18.0)
                .pb(10.0)
                .gap(10.0)
                .center_y()
                .child(
                    row()
                        .size(30.0, 30.0)
                        .center()
                        .radius(9.0)
                        .continuous_corners()
                        .fill(k.c.bg_accent.alpha(0.18))
                        .a11y_hidden()
                        .child(
                            icon(&hobel_icons::HEADPHONES, 16.0)
                                .color(k.c.text_accent)
                                .a11y_hidden(),
                        ),
                )
                .child(
                    text(crate::t!("app.name"))
                        .font(ts(16.0, 700.0).leading(20.0).tracking(-0.25))
                        .color(k.c.text_base)
                        .grow(1.0)
                        .reflow(),
                ),
        );
    for (dest_tab, symbol) in [
        (AppTab::Home, &hobel_icons::HOME),
        (AppTab::Library, &hobel_icons::LIBRARY),
        (AppTab::Search, &hobel_icons::SEARCH),
        (AppTab::Settings, &hobel_icons::USER),
    ] {
        tabs = tabs.destination(NavDestination::new(
            dest_tab.key(),
            dest_tab.label(),
            symbol,
        ));
    }
    let tabs = tabs.on_select(|s: &mut State, id| {
        if let Some(tab) = AppTab::ALL.into_iter().find(|tab| tab.key() == id) {
            s.select_tab(tab);
        }
    });

    // Avoid a redundant fullscreen overdraw of `bg_base` when the root scaffold already paints
    // it, except while a pushed route slides over the root underneath it.
    let body = Navigator::new(
        format!("navigator-{}", tab.key()),
        stack,
        |route, cx: &mut Cx<State>| {
            let body = match route {
                Route::Reader(id) => reader::render(s, id, &k, cx, has_player),
                Route::BookDetail(id) => detail::render(s, id, &k, usable, top_inset, bottom_pad),
                Route::Series | Route::Authors | Route::Narrators | Route::Genres => {
                    browse::render_groups(s, route, &k, usable, bottom_pad)
                }
                Route::Collection(kind) => {
                    browse::render_collection(s, kind, &k, usable, bottom_pad)
                }
                Route::PodcastShow(source_id, show_id) => {
                    podcasts::render_show(s, source_id, show_id, &k, usable, top_inset, bottom_pad)
                }
                Route::ServerAdmin(source_id) => {
                    admin::render(s, source_id, &k, usable, bottom_pad)
                }
                Route::RemoteList { source_id, list_id } => {
                    remote_lists::render_detail(s, source_id, list_id, &k, usable, bottom_pad)
                }
                Route::Root => match tab {
                    AppTab::Home => home::render(s, &k, usable, bottom_pad, !stack.can_pop()),
                    AppTab::Library => library::render(s, &k, usable, bottom_pad, !stack.can_pop()),
                    AppTab::Search => search::render(s, &k, usable, bottom_pad),
                    AppTab::Settings => {
                        settings::render(s, &k, usable, bottom_pad, cx.dynamic_palette().is_some())
                    }
                },
            };
            // Hobel keeps the route under a pushed one mounted for predictive Back; it must
            // not stay in the accessibility tree behind the visible route.
            let covered = route != stack.current();
            let body = if matches!(route, Route::Root) {
                body
            } else {
                body.fill(k.c.bg_base)
            };
            if covered { body.a11y_hidden() } else { body }
        },
    )
    .on_pop(|s: &mut State| {
        if matches!(s.nav.active_stack().current(), Route::Reader(_)) {
            s.save_reader_progress_if_due(0.0, true);
            s.reader.panel = crate::state::ReaderPanel::None;
        }
        s.select_mode = false;
        s.selected_books.clear();
        s.nav.active_stack_mut().pop();
    })
    .build(cx);

    dialogs::mount(s, &k, cx);
    remote_lists::mount(s, &k, cx);
    now_playing::mount(s, &k, cx, compact);
    dialogs::mount_position_prompt(s, &k, cx);
    mount_toast(s, &k, cx, compact, has_player);
    let shell = if in_reader {
        Scaffold::new(body)
    } else {
        Scaffold::new(body).top_app_bar(bar).navigation(tabs)
    };
    if has_player {
        shell
            .bottom_bar(mini_player::render(
                s,
                &k,
                compact,
                usable,
                cx.keyboard_inset() > 0.0,
                cx.system_reduced_transparency(),
            ))
            .build(&k, cx)
    } else {
        shell.build(&k, cx)
    }
}

fn top_bar(s: &State, tab: AppTab, route: &Route, k: &Kit) -> TopAppBar {
    let offline = !s.network_status.online();
    match route {
        Route::PodcastShow(source_id, show_id) => {
            let sid = source_id.clone();
            let pid = show_id.clone();
            titled_bar(dialogs::route_title(s, route), false, k)
                .on_back(crate::t!("app.back"), |s: &mut State| {
                    s.nav.active_stack_mut().pop();
                })
                .trailing(circle_icon_button(
                    "podcast-bar-refresh",
                    crate::t!("app.refresh"),
                    &hobel_icons::REFRESH_CW,
                    k,
                    move |s, tx| s.refresh_podcast_show(&sid, &pid, tx),
                ))
        }
        Route::RemoteList { source_id, .. } => {
            let sid = source_id.clone();
            titled_bar(dialogs::route_title(s, route), false, k)
                .on_back(crate::t!("app.back"), |s: &mut State| {
                    s.nav.active_stack_mut().pop();
                })
                .trailing(circle_icon_button(
                    "remote-list-refresh",
                    crate::t!("remote_lists.refresh_lists"),
                    &hobel_icons::REFRESH_CW,
                    k,
                    move |s, tx| s.refresh_remote_lists_manual(&sid, tx),
                ))
        }
        Route::ServerAdmin(source_id) => titled_bar(s.admin_screen_title(source_id), false, k)
            .on_back(crate::t!("app.back"), |s: &mut State| {
                s.nav.active_stack_mut().pop();
            }),
        Route::Reader(_) => TopAppBar::new(""),
        Route::BookDetail(id) => {
            let bookmark_id = id.clone();
            let share_id = id.clone();
            let menu_id = id.clone();
            let mut bar = TopAppBar::new("").on_back(crate::t!("app.back"), |s: &mut State| {
                s.nav.active_stack_mut().pop();
            });
            if !s.book(id).is_some_and(|b| b.ebook_only) {
                bar = bar.trailing(frameless_icon(
                    "detail-bookmark",
                    crate::t!("book.save_clip"),
                    &hobel_icons::BOOKMARK,
                    19.0,
                    k.c.icon_base,
                    k,
                    move |s, tx| s.add_bookmark(&bookmark_id, tx),
                ));
            }
            bar.trailing(frameless_icon(
                "detail-share",
                crate::t!("app.share"),
                &hobel_icons::SHARE_2,
                19.0,
                k.c.icon_base,
                k,
                move |s, tx| s.open_share_dialog(&share_id, tx),
            ))
            .trailing(frameless_icon(
                "detail-more",
                crate::t!("book.more_options"),
                &hobel_icons::MORE_VERTICAL,
                19.0,
                k.c.icon_base,
                k,
                move |s, _| {
                    s.active_dialog = Some(crate::state::ActiveDialog::BookMenu(menu_id.clone()));
                },
            ))
        }
        Route::Series
        | Route::Authors
        | Route::Narrators
        | Route::Genres
        | Route::Collection(_) => titled_bar(dialogs::route_title(s, route), false, k).on_back(
            crate::t!("app.back"),
            |s: &mut State| {
                s.nav.active_stack_mut().pop();
            },
        ),
        Route::Root => match tab {
            AppTab::Home => {
                let mut bar = titled_bar(crate::t!("app.name"), true, k);
                if offline && !s.server_sources.is_empty() {
                    bar = bar.trailing(offline_pill(k));
                } else if s.demo_mode && !s.has_configured_sources() {
                    bar = bar.trailing(demo_pill(k));
                }
                bar.trailing(circle_icon_button(
                    "home-search",
                    crate::t!("home.search_library"),
                    &hobel_icons::SEARCH,
                    k,
                    |s, _| s.select_tab(AppTab::Search),
                ))
                .trailing(circle_icon_button(
                    "refresh-home",
                    crate::t!("home.refresh_library"),
                    &hobel_icons::REFRESH_CW,
                    k,
                    State::refresh_library,
                ))
            }
            AppTab::Library => {
                let mut bar = titled_bar(crate::t!("tab.library"), true, k);
                if offline && !s.server_sources.is_empty() {
                    bar = bar.trailing(offline_pill(k));
                }
                bar.trailing(circle_icon_button(
                    "library-search",
                    crate::t!("home.search_library"),
                    &hobel_icons::SEARCH,
                    k,
                    |s, _| s.select_tab(AppTab::Search),
                ))
            }
            AppTab::Search => titled_bar(crate::t!("tab.search"), true, k),
            AppTab::Settings => titled_bar(crate::t!("tab.profile"), true, k),
        },
    }
}

/// A top bar whose title follows the platform text size; hobel-kit draws its own at a fixed one.
fn titled_bar(title: impl Into<String>, large: bool, k: &Kit) -> TopAppBar {
    let (size, weight, line, tracking) = if large {
        (28.0, 700.0, 34.0, -0.4)
    } else {
        (17.0, 600.0, 22.0, 0.0)
    };
    let bar = TopAppBar::new("").leading(
        text(title)
            .key("app-bar-heading")
            .role("heading")
            .font(ts(size, weight).leading(line).tracking(tracking))
            .color(k.c.text_base)
            .max_lines(2)
            .grow(1000.0)
            .min_w(0.0),
    );
    if large { bar.large() } else { bar }
}

fn demo_pill(k: &Kit) -> El {
    row()
        .center_y()
        .gap(5.0)
        .px(9.0)
        .py(4.0)
        .radius(999.0)
        .fill(k.c.layer_02)
        .a11y_hidden()
        .child(el().size(6.0, 6.0).radius(999.0).fill(k.c.bg_accent))
        .child(
            text(crate::t!("app.demo"))
                .font(ts(11.0, 600.0).leading(14.0))
                .color(k.c.text_muted),
        )
}

fn offline_pill(k: &Kit) -> El {
    row()
        .key("offline-pill")
        .center_y()
        .gap(5.0)
        .px(10.0)
        .py(4.0)
        .radius(999.0)
        .fill(k.c.danger.bg)
        .border(0.75, k.c.danger.fg.alpha(0.35))
        .child(
            icon(&hobel_icons::WIFI_OFF, 12.0)
                .color(k.c.danger.fg)
                .a11y_hidden(),
        )
        .child(
            text(crate::t!("app.offline"))
                .font(ts(11.5, 650.0).leading(14.0))
                .color(k.c.danger.fg),
        )
}

pub(super) fn viewport(key: &str, body: El) -> El {
    col()
        .key(key)
        .w_full()
        .h_full()
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .scroll_anchor()
        .child(body)
}

fn mount_toast(s: &State, k: &Kit, cx: &mut Cx<State>, compact: bool, has_player: bool) {
    let Some((id, message)) = &s.toast_msg else {
        return;
    };
    let mut toast = Toast::new(id.to_string(), message);
    if s.list_undo.is_some() {
        toast = toast.action(k, crate::t!("toast.undo"), true, |s: &mut State, tx| {
            s.undo_list_removal(tx);
        });
    }
    let side_pad = if compact { 16.0 } else { 32.0 };
    let built = toast.build(k);
    let player_open = s.is_library_ready() && s.sheet.detent() != SheetDetent::Closed;
    if player_open {
        let region = col()
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .window_inset_padding([62.0, side_pad, 0.0, side_pad])
            .justify_start()
            .child(
                row().w_full().shrink().min_h(0.0).justify_end().child(
                    col()
                        .key("toast-region")
                        .role("region")
                        .label(crate::t!("toast.region_label"))
                        .shrink()
                        .min_w(0.0)
                        .min_h(0.0)
                        .gap(12.0)
                        .child(built.max_w_frac(1.0)),
                ),
            );
        cx.push_overlay(region);
        return;
    }
    let bottom_pad = if !s.is_library_ready() || (compact && cx.keyboard_inset() > 0.0) {
        16.0
    } else if compact && has_player {
        148.0
    } else if compact {
        80.0
    } else if has_player {
        86.0
    } else {
        24.0
    };
    ToastRegion::new()
        .label(crate::t!("toast.region_label"))
        .spacing([16.0, side_pad, bottom_pad, side_pad], 12.0)
        .toast(built)
        .mount(k, cx);
}

pub(super) fn margins(width: f32) -> f32 {
    if width < 540.0 { 16.0 } else { 28.0 }
}

pub(super) fn action(
    key: &str,
    label: &str,
    symbol: Option<&'static Icon>,
    primary: bool,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let button = Button::new(label).variant(if primary {
        ButtonVariant::Contrast
    } else {
        ButtonVariant::Neutral
    });
    let button = if let Some(symbol) = symbol {
        button.icon(symbol)
    } else {
        button
    };
    button
        .on_press_tx(f)
        .build(k)
        .key(key)
        .min_h(44.0)
        .min_w(44.0)
        .radius(999.0)
}

pub(super) fn circle_icon_button(
    key: &str,
    label: &str,
    symbol: &'static Icon,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    IconButton::new(symbol)
        .variant(IconButtonVariant::Ghost)
        .label(label)
        .on_press_tx(f)
        .build(k)
        .key(key)
        .size(44.0, 44.0)
        .radius(999.0)
        .fill(k.c.layer_02)
}

pub(super) fn scan_progress_banner(
    name: &str,
    status: &crate::sources::SourceStatus,
    k: &Kit,
) -> El {
    let label = match status {
        crate::sources::SourceStatus::Listing { folders, files } => crate::tf!(
            "scan.banner_listing",
            "name" => name,
            "folders" => folders,
            "files" => files,
        ),
        crate::sources::SourceStatus::Enriching { completed, total } => crate::tf!(
            "scan.banner_enriching",
            "name" => name,
            "completed" => completed,
            "total" => total,
        ),
        _ => status.summary(),
    };
    let ratio = status.progress_ratio();
    let mut card = col()
        .key("scan-progress-banner")
        .w_full()
        .px(14.0)
        .py(11.0)
        .gap(8.0)
        .radius(14.0)
        .continuous_corners()
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_muted)
        .role("status")
        .label(label.clone())
        .child(
            row()
                .w_full()
                .center_y()
                .gap(10.0)
                .child(Spinner::new().build(k))
                .child(
                    text(label)
                        .font(ts(13.0, 600.0).leading(17.0))
                        .font_features([(*b"tnum", 1)])
                        .color(k.c.text_base)
                        .grow(1.0)
                        .reflow()
                        .a11y_hidden(),
                ),
        );
    if let Some(frac) = ratio {
        card = card.child(
            row()
                .w_full()
                .h(4.0)
                .radius(999.0)
                .fill(k.c.layer_03)
                .a11y_hidden()
                .child(
                    el().w_frac(frac.max(0.03))
                        .h_full()
                        .radius(999.0)
                        .fill(k.c.bg_accent),
                ),
        );
    }
    card
}

pub(super) fn catalog_status_banner(s: &State, k: &Kit, key: &str) -> Option<El> {
    let status = s.catalog_status();
    let issue = status.issue?;
    let mut card = col()
        .key(key)
        .w_full()
        .px(14.0)
        .py(12.0)
        .gap(8.0)
        .radius(14.0)
        .continuous_corners()
        .role("status");

    match issue {
        CatalogIssue::AllPaused => {
            let title = crate::t!("catalog.paused_title");
            let desc = crate::t!("catalog.paused_desc");
            card = card
                .fill(k.c.layer_01)
                .border(1.0, k.c.border_muted)
                .label(format!("{title}. {desc}"))
                .child(status_header_icon(
                    &hobel_icons::EYE_OFF,
                    k.c.icon_muted,
                    title,
                    k.c.text_base,
                ))
                .child(status_body(desc, k.c.text_muted))
                .child(row().pt(2.0).child(action(
                    &format!("{key}-manage"),
                    crate::t!("catalog.manage_sources"),
                    None,
                    false,
                    k,
                    |s, _| s.select_tab(AppTab::Settings),
                )));
        }
        CatalogIssue::Loading { names } => {
            let title = crate::tf!("catalog.loading_partial", "names" => names.join(", "));
            let count_line = (status.loaded_count > 0).then(
                || crate::tf!("catalog.loading_partial_count", "loaded" => status.loaded_count),
            );
            let a11y = match &count_line {
                Some(line) => format!("{title}. {line}"),
                None => title.clone(),
            };
            card = card
                .fill(k.c.layer_01)
                .border(1.0, k.c.border_muted)
                .label(a11y)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(10.0)
                        .child(Spinner::new().build(k))
                        .child(
                            text(title)
                                .font(ts(13.5, 650.0).leading(18.0))
                                .color(k.c.text_base)
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap()
                                .a11y_hidden(),
                        ),
                )
                .children(count_line.map(|line| status_body(line, k.c.text_muted)));
        }
        CatalogIssue::Offline {
            available,
            total,
            local,
            downloaded,
            servers,
        } => {
            let headline = match total {
                Some(total) if total > available => {
                    crate::tf!("catalog.offline_partial_of", "available" => available, "total" => total)
                }
                _ => {
                    let count = crate::tp!("count.titles", available);
                    crate::tf!("catalog.offline_partial_count", "count" => count)
                }
            };
            let detail = if local > 0 && downloaded > 0 {
                crate::tf!(
                    "catalog.offline_partial_breakdown",
                    "local" => local,
                    "downloaded" => downloaded,
                    "names" => servers.join(", "),
                )
            } else if total.is_some_and(|t| t > available) && status.loaded_count > available {
                crate::t!("catalog.offline_partial_not_downloaded").to_owned()
            } else {
                crate::tf!("catalog.offline_partial_connect", "names" => servers.join(", "))
            };
            card = card
                .fill(k.c.layer_01)
                .border(1.0, k.c.border_muted)
                .label(format!("{headline}. {detail}"))
                .child(status_header_icon(
                    &hobel_icons::WIFI_OFF,
                    k.c.danger.fg,
                    headline,
                    k.c.text_base,
                ))
                .child(status_body(detail, k.c.text_muted));
        }
        CatalogIssue::NeedsSignIn { source_id, names } => {
            let title = crate::tf!("catalog.reconnect_title", "names" => names.join(", "));
            let desc = crate::t!("catalog.reconnect_partial_desc");
            card = card
                .fill(k.c.danger.bg)
                .border(0.75, k.c.danger.fg.alpha(0.35))
                .label(format!("{title}. {desc}"))
                .child(status_header_icon(
                    &hobel_icons::LOG_IN,
                    k.c.danger.fg,
                    title,
                    k.c.danger.fg,
                ))
                .child(status_body(desc, k.c.text_base))
                .child(row().pt(2.0).child(action(
                    &format!("{key}-reconnect"),
                    crate::t!("settings.sign_in_again"),
                    Some(&hobel_icons::LOG_IN),
                    false,
                    k,
                    move |s, _| {
                        if let Some(id) = &source_id {
                            s.begin_reconnect(id);
                        } else {
                            s.select_tab(AppTab::Settings);
                        }
                    },
                )));
        }
        CatalogIssue::Error { names, detail } => {
            let title = crate::tf!("catalog.error_partial_title", "names" => names.join(", "));
            card = card
                .fill(k.c.danger.bg)
                .border(0.75, k.c.danger.fg.alpha(0.35))
                .label(format!("{title}. {detail}"))
                .child(status_header_icon(
                    &hobel_icons::ALERT_CIRCLE,
                    k.c.danger.fg,
                    title,
                    k.c.danger.fg,
                ))
                .child(status_body(detail, k.c.danger.fg))
                .child(row().pt(2.0).child(action(
                    &format!("{key}-retry"),
                    crate::t!("download.retry"),
                    Some(&hobel_icons::REFRESH_CW),
                    false,
                    k,
                    State::refresh_library,
                )));
        }
    }
    Some(card)
}

fn status_header_icon(
    symbol: &'static Icon,
    icon_color: Color,
    title: impl Into<String>,
    title_color: Color,
) -> El {
    row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(icon(symbol, 16.0).color(icon_color).a11y_hidden())
        .child(
            text(title)
                .font(ts(13.5, 650.0).leading(18.0))
                .font_features([(*b"tnum", 1)])
                .color(title_color)
                .grow(1.0)
                .min_w(0.0)
                .wrap()
                .a11y_hidden(),
        )
}

fn status_body(copy: impl Into<String>, color: Color) -> El {
    text(copy)
        .font(ts(12.5, 450.0).leading(17.0))
        .font_features([(*b"tnum", 1)])
        .color(color)
        .wrap()
        .min_w(0.0)
        .a11y_hidden()
}

pub(super) fn catalog_empty_state(s: &State, k: &Kit, key: &str) -> El {
    let status = s.catalog_status();
    match status.issue {
        Some(CatalogIssue::AllPaused) => EmptyState::new(crate::t!("catalog.paused_title"))
            .icon(&hobel_icons::EYE_OFF)
            .description(crate::t!("catalog.paused_desc"))
            .action(crate::t!("catalog.manage_sources"), |s: &mut State| {
                s.select_tab(AppTab::Settings);
            })
            .build(k)
            .key(key),
        Some(CatalogIssue::Loading { names }) => {
            EmptyState::new(crate::t!("catalog.loading_title"))
                .icon(&hobel_icons::REFRESH_CW)
                .description(crate::tf!("catalog.loading_desc", "names" => names.join(", ")))
                .build(k)
                .key(key)
        }
        Some(CatalogIssue::Offline { total, servers, .. }) => {
            let title = match total {
                Some(total) if total > 0 => {
                    crate::tf!("catalog.offline_empty_of", "total" => total)
                }
                _ => crate::t!("catalog.offline_empty_title").to_owned(),
            };
            EmptyState::new(title)
                .icon(&hobel_icons::WIFI_OFF)
                .description(
                    crate::tf!("catalog.offline_empty_desc", "names" => servers.join(", ")),
                )
                .action(crate::t!("catalog.manage_sources"), |s: &mut State| {
                    s.select_tab(AppTab::Settings);
                })
                .build(k)
                .key(key)
        }
        Some(CatalogIssue::NeedsSignIn { source_id, names }) => {
            let joined = names.join(", ");
            EmptyState::new(crate::tf!("catalog.reconnect_title", "names" => joined))
                .icon(&hobel_icons::LOG_IN)
                .description(crate::tf!("catalog.reconnect_desc", "names" => joined))
                .action(crate::t!("settings.sign_in_again"), move |s: &mut State| {
                    if let Some(id) = &source_id {
                        s.begin_reconnect(id);
                    } else {
                        s.select_tab(AppTab::Settings);
                    }
                })
                .build(k)
                .key(key)
        }
        Some(CatalogIssue::Error { names, detail }) => col()
            .key(key)
            .w_full()
            .center()
            .gap(8.0)
            .child(
                EmptyState::new(crate::tf!("catalog.error_title", "names" => names.join(", ")))
                    .icon(&hobel_icons::ALERT_CIRCLE)
                    .description(detail)
                    .build(k),
            )
            .child(action(
                &format!("{key}-retry"),
                crate::t!("download.retry"),
                Some(&hobel_icons::REFRESH_CW),
                true,
                k,
                State::refresh_library,
            )),
        None => {
            let mut empty = col().key(key).w_full().center().gap(8.0).child(
                EmptyState::new(crate::t!("home.no_books_title"))
                    .icon(&hobel_icons::BOOK_OPEN)
                    .description(crate::t!("home.no_books_desc"))
                    .build(k),
            );
            if s.has_configured_sources() && !s.demo_mode {
                empty = empty.child(action(
                    &format!("{key}-refresh"),
                    crate::t!("app.refresh"),
                    Some(&hobel_icons::REFRESH_CW),
                    false,
                    k,
                    State::refresh_library,
                ));
            }
            empty
        }
    }
}

pub(super) fn frameless_icon(
    key: &str,
    label: &str,
    symbol: &'static Icon,
    icon_size: f32,
    color: Color,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    frameless_icon_stroked(key, label, symbol, icon_size, 1.0, color, k, f)
}

/// [`frameless_icon`] with the icon's strokes scaled by `stroke`.
#[allow(clippy::too_many_arguments)]
pub(super) fn frameless_icon_stroked(
    key: &str,
    label: &str,
    symbol: &'static Icon,
    icon_size: f32,
    stroke: f32,
    color: Color,
    k: &Kit,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    k.focus_ring(
        k.interactive(
            row()
                .key(key)
                .size(44.0, 44.0)
                .center()
                .radius(999.0)
                .role("button")
                .label(label)
                .cursor(Cursor::Pointer)
                .child(
                    icon(symbol, icon_size)
                        .icon_stroke_scale(stroke)
                        .color(color)
                        .a11y_hidden(),
                )
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
}
