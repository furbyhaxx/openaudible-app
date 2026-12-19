use std::cell::RefCell;
use std::collections::VecDeque;

use hobel::{
    col, el, icon, oklch, row, rule, text, Color, Cx, El, Pixels, Shadow, SurfaceFit, TextStyle,
};
use hobel_kit::Kit;

use crate::model::Book;
use crate::State;

const MAX_TINT_CACHE: usize = 24;

thread_local! {
    static COVER_HUE_CACHE: RefCell<VecDeque<((u64, u64), Option<f32>)>> =
        const { RefCell::new(VecDeque::new()) };
}

fn rgb(value: &str) -> Color {
    hobel::color::hex(value).expect("design color")
}

pub fn kit(s: &State, cx: &Cx<State>) -> Kit {
    let dark = s.theme_mode.dark(cx.env().system_dark);
    let system = cx.system_contrast().is_some()
        || (s.wallpaper_colors && cx.dynamic_palette_for_appearance(dark).is_some());
    let mut k = if system {
        let mut k = Kit::dynamic_for_cx(dark, cx);
        k.c.border_active = k.c.text_accent;
        k
    } else {
        brand_kit(dark, cx)
    };
    k.ty.body = TextStyle::new(15.0, 400.0).lh(22.0);
    k.ty.body_medium = TextStyle::new(15.0, 600.0).lh(22.0);
    k.ty.ui = TextStyle::new(14.0, 400.0).lh(20.0);
    k.ty.ui_medium = TextStyle::new(14.0, 600.0).lh(20.0);
    k.ty.small = TextStyle::new(12.0, 400.0).lh(16.0);
    k.ty.small_medium = TextStyle::new(12.0, 600.0).lh(16.0);
    k.radius.lg = 14.0;
    k.radius.xl = 18.0;
    k
}

fn brand_kit(dark: bool, cx: &Cx<State>) -> Kit {
    let link = rgb(if dark { "#5AA9FA" } else { "#1D6FD6" });
    let mut k = Kit::for_cx(dark, cx);
    let colors = if dark {
        [
            "#070D14", "#0F1A26", "#172536", "#213247", "#F5F8FB", "#96A8BC", "#63768C", "#F7991C",
            "#FFA933", "#233447", "#354B63", "#070D14",
        ]
    } else {
        [
            "#F5F7FA", "#FFFFFF", "#EAEFF5", "#DCE4EE", "#0E1724", "#556477", "#7D8C9F", "#E07B00",
            "#B95F00", "#D7DFE9", "#B9C6D6", "#FFFFFF",
        ]
    };
    let [base, layer, raised, selected, ink, muted, faint, accent, accent_ink, border, strong, on_accent] =
        colors.map(rgb);
    let c = &mut k.c;
    c.page = base;
    c.bg_base = base;
    c.bg_deep = base;
    c.layer_01 = layer;
    c.layer_02 = raised;
    c.layer_03 = selected;
    c.layer_04 = selected;
    c.bg_button_neutral = raised;
    c.bg_accent = accent;
    c.bg_contrast = accent;
    c.bg_icon_button_contrast = accent;
    c.knob = accent;
    c.submit_fg = on_accent;
    c.submit_icon = on_accent;
    c.text_base = ink;
    c.text_muted = muted;
    c.text_faint = faint;
    c.text_contrast = on_accent;
    c.text_accent = accent_ink;
    c.icon_base = ink;
    c.icon_muted = muted;
    c.icon_faint = faint;
    c.icon_accent = accent_ink;
    c.icon_contrast = on_accent;
    c.border_focus = link;
    c.border_muted = border;
    c.border_base = border;
    c.border_strong = strong;
    c.surface_base = layer;
    c.surface_raised = raised;
    c.surface_raised_base = raised;
    c.surface_raised_hover = selected;
    c.surface_weak = raised;
    c.surface_hover = selected;
    c.surface_float = layer;
    c.border_weak = border;
    c.border_hover = strong;
    c.border_active = link;
    c.text_strong = ink;
    c.text_weak = muted;
    c.icon_weaker = faint;
    c.std_border = border;
    c.std_text = ink;
    c.std_icon = muted;
    c.std_icon_strong = ink;
    k
}

