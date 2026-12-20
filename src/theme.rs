use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use hobel::{
    Color, Cx, El, Pixels, Shadow, SurfaceFit, TextStyle, col, el, icon, oklch, row, rule, text,
};
use hobel_kit::Kit;

use crate::State;
use crate::model::Book;
#[cfg(not(target_os = "android"))]
use crate::state::ThemeMode;

const MAX_TINT_CACHE: usize = 24;

thread_local! {
    static COVER_HUE_CACHE: RefCell<VecDeque<((u64, u64), Option<f32>)>> =
        const { RefCell::new(VecDeque::new()) };
    static SOLID_SURFACES: Cell<bool> = const { Cell::new(false) };
    static TEXT_SCALE: Cell<f32> = const { Cell::new(1.0) };
}

fn rgb(value: &str) -> Color {
    hobel::color::hex(value).expect("design color")
}

/// The platform text size as a type scale: finite, within what the layouts are tested for,
/// and exactly `1.0` at the default size.
pub fn text_scale(platform: f32) -> f32 {
    if !platform.is_finite() {
        return 1.0;
    }
    let scale = (platform.clamp(0.85, 2.0) * 100.0).round() / 100.0;
    if (scale - 1.0).abs() < 0.005 {
        1.0
    } else {
        scale
    }
}

/// How much the platform text size grows a style of `size` points: fully up to 16, and from 28
/// on no more than 1.3 times, as Android's nonlinear font scaling does, so large titles stay on
/// screen at the largest setting.
fn size_factor(size: f32, scale: f32) -> f32 {
    let cap = scale.min(1.3);
    scale + (cap - scale) * ((size - 16.0) / 12.0).clamp(0.0, 1.0)
}

/// Text style at the platform text size. Every text size in the app comes from here, so the
/// whole interface follows the system setting.
#[allow(clippy::disallowed_methods)]
pub fn ts(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size * size_factor(size, TEXT_SCALE.get()), weight)
}

/// One line cut with an ellipsis at the normal text size; up to three wrapped lines once the
/// platform text size is enlarged, so the words stay readable.
pub trait Reflow {
    fn reflow(self) -> Self;
}

impl Reflow for El {
    fn reflow(self) -> Self {
        if TEXT_SCALE.get() > 1.0 {
            self.wrap().max_lines(3)
        } else {
            self.truncate()
        }
    }
}

/// A hobel-kit text style at the platform text size.
fn scaled(mut style: TextStyle) -> TextStyle {
    let factor = size_factor(style.size, TEXT_SCALE.get());
    style.size *= factor;
    style.line_height *= factor;
    style
}

/// Line height that grows with the platform text size.
pub trait Leading {
    fn leading(self, points: f32) -> Self;
}

impl Leading for TextStyle {
    #[allow(clippy::disallowed_methods)]
    fn leading(self, points: f32) -> Self {
        self.lh(points * size_factor(points / 1.25, TEXT_SCALE.get()))
    }
}

