//! Audio output and network receiver (UPnP / DLNA) sheet sections.

use hobel::{AudioRouteKind, Cursor, El, Tx, col, icon, row, text, text_input};
use hobel_kit::Kit;

use super::action;
use super::player_controls::editor_focus;
use crate::State;
use crate::theme::Leading;
use crate::theme::{Reflow, body, eyebrow, hairline, ts};

pub(super) fn render_audio_output_sections(s: &State, k: &Kit) -> El {
    let receivers_section = render_receivers_section(s, k);
    let device_section = render_device_routes_section(s, k);

    col()
        .w_full()
        .gap(16.0)
        .child(receivers_section)
        .child(hairline(k))
        .child(device_section)
}

fn render_receivers_section(s: &State, k: &Kit) -> El {
    let mut header = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(8.0)
        .child(eyebrow(crate::t!("receiver.network_receivers"), k));

    if s.receiver.discovery_supported {
        header = header.child(
            k.focus_ring(
                k.interactive(
                    row()
                        .key("receiver-scan")
                        .min_h(44.0)
                        .min_w(44.0)
                        .px(12.0)
                        .center_y()
                        .gap(6.0)
                        .radius(999.0)
                        .fill(k.c.layer_02)
                        .role("button")
                        .label(crate::t!("receiver.scan"))
                        .disabled(s.receiver.scanning)
                        .cursor(if s.receiver.scanning {
                            Cursor::Default
                        } else {
                            Cursor::Pointer
                        })
                        .child(
                            icon(&hobel_icons::REFRESH_CW, 16.0)
                                .color(k.c.text_base)
                                .a11y_hidden(),
                        )
                        .child(
                            text(crate::t!("receiver.scan"))
                                .font(ts(13.0, 600.0).leading(16.0))
                                .color(k.c.text_base)
                                .a11y_hidden(),
                        )
                        .on_press(|s: &mut State| s.refresh_receivers()),
                ),
                2.0,
                -2.0,
            ),
        );
    }

    let eligibility = s.cast_eligibility();
    let can_cast = eligibility.is_ok();

    let mut content = col().w_full().gap(10.0).child(header);

    if let Some(active) = &s.receiver.active {
        let mut card = col()
            .key("receiver-active-card")
            .w_full()
            .padding(14.0)
            .gap(10.0)
            .radius(14.0)
            .fill(k.c.layer_02)
            .border(1.25, k.c.bg_accent)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(10.0)
                    .child(
                        icon(&hobel_icons::CAST, 20.0)
                            .color(k.c.text_accent)
                            .a11y_hidden(),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(
                                text(active.device.friendly_name.clone())
                                    .font(ts(15.0, 650.0).leading(20.0))
                                    .color(k.c.text_base)
                                    .reflow(),
                            )
                            .child(
                                text(if active.device.model_name.is_empty() {
                                    active.device.host_label.clone()
                                } else {
                                    format!(
                                        "{} · {}",
                                        active.device.model_name, active.device.host_label
                                    )
                                })
                                .font(ts(12.5, 450.0).leading(16.0))
                                .color(k.c.text_muted)
                                .reflow(),
                            ),
                    )
                    .child(
                        row()
                            .px(8.0)
                            .py(3.0)
                            .radius(999.0)
                            .fill(k.c.bg_accent.alpha(0.18))
                            .child(
                                text(crate::t!("receiver.active_badge"))
                                    .font(ts(11.5, 700.0).leading(14.0))
                                    .color(k.c.text_accent),
                            ),
                    ),
            );

        if let Some(vol) = s.receiver.volume {
            let muted = s.receiver.muted;
            let mute_label = if muted {
                crate::t!("receiver.unmute")
            } else {
                crate::t!("receiver.mute")
            };
            card = card.child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .child(small_icon_btn(
                        "receiver-mute",
                        mute_label,
                        if muted {
                            &hobel_icons::VOLUME_X
                        } else {
                            &hobel_icons::VOLUME_2
                        },
                        k,
                        |s, tx| s.toggle_receiver_mute(tx),
                    ))
                    .child(small_icon_btn(
                        "receiver-vol-down",
                        crate::t!("receiver.volume_down"),
                        &hobel_icons::MINUS,
                        k,
                        move |s, tx| s.set_receiver_volume(vol.saturating_sub(5), tx),
                    ))
                    .child(
                        text(format!("{vol}%"))
                            .font(ts(13.5, 650.0).leading(18.0))
                            .font_features([(*b"tnum", 1)])
                            .color(k.c.text_base)
                            .label(crate::tf!("receiver.volume_label", "percent" => vol))
                            .grow(1.0),
                    )
                    .child(small_icon_btn(
                        "receiver-vol-up",
                        crate::t!("receiver.volume_up"),
                        &hobel_icons::PLUS,
                        k,
                        move |s, tx| s.set_receiver_volume((vol + 5).min(100), tx),
                    )),
            );
        }

        card = card.child(
            action(
                "receiver-disconnect",
                crate::t!("receiver.disconnect_return"),
                Some(&hobel_icons::SPEAKER),
                false,
                k,
                |s, tx| s.disconnect_receiver(true, tx),
            )
            .w_full(),
        );
        content = content.child(card);
    } else if s.receiver.connecting.is_some() {
        content = content.child(body(crate::t!("receiver.connecting_to"), k));
    }

    if let Err(reason) = eligibility {
        content = content.child(body(reason, k));
    }

    if !s.receiver.discovery_supported {
        content = content.child(body(crate::t!("receiver.discovery_web_note"), k));
    } else if s.receiver.scanning {
        content = content.child(body(crate::t!("receiver.scanning"), k));
    } else if s.receiver.discovered.is_empty() {
        content = content.child(body(crate::t!("receiver.none_found"), k));
    }

    if !s.receiver.discovered.is_empty() {
        let mut list = col().w_full().gap(8.0);
        for (i, dev) in s.receiver.discovered.iter().enumerate() {
            let is_active = s
                .receiver
                .active
                .as_ref()
                .is_some_and(|a| a.device.id == dev.id);
            let enabled = can_cast && !is_active && s.receiver.connecting.is_none();
            let device = dev.clone();
            let subtitle = if dev.model_name.is_empty() {
                dev.host_label.clone()
            } else {
                format!("{} · {}", dev.model_name, dev.host_label)
            };
            let btn = row()
                .key(format!("receiver-device-{i}"))
                .w_full()
                .min_h(54.0)
                .px(14.0)
                .py(8.0)
                .gap(12.0)
                .center_y()
                .radius(12.0)
                .fill(k.c.layer_01)
                .border(
                    1.0,
                    if is_active {
                        k.c.bg_accent
                    } else {
                        k.c.border_muted
                    },
                )
                .role("button")
                .label(crate::tf!("receiver.connect_to", "name" => dev.friendly_name))
                .disabled(!enabled && !is_active)
                .cursor(if enabled {
                    Cursor::Pointer
                } else {
                    Cursor::Default
                })
                .child(
                    icon(&hobel_icons::RADIO, 20.0)
                        .color(if is_active {
                            k.c.text_accent
                        } else if enabled {
                            k.c.text_base
                        } else {
                            k.c.text_faint
                        })
                        .a11y_hidden(),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .a11y_hidden()
                        .child(
                            text(dev.friendly_name.clone())
                                .font(ts(15.0, 600.0).leading(20.0))
                                .color(if enabled || is_active {
                                    k.c.text_base
                                } else {
                                    k.c.text_muted
                                })
                                .reflow(),
                        )
                        .child(
                            text(subtitle)
                                .font(ts(12.5, 450.0).leading(16.0))
                                .color(k.c.text_muted)
                                .reflow(),
                        ),
                )
                .children(is_active.then(|| {
                    icon(&hobel_icons::CHECK, 18.0)
                        .color(k.c.text_accent)
                        .a11y_hidden()
                }));
            let item = if enabled {
                k.focus_ring(
                    k.interactive(btn.on_press_tx(move |s: &mut State, tx| {
                        s.select_receiver(device.clone(), tx);
                    })),
                    2.0,
                    -2.0,
                )
            } else {
                btn
            };
            list = list.child(item);
        }
        content = content.child(list);
    }

    let url_input = text_input(&s.receiver.url_input, ts(13.5, 400.0).leading(18.0))
        .key("receiver-url-input")
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .min_h(44.0)
        .px(12.0)
        .py(10.0)
        .radius(10.0)
        .fill(k.c.layer_02)
        .color(k.c.text_base)
        .placeholder(crate::t!("receiver.url_placeholder"), k.c.text_faint)
        .caret(k.c.text_accent, k.selection())
        .label(crate::t!("receiver.url_label"))
        .on_edit(|s: &mut State| &mut s.receiver.url_input);
    let url_input = editor_focus(url_input, s.receiver.url_input.focused, k);

    let connect_btn = action(
        "receiver-url-connect",
        crate::t!("receiver.connect_url"),
        None,
        true,
        k,
        State::connect_receiver_url,
    )
    .disabled(s.receiver.url_connecting);

    content = content.child(
        row()
            .w_full()
            .center_y()
            .gap(8.0)
            .child(url_input)
            .child(connect_btn),
    );
    if let Some(err) = &s.receiver.url_error {
        content = content.child(
            text(err.clone())
                .font(ts(12.5, 500.0).leading(17.0))
                .color(k.c.danger.fg)
                .wrap(),
        );
    }

    content
}