pub fn heading(value: impl Into<String>, size: f32, k: &Kit) -> El {
    let tracking = if size >= 22.0 { -0.35 } else { -0.15 };
    text(value)
        .font(
            TextStyle::new(size, 700.0)
                .lh(size + 5.0)
                .tracking(tracking),
        )
        .color(k.c.text_base)
        .role("heading")
        .wrap()
}

pub fn body(value: impl Into<String>, k: &Kit) -> El {
    text(value).font(k.ty.body).color(k.c.text_muted).wrap()
}

pub fn eyebrow(value: impl Into<String>, k: &Kit) -> El {
    text(value)
        .font(TextStyle::new(11.0, 650.0).lh(15.0).tracking(0.6))
        .color(k.c.text_accent)
}

pub fn numbers(value: impl Into<String>, color: Color, size: f32) -> El {
    text(value)
        .font(TextStyle::new(size, 500.0).lh(size + 4.0))
        .font_features([(*b"tnum", 1)])
        .color(color)
}

/// Borderless elevated surface panel for settings groups and feature containers.
pub fn surface(k: &Kit) -> El {
    let panel = col()
        .w_full()
        .fill(k.c.layer_01)
        .radius(18.0)
        .continuous_corners();
    if k.dark {
        panel
    } else {
        panel.box_shadow(Shadow {
            x: 0.0,
            y: 2.0,
            blur: 10.0,
            spread: 0.0,
            color: Color::BLACK.alpha(0.05),
            inset: false,
        })
    }
}

/// A divider snapped to device pixels, so it shows between every row at every scale.
pub fn hairline(k: &Kit) -> El {
    rule(0.5, k.c.border_muted.alpha(if k.dark { 0.7 } else { 0.85 }))
        .w_full()
        .a11y_hidden()
}

fn deterministic_hue(book: &Book) -> f32 {
    match book.id.as_str() {
        "lantern" => 36.0,
        "wild" => 158.0,
        "atlas" => 24.0,
        "midnight" => 264.0,
        "paris" => 214.0,
        "silver" => 240.0,
        "moths" => 136.0,
        "map" => 48.0,
        "glass" => 192.0,
        "station" => 12.0,
        "margin" => 318.0,
        "rain" => 228.0,
        _ => {
            let hash = book
                .id
                .bytes()
                .chain(book.title.bytes())
                .fold(2166136261_u32, |hash, byte| {
                    (hash ^ u32::from(byte)).wrapping_mul(16777619)
                });
            let hues = [24.0, 42.0, 148.0, 194.0, 224.0, 266.0, 316.0, 352.0];
            hues[hash as usize % hues.len()]
        }
    }
}

fn extract_pixels_hue(pixels: &Pixels) -> Option<f32> {
    let (w, h) = pixels.size();
    if w == 0 || h == 0 {
        return None;
    }
    let sig = pixels.signature();
    if let Some(cached) = COVER_HUE_CACHE.with(|cache| {
        cache
            .borrow()
            .iter()
            .find(|(key, _)| *key == sig)
            .map(|(_, hue)| *hue)
    }) {
        return cached;
    }
    let hue = pixels.to_rgba().and_then(|(w, h, rgba)| {
        let total = (w as usize).saturating_mul(h as usize);
        if total == 0 || rgba.len() < total * 4 {
            return None;
        }
        let step = (total / 256).max(1);
        let (mut sum_a, mut sum_b, mut weight_sum) = (0.0_f32, 0.0_f32, 0.0_f32);
        let mut idx = 0;
        while idx < total {
            let off = idx * 4;
            let a = f32::from(rgba[off + 3]) / 255.0;
            if a > 0.5 {
                let c = Color {
                    r: f32::from(rgba[off]) / 255.0,
                    g: f32::from(rgba[off + 1]) / 255.0,
                    b: f32::from(rgba[off + 2]) / 255.0,
                    a: 1.0,
                };
                let [l, oa, ob, _] = c.to_oklab();
                let chroma = (oa * oa + ob * ob).sqrt();
                if chroma > 0.035 && (0.14..0.92).contains(&l) {
                    let w = chroma * chroma;
                    sum_a += oa * w;
                    sum_b += ob * w;
                    weight_sum += w;
                }
            }
            idx += step;
        }
        if weight_sum <= 1e-4 {
            return None;
        }
        let deg = (sum_b / weight_sum)
            .atan2(sum_a / weight_sum)
            .to_degrees()
            .rem_euclid(360.0);
        Some(deg)
    });
    COVER_HUE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= MAX_TINT_CACHE {
            cache.pop_front();
        }
        cache.push_back((sig, hue));
    });
    hue
}

