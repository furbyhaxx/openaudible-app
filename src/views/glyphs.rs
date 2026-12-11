use hobel::Icon;

/// Filled play triangle. Lucide's play is a stroke outline, so on a filled
/// state button the button colour shows through the glyph.
pub static PLAY: Icon = Icon {
    name: "oa-play-filled",
    view: 24.0,
    body: r#"<path d="M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z" fill="currentColor" transform="translate(0.8 0)"/>"#,
};

/// Filled pause bars. The outline rects otherwise read as the button fill.
pub static PAUSE: Icon = Icon {
    name: "oa-pause-filled",
    view: 24.0,
    body: r#"<rect x="5" y="3" width="5" height="18" rx="1.15" fill="currentColor"/><rect x="14" y="3" width="5" height="18" rx="1.15" fill="currentColor"/>"#,
};