fn render_device_routes_section(s: &State, k: &Kit) -> El {
    let mut section = col()
        .w_full()
        .gap(10.0)
        .child(eyebrow(crate::t!("receiver.this_device"), k));

    if cfg!(target_arch = "wasm32") {
        return section.child(body(crate::t!("receiver.web_device_output_note"), k));
    }

    let casting = s.receiver.active.is_some();
    let has_explicit_active = s.audio_routes.iter().any(|dev| dev.is_active);

    let list = if s.audio_routes_loading {
        body(crate::t!("player.scanning_routes"), k)
    } else if s.audio_routes.is_empty() {
        col()
            .w_full()
            .padding(14.0)
            .gap(6.0)
            .radius(14.0)
            .fill(k.c.layer_01)
            .child(
                text(crate::t!("player.default_output"))
                    .font(ts(15.0, 650.0).leading(20.0))
                    .color(k.c.text_base),
            )
            .child(body(crate::t!("player.no_extra_routes"), k))
    } else {
        col()
            .w_full()
            .gap(8.0)
            .children(s.audio_routes.iter().enumerate().map(|(i, dev)| {
                let id = dev.id.clone();
                let mut name = dev.name.clone();
                if s.audio_routes
                    .iter()
                    .any(|other| other.id != dev.id && other.name == dev.name)
                {
                    name.push_str(&format!(" ({})", i + 1));
                }
                let active =
                    !casting && (dev.is_active || (!has_explicit_active && dev.is_default));
                let mut label = name.clone();
                if dev.is_default {
                    label.push_str(" · ");
                    label.push_str(crate::t!("player.default_output"));
                }
                if active {
                    label.push_str(" · ");
                    label.push_str(crate::t!("player.active_output"));
                }
                let sym = match dev.kind {
                    AudioRouteKind::Bluetooth => &hobel_icons::BLUETOOTH,
                    AudioRouteKind::WiredHeadset | AudioRouteKind::Usb => &hobel_icons::HEADPHONES,
                    AudioRouteKind::Hdmi => &hobel_icons::MONITOR,
                    _ => &hobel_icons::SPEAKER,
                };
                k.focus_ring(
                    k.interactive(
                        row()
                            .key(format!("audio-route-{i}"))
                            .w_full()
                            .min_h(54.0)
                            .px(14.0)
                            .gap(12.0)
                            .center_y()
                            .radius(12.0)
                            .fill(k.c.layer_01)
                            .border(
                                1.0,
                                if active {
                                    k.c.bg_accent
                                } else {
                                    k.c.border_muted
                                },
                            )
                            .role("button")
                            .label(crate::tf!("player.route_to", "name" => label))
                            .cursor(Cursor::Pointer)
                            .child(
                                icon(sym, 20.0)
                                    .color(if active {
                                        k.c.text_accent
                                    } else {
                                        k.c.text_base
                                    })
                                    .a11y_hidden(),
                            )
                            .child(
                                text(label)
                                    .font(ts(15.0, 600.0).leading(20.0))
                                    .color(k.c.text_base)
                                    .grow(1.0)
                                    .reflow()
                                    .a11y_hidden(),
                            )
                            .children(active.then(|| {
                                icon(&hobel_icons::CHECK, 18.0)
                                    .color(k.c.text_accent)
                                    .a11y_hidden()
                            }))
                            .on_press_tx(move |s: &mut State, tx| {
                                s.select_audio_output(id.clone(), name.clone(), tx);
                            }),
                    ),
                    2.0,
                    -2.0,
                )
            }))
    };

    section = section.child(list);
    section
}

fn small_icon_btn(
    key: &str,
    label: &str,
    sym: &'static hobel::Icon,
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
                .fill(k.c.layer_01)
                .border(1.0, k.c.border_muted)
                .role("button")
                .label(label)
                .cursor(Cursor::Pointer)
                .child(icon(sym, 18.0).color(k.c.text_base).a11y_hidden())
                .on_press_tx(f),
        ),
        2.0,
        -2.0,
    )
}