pub fn book_hue(book: &Book, pixels: Option<&Pixels>) -> f32 {
    pixels
        .and_then(extract_pixels_hue)
        .unwrap_or_else(|| deterministic_hue(book))
}

/// Atmospheric top-to-bottom gradient pair for Book Detail hero and Continue Listening cards.
pub fn book_accent(book: &Book, pixels: Option<&Pixels>, k: &Kit) -> (Color, Color) {
    let hue = book_hue(book, pixels);
    if k.dark {
        (oklch(0.29, 0.078, hue), k.c.bg_base)
    } else {
        (oklch(0.90, 0.042, hue), k.c.bg_base)
    }
}

/// Rich full-bleed ambient gradient for the Now Playing sheet.
pub fn book_sheet_gradient(book: &Book, pixels: Option<&Pixels>, k: &Kit) -> (Color, Color) {
    let hue = book_hue(book, pixels);
    if k.dark {
        (oklch(0.32, 0.075, hue), k.c.bg_base)
    } else {
        (oklch(0.90, 0.045, hue), oklch(0.97, 0.010, hue))
    }
}

/// Card gradient for the Home "Continue listening" hero card.
pub fn book_hero_gradient(book: &Book, pixels: Option<&Pixels>, k: &Kit) -> (Color, Color) {
    let hue = book_hue(book, pixels);
    if k.dark {
        (oklch(0.24, 0.062, hue), k.c.layer_01)
    } else {
        (oklch(0.93, 0.036, hue), oklch(0.985, 0.010, hue))
    }
}

/// High-contrast rich button tint derived from the book's cover hue (white ink always contrasts).
pub fn book_button_tint(book: &Book, pixels: Option<&Pixels>, k: &Kit) -> Color {
    let hue = book_hue(book, pixels);
    if k.dark {
        oklch(0.54, 0.13, hue)
    } else {
        oklch(0.46, 0.135, hue)
    }
}

pub fn cover_shadow(size: f32, dark: bool) -> Shadow {
    if size >= 180.0 {
        Shadow {
            x: 0.0,
            y: 14.0,
            blur: 32.0,
            spread: 0.0,
            color: Color::BLACK.alpha(if dark { 0.44 } else { 0.22 }),
            inset: false,
        }
    } else if size >= 80.0 {
        Shadow {
            x: 0.0,
            y: 6.0,
            blur: 18.0,
            spread: 0.0,
            color: Color::BLACK.alpha(if dark { 0.36 } else { 0.14 }),
            inset: false,
        }
    } else {
        Shadow {
            x: 0.0,
            y: 2.0,
            blur: 8.0,
            spread: 0.0,
            color: Color::BLACK.alpha(if dark { 0.30 } else { 0.12 }),
            inset: false,
        }
    }
}

pub fn cover_art(book: &Book, pixels: Option<&Pixels>, size: f32, k: &Kit) -> El {
    cover(book, pixels, size, k, size >= 80.0)
}

/// Cover for grid cards: no drop shadow, since dozens of blurred shadows in a scrolling grid
/// cost every frame on phone GPUs.
pub fn cover_tile(book: &Book, pixels: Option<&Pixels>, size: f32, k: &Kit) -> El {
    cover(book, pixels, size, k, false)
}

