mod book_row;
mod browse;
mod cards;
mod glyphs;
mod car_mode;
mod detail;
mod dialogs;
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
mod search;
mod settings;

use hobel::{col, el, icon, row, text, Color, Cursor, Cx, El, Icon, ScrollSpec, TextStyle, Tx};
use hobel_kit::{
    Button, ButtonVariant, IconButton, IconButtonVariant, Kit, NavDestination, NavigationBar,
    Navigator, Scaffold, Spinner, Toast, ToastRegion, TopAppBar,
};

use crate::model::{AppTab, Route};
use crate::theme;
use crate::State;

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    s.begin_cover_frame();
    crate::i18n::sync_locale(s.language_mode, cx.system_languages());
    let k = theme::kit(s, cx);
    let width = cx.window_size().0;
    let [top_inset, right, _, left] = cx.safe_area();
    let compact = width < 720.0;
    let usable = (width - left - right - if compact { 0.0 } else { 224.0 }).max(220.0);
    let has_player = s.player.book().is_some();
    let bottom_pad = if compact { 24.0 } else { 32.0 };

    if let Some((id, message)) = &s.toast_msg {
        ToastRegion::new()
            .toast(Toast::new(id.to_string(), message).build(&k))
            .mount(&k, cx);
    }
    if !s.is_library_ready() {
        return Scaffold::<State>::new(onboarding::render(s, &k, compact)).build(&k, cx);
    }

    let tab = *s.nav.active_tab();
    let stack = s.nav.active_stack();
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
                        .font(TextStyle::new(16.0, 700.0).lh(20.0).tracking(-0.25))
                        .color(k.c.text_base)
                        .grow(1.0)
                        .truncate(),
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
                    Route::BookDetail(id) => detail::render(s, id, &k, usable, top_inset, bottom_pad),
                    Route::Series | Route::Authors | Route::Genres => {
                        browse::render_groups(s, route, &k, usable, bottom_pad)
                    }
                    Route::Collection(kind) => {
                        browse::render_collection(s, kind, &k, usable, bottom_pad)
                    }
                    Route::Root => match tab {
                        AppTab::Home => home::render(s, &k, usable, bottom_pad, !stack.can_pop()),
                        AppTab::Library => library::render(s, &k, usable, bottom_pad, !stack.can_pop()),
                        AppTab::Search => search::render(s, &k, usable, bottom_pad),
                        AppTab::Settings => settings::render(
                            s,
                            &k,
                            usable,
                            bottom_pad,
                            cx.dynamic_palette().is_some(),
                        ),
                    },
                };
                if matches!(route, Route::Root) {
                    body
                } else {
                    body.fill(k.c.bg_base)
                }
            },
        )
    .on_pop(|s: &mut State| {
        s.nav.active_stack_mut().pop();
    })
    .build(cx);

    dialogs::mount(s, &k, cx);
    now_playing::mount(s, &k, cx, compact);
    dialogs::mount_position_prompt(s, &k, cx);

    let shell = Scaffold::new(body).top_app_bar(bar).navigation(tabs);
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
        Route::BookDetail(id) => {
            let bookmark_id = id.clone();
            let share_id = id.clone();
            let menu_id = id.clone();
            TopAppBar::new("")
                .overlay()
                .on_back(crate::t!("app.back"), |s: &mut State| {
                    s.nav.active_stack_mut().pop();
                })
                .trailing(frameless_icon(
                    "detail-bookmark",
                    crate::t!("book.save_clip"),
                    &hobel_icons::BOOKMARK,
                    19.0,
                    k.c.icon_base,
                    k,
                    move |s, tx| s.add_bookmark(&bookmark_id, tx),
                ))
                .trailing(frameless_icon(
                    "detail-share",
                    crate::t!("app.share"),
                    &hobel_icons::SHARE_2,
                    19.0,
                    k.c.icon_base,
                    k,
                    move |s, tx| s.share(&share_id, tx),
                ))
                .trailing(frameless_icon(
                    "detail-more",
                    crate::t!("book.more_options"),
                    &hobel_icons::MORE_VERTICAL,
                    19.0,
                    k.c.icon_base,
                    k,
                    move |s, _| {
                        s.active_dialog =
                            Some(crate::state::ActiveDialog::BookMenu(menu_id.clone()));
                    },
                ))
        }
        Route::Series | Route::Authors | Route::Genres | Route::Collection(_) => {
            TopAppBar::new(dialogs::route_title(s, route)).on_back(crate::t!("app.back"), |s: &mut State| {
                s.nav.active_stack_mut().pop();
            })
        }
        Route::Root => match tab {
            AppTab::Home => {
                let mut bar = TopAppBar::new(crate::t!("app.name")).large();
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
                let mut bar = TopAppBar::new(crate::t!("tab.library")).large();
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
            AppTab::Search => TopAppBar::new(crate::t!("tab.search")).large(),
            AppTab::Settings => TopAppBar::new(crate::t!("tab.profile")).large(),
        },
    }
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
                .font(TextStyle::new(11.0, 600.0).lh(14.0))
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
                .font(TextStyle::new(11.5, 650.0).lh(14.0))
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
        .child(body)
}

pub(super) fn margins(width: f32) -> f32 {
    if width < 540.0 {
        16.0
    } else {
        28.0
    }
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
                        .font(TextStyle::new(13.0, 600.0).lh(17.0))
                        .font_features([(*b"tnum", 1)])
                        .color(k.c.text_base)
                        .grow(1.0)
                        .truncate()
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