/// WCAG contrast ratio between two opaque colors.
pub fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (a.luminance(), b.luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn worst_contrast(color: Color, grounds: &[Color]) -> f32 {
    grounds.iter().fold(f32::MAX, |worst, ground| {
        worst.min(contrast(color, *ground))
    })
}

/// `color` moved along lightness, keeping its hue, until it reaches `min` against every ground.
fn legible(color: Color, grounds: &[Color], min: f32) -> Color {
    if worst_contrast(color, grounds) >= min {
        return color;
    }
    let mean = grounds.iter().map(|g| g.luminance()).sum::<f32>() / grounds.len() as f32;
    let lighten = mean < 0.179;
    let [l, a, b, alpha] = color.to_oklab();
    let mut best = color;
    for step in 1..=100 {
        let shift = step as f32 * 0.01;
        let l = if lighten { l + shift } else { l - shift }.clamp(0.0, 1.0);
        best = Color::from_oklab([l, a, b, alpha]);
        if worst_contrast(best, grounds) >= min {
            break;
        }
    }
    best
}

/// Text or icon color for a filled surface: keeps `color` when it reads, else the better of
/// white and black.
fn on_fill(color: Color, fill: Color, min: f32) -> Color {
    if contrast(color, fill) >= min {
        return color;
    }
    if contrast(Color::WHITE, fill) >= contrast(Color::BLACK, fill) {
        Color::WHITE
    } else {
        Color::BLACK
    }
}

/// Raises every text, icon, edge and fill pair of the palette to the contrast WCAG asks for
/// (4.5:1 text, 3:1 essential graphics; 7:1 and 4.5:1 when the system asks for more contrast;
/// the accent fill stays at 3:1 so its label can reach 7:1).
fn ensure_contrast(k: &mut Kit, increased: bool) {
    let (text, graphic) = if increased { (7.0, 4.5) } else { (4.5, 3.0) };
    let c = &mut k.c;
    let grounds = [c.bg_base, c.layer_01, c.layer_02];
    for color in [
        &mut c.text_muted,
        &mut c.text_weak,
        &mut c.text_faint,
        &mut c.text_accent,
    ] {
        *color = legible(*color, &grounds, text);
    }
    for color in [
        &mut c.icon_muted,
        &mut c.icon_faint,
        &mut c.icon_weaker,
        &mut c.icon_accent,
        &mut c.border_strong,
        &mut c.border_focus,
        &mut c.std_border,
    ] {
        *color = legible(*color, &grounds, graphic);
    }
    // The accent fill stands 3:1 off the page and moves away from its label until that reads.
    c.bg_accent = legible(c.bg_accent, &grounds, 3.0);
    for label in [c.submit_fg, Color::WHITE, Color::BLACK] {
        let fill = legible(c.bg_accent, &[label], text);
        if worst_contrast(fill, &grounds) >= 3.0 && contrast(label, fill) >= text {
            c.bg_accent = fill;
            c.submit_fg = label;
            c.submit_icon = label;
            c.text_contrast = label;
            c.icon_contrast = label;
            break;
        }
    }
    c.bg_contrast = c.bg_accent;
    c.bg_icon_button_contrast = c.bg_accent;
    c.knob = c.bg_accent;
    c.text_contrast = on_fill(c.text_contrast, c.bg_contrast, text);
    c.icon_contrast = on_fill(c.icon_contrast, c.bg_icon_button_contrast, text);
    c.submit_fg = on_fill(c.submit_fg, c.bg_accent, text);
    c.submit_icon = on_fill(c.submit_icon, c.bg_accent, text);
}

/// Whether translucent gradients and tints must give way to opaque semantic surfaces.
fn solid_surfaces() -> bool {
    SOLID_SURFACES.get()
}

#[cfg(not(target_os = "android"))]
/// The native window scheme for a theme choice.
pub fn window_scheme(mode: ThemeMode) -> hobel::ColorScheme {
    match mode {
        ThemeMode::System => hobel::ColorScheme::System,
        ThemeMode::Dark => hobel::ColorScheme::Dark,
        ThemeMode::Light => hobel::ColorScheme::Light,
    }
}

/// `translucent` over art, or the opaque `solid` when the system asks for reduced transparency
/// or more contrast.
pub fn glass(translucent: Color, solid: Color) -> Color {
    if solid_surfaces() { solid } else { translucent }
}

/// Ground for the status and navigation bar insets when the system draws their icons for a
/// theme other than the app's: the icons follow the system theme, so the insets take the ground
/// those icons were drawn for. None when icons and app agree or the platform has no such bars.
pub fn system_bar_ground(has_bars: bool, system_dark: bool, app_dark: bool) -> Option<Color> {
    (has_bars && system_dark != app_dark)
        .then(|| rgb(if system_dark { "#070D14" } else { "#F5F7FA" }))
}

/// Covers the top and bottom system-bar insets of `content` with `ground`.
pub fn guard_system_bars(content: El, [top, _, bottom, _]: [f32; 4], ground: Option<Color>) -> El {
    let Some(ground) = ground else { return content };
    let band = |key: &'static str, height: f32| row().key(key).h(height).fill(ground).a11y_hidden();
    col()
        .key("system-bar-guard")
        .w_full()
        .h_full()
        .child(content)
        .child(band("system-bar-top", top).pin(Some(0.0), Some(0.0), Some(0.0), None))
        .child(band("system-bar-bottom", bottom).pin(Some(0.0), None, Some(0.0), Some(0.0)))
}

pub fn kit(s: &State, cx: &Cx<State>) -> Kit {
    let dark = s.theme_mode.dark(cx.env().system_dark);
    let forced = cx.system_contrast().is_some();
    let increased = cx.system_increased_contrast();
    SOLID_SURFACES.set(forced || increased || cx.system_reduced_transparency());
    TEXT_SCALE.set(text_scale(cx.system_text_scale()));
    let system =
        forced || (s.wallpaper_colors && cx.dynamic_palette_for_appearance(dark).is_some());
    let mut k = if system {
        let mut k = Kit::dynamic_for_cx(dark, cx);
        k.c.border_active = k.c.text_accent;
        k
    } else {
        brand_kit(dark, cx)
    };
    if !forced {
        ensure_contrast(&mut k, increased);
    }
    k.ty.body = ts(15.0, 400.0).leading(22.0);
    k.ty.body_medium = ts(15.0, 600.0).leading(22.0);
    k.ty.ui = ts(14.0, 400.0).leading(20.0);
    k.ty.ui_medium = ts(14.0, 600.0).leading(20.0);
    k.ty.small = ts(12.0, 400.0).leading(16.0);
    k.ty.small_medium = ts(12.0, 600.0).leading(16.0);
    for style in [
        &mut k.ty.ui_compact,
        &mut k.ty.text_small,
        &mut k.ty.text_small_medium,
        &mut k.ty.text_xsmall,
        &mut k.ty.text_xsmall_medium,
        &mut k.ty.mono,
    ] {
        *style = scaled(*style);
    }
    k.radius.lg = 14.0;
    k.radius.xl = 18.0;
    k
}

fn brand_kit(dark: bool, cx: &Cx<State>) -> Kit {
    let link = rgb(if dark { "#5AA9FA" } else { "#1D6FD6" });
    let mut k = Kit::for_cx(dark, cx);
    let colors = if dark {
        [
            "#070D14", "#0F1A26", "#172536", "#213247", "#F5F8FB", "#96A8BC", "#7F92A8", "#F7991C",
            "#FFA933", "#233447", "#6C7F95", "#070D14",
        ]
    } else {
        [
            "#F5F7FA", "#FFFFFF", "#EAEFF5", "#DCE4EE", "#0E1724", "#556477", "#5E6E82", "#D46E00",
            "#954B00", "#D7DFE9", "#728295", "#0E1724",
        ]
    };
    let [
        base,
        layer,
        raised,
        selected,
        ink,
        muted,
        faint,
        accent,
        accent_ink,
        border,
        strong,
        on_accent,
    ] = colors.map(rgb);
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
    c.std_border = strong;
    c.std_text = ink;
    c.std_icon = muted;
    c.std_icon_strong = ink;
    k
}

pub fn heading(value: impl Into<String>, size: f32, k: &Kit) -> El {
    let tracking = if size >= 22.0 { -0.35 } else { -0.15 };
    text(value)
        .font(ts(size, 700.0).leading(size + 5.0).tracking(tracking))
        .color(k.c.text_base)
        .role("heading")
        .wrap()
}

pub fn body(value: impl Into<String>, k: &Kit) -> El {
    text(value).font(k.ty.body).color(k.c.text_muted).wrap()
}

pub fn eyebrow(value: impl Into<String>, k: &Kit) -> El {
    text(value)
        .font(ts(11.0, 650.0).leading(15.0).tracking(0.6))
        .color(k.c.text_accent)
}

pub fn numbers(value: impl Into<String>, color: Color, size: f32) -> El {
    text(value)
        .font(ts(size, 500.0).leading(size + 4.0))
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

/// A cover-tinted ground that keeps the faintest text readable.
fn art_ground(tint: Color, k: &Kit) -> Color {
    legible(tint, &[k.c.text_faint], 4.5)
}

/// Atmospheric top-to-bottom gradient pair for Book Detail hero and Continue Listening cards.
/// Plain surfaces when the system asks for solid or high-contrast rendering.
pub fn book_accent(book: &Book, pixels: Option<&Pixels>, k: &Kit) -> (Color, Color) {
    if solid_surfaces() {
        return (k.c.bg_base, k.c.bg_base);
    }
    let hue = book_hue(book, pixels);
    if k.dark {
        (art_ground(oklch(0.29, 0.078, hue), k), k.c.bg_base)
    } else {
        (art_ground(oklch(0.90, 0.042, hue), k), k.c.bg_base)
    }
}

/// Rich full-bleed ambient gradient for the Now Playing sheet.
pub fn book_sheet_gradient(book: &Book, pixels: Option<&Pixels>, k: &Kit) -> (Color, Color) {
    if solid_surfaces() {
        return (k.c.bg_base, k.c.bg_base);
    }
    let hue = book_hue(book, pixels);
    if k.dark {
        (art_ground(oklch(0.32, 0.075, hue), k), k.c.bg_base)
    } else {
        (
            art_ground(oklch(0.90, 0.045, hue), k),
            art_ground(oklch(0.97, 0.010, hue), k),
        )
    }
}

/// Card gradient for the Home "Continue listening" hero card.
pub fn book_hero_gradient(book: &Book, pixels: Option<&Pixels>, k: &Kit) -> (Color, Color) {
    if solid_surfaces() {
        return (k.c.layer_01, k.c.layer_01);
    }
    let hue = book_hue(book, pixels);
    if k.dark {
        (art_ground(oklch(0.24, 0.062, hue), k), k.c.layer_01)
    } else {
        (
            art_ground(oklch(0.93, 0.036, hue), k),
            art_ground(oklch(0.985, 0.010, hue), k),
        )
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

#[allow(clippy::disallowed_methods)]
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

#[cfg(test)]
mod tests;