fn cover(book: &Book, pixels: Option<&Pixels>, size: f32, k: &Kit, shadow: bool) -> El {
    let has_ready_pixels = pixels.is_some_and(|p| {
        let (w, h) = p.size();
        w > 0 && h > 0
    });
    let hue = deterministic_hue(book);
    let radius = (size * 0.075).clamp(6.0, 18.0);
    let rim = if k.dark {
        Color::WHITE.alpha(0.11)
    } else {
        Color::BLACK.alpha(0.08)
    };
    let fill = oklch(0.28, 0.06, hue);
    let outer = col()
        .key(format!("cover-art-{}", book.id))
        .size(size, size)
        .min_w(size)
        .radius(radius)
        .continuous_corners()
        .fill(fill)
        .a11y_hidden();
    let outer = if shadow {
        outer.box_shadow(cover_shadow(size, k.dark))
    } else {
        outer
    };

    let inner = if let Some(pixels) = pixels.filter(|_| has_ready_pixels) {
        col()
            .size(size, size)
            .radius(radius)
            .continuous_corners()
            .pixels_fit(pixels, SurfaceFit::Fill)
            .border(0.75, rim)
    } else {
        fallback_cover(book, hue, size, radius, rim)
    };

    outer.child(inner)
}

fn fallback_cover(book: &Book, hue: f32, size: f32, radius: f32, rim: Color) -> El {
    let top = oklch(0.41, 0.092, hue);
    let bottom = oklch(0.22, 0.070, (hue + 14.0) % 360.0);
    let accent = oklch(0.84, 0.085, (hue + 18.0) % 360.0);
    let ink = rgb("#F8F6F2");

    let spine = el()
        .absolute(0.0, 0.0)
        .w((size * 0.032).clamp(1.5, 4.5))
        .h_full()
        .fill(Color::WHITE.alpha(0.11));

    let shell = col()
        .size(size, size)
        .radius(radius)
        .continuous_corners()
        .clip_rounded(radius)
        .gradient(top, bottom)
        .border(0.75, rim);

    if size < 72.0 {
        let initials: String = book
            .title
            .split_whitespace()
            .take(2)
            .filter_map(|word| word.chars().next())
            .flat_map(char::to_uppercase)
            .collect();
        return shell.center().child(spine).child(
            text(initials)
                .font(TextStyle::new((size * 0.32).clamp(11.0, 20.0), 700.0))
                .color(ink),
        );
    }

    let pad = (size * 0.115).clamp(11.0, 26.0);
    let icon_size = (size * 0.085).clamp(11.0, 18.0);
    let title_ratio = if book.title.chars().count() > 26 {
        0.095
    } else if book.title.chars().count() > 16 {
        0.108
    } else {
        0.122
    };
    let title_size = (size * title_ratio).clamp(11.5, 26.0);
    let author_size = (size * 0.062).clamp(8.5, 12.5);

    shell
        .padding(pad)
        .gap((size * 0.03).clamp(3.0, 7.0))
        .child(spine)
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(icon(&hobel_icons::HEADPHONES, icon_size).color(accent.alpha(0.62)))
                .child(
                    el().w((size * 0.12).clamp(10.0, 24.0))
                        .h(1.5)
                        .radius(1.0)
                        .fill(accent.alpha(0.40)),
                ),
        )
        .child(el().grow(1.0))
        .child(
            text(book.title.clone())
                .w_full()
                .font(
                    TextStyle::new(title_size, 700.0)
                        .lh(title_size * 1.14)
                        .tracking(-0.2),
                )
                .color(ink)
                .wrap()
                .max_lines(3),
        )
        .child(
            text(book.author.to_uppercase())
                .w_full()
                .font(
                    TextStyle::new(author_size, 600.0)
                        .lh(author_size * 1.2)
                        .tracking(0.6),
                )
                .color(accent.alpha(0.84))
                .truncate(),
        )
}
