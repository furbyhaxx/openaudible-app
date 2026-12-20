//! The library filter sheet: progress, source, downloaded and the facets, with a live count.

use crate::theme::{Leading, ts};
use hobel::{Cursor, El, col, row, text};
use hobel_kit::{Dialog, Kit};

use super::library_books::pill_button;
use crate::State;
use crate::model::{BookFilter, FacetKind};

pub fn build(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let blue = k.c.border_active;
    let mut body = col().key("filter-sheet").w_full().gap(18.0);

    body = body.child(section(
        crate::t!("filter.progress"),
        "filter-progress",
        k,
        BookFilter::ALL
            .into_iter()
            .map(|filter| {
                pill_button(
                    &format!("filter-progress-{}", filter.key()),
                    filter.label().to_string(),
                    None,
                    false,
                    s.filter == filter,
                    blue,
                    k,
                    move |s| s.set_progress_filter(filter),
                )
            })
            .collect(),
    ));

    let sources = s.enabled_sources();
    if sources.len() > 1 {
        let mut chips = vec![pill_button(
            "filter-source-all",
            crate::t!("filter.all_sources").into(),
            None,
            false,
            s.source_filter.is_none(),
            blue,
            k,
            |s| s.set_source_filter(None),
        )];
        chips.extend(sources.into_iter().map(|source| {
            let id = source.id.clone();
            pill_button(
                &format!("filter-source-{}", source.id),
                source.name,
                None,
                false,
                s.source_filter.as_deref() == Some(id.as_str()),
                blue,
                k,
                move |s| s.set_source_filter(Some(id.clone())),
            )
        }));
        body = body.child(section(
            crate::t!("filter.source"),
            "filter-source",
            k,
            chips,
        ));
    }

    if s.server_sources.iter().any(|server| server.enabled) {
        let choices = [
            (None, crate::t!("filter.all")),
            (Some(true), crate::t!("filter.downloaded_yes")),
            (Some(false), crate::t!("filter.downloaded_no")),
        ];
        body = body.child(section(
            crate::t!("filter.downloaded"),
            "filter-downloaded",
            k,
            choices
                .into_iter()
                .map(|(value, label)| {
                    pill_button(
                        &format!(
                            "filter-downloaded-{}",
                            value.map_or("any", |v| if v { "yes" } else { "no" })
                        ),
                        label.to_string(),
                        None,
                        false,
                        s.browse.facets.downloaded == value,
                        blue,
                        k,
                        move |s| s.set_downloaded_filter(value),
                    )
                })
                .collect(),
        ));
    }

    for kind in FacetKind::ALL {
        let values = s.facet_values(kind);
        if values.is_empty() {
            continue;
        }
        let chosen = s.browse.facets.get(kind);
        let chips = values
            .into_iter()
            .map(|(value, count)| {
                let selected = chosen
                    .is_some_and(|c| crate::model::fold_text(c) == crate::model::fold_text(&value));
                let label = format!("{} ({count})", kind.display(&value));
                pill_button(
                    &format!("filter-{}-{}", kind.key(), crate::model::fold_text(&value)),
                    label,
                    None,
                    false,
                    selected,
                    blue,
                    k,
                    move |s| s.toggle_facet(kind, &value),
                )
            })
            .collect();
        body = body.child(section(
            kind.label(),
            &format!("filter-{}", kind.key()),
            k,
            chips,
        ));
    }

    let count = s.filtered_sorted_books().len();
    let clear = pill_button(
        "filter-sheet-clear",
        crate::t!("filter.clear_all").into(),
        None,
        false,
        false,
        blue,
        k,
        |s| s.clear_filters(),
    );
    let show = k.focus_ring(
        k.interactive(
            row()
                .key("filter-sheet-show")
                .grow(1.0)
                .min_h(44.0)
                .px(16.0)
                .center()
                .radius(12.0)
                .continuous_corners()
                .fill(k.c.bg_accent)
                .role("button")
                .label(crate::tp!("filter.show", count))
                .cursor(Cursor::Pointer)
                .child(
                    text(crate::tp!("filter.show", count))
                        .font(ts(15.0, 650.0).leading(20.0))
                        .font_features([(*b"tnum", 1)])
                        .color(k.c.submit_fg)
                        .a11y_hidden(),
                )
                .on_press(|s: &mut State| s.active_dialog = None),
        ),
        2.0,
        -2.0,
    );
    let footer = row().w_full().gap(10.0).center_y().child(clear).child(show);

    Dialog::new("filter-dialog", crate::t!("filter.sheet_title"))
        .open(true)
        .bottom_aligned()
        .fit()
        .width(520.0)
        .on_close(|s: &mut State| s.active_dialog = None)
        .child(body)
        .footer(footer)
        .build(k, layer);
}

fn section(title: &str, key: &str, k: &Kit, chips: Vec<El>) -> El {
    col()
        .key(key)
        .w_full()
        .gap(8.0)
        .child(
            text(title.to_owned())
                .font(ts(13.0, 650.0).leading(16.0))
                .color(k.c.text_muted)
                .role("heading"),
        )
        .child(row().w_full().gap(8.0).flex_wrap().children(chips))
}
