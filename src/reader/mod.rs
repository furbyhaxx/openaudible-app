#![forbid(unsafe_code)]

//! In-app ebook reader formats, safe resource bounds, and location encoding.
//!
//! Supports EPUB, PDF, CBZ, and CBR on Linux, Android, and WebAssembly (`wasm32`) with strict
//! memory, archive, and decompression bounds for untrusted files.

pub mod comic;
pub mod epub;
pub mod pdf;

#[cfg(not(target_arch = "wasm32"))]
pub mod cache;

use std::cmp::Ordering;
use std::fmt;

use hobel::ImageLimits;
use serde::{Deserialize, Serialize};

/// Maximum ebook file size accepted for local reads or server downloads (128 MiB).
pub const MAX_EBOOK_BYTES: usize = 128 * 1024 * 1024;
/// Maximum number of entries allowed in a ZIP or RAR archive.
pub const MAX_ARCHIVE_ENTRIES: usize = 4_096;
/// Maximum total unpacked bytes extracted from one archive across a session (256 MiB).
pub const MAX_ARCHIVE_UNPACKED_TOTAL: u64 = 256 * 1024 * 1024;
/// Maximum unpacked bytes for a single archive entry (32 MiB).
pub const MAX_ENTRY_BYTES: usize = 32 * 1024 * 1024;
/// Maximum compression ratio (`unpacked / packed`) for large archive entries (> 1 MiB).
pub const MAX_COMPRESSION_RATIO: u64 = 200;
/// Compression ratio check threshold: entries at or below 1 MiB are exempt from ratio checks.
pub const RATIO_CHECK_FLOOR: u64 = 1024 * 1024;

/// Maximum spine documents accepted in an EPUB.
pub const MAX_EPUB_SPINE_ITEMS: usize = 2_048;
/// Maximum XHTML document bytes parsed for a single EPUB spine item (8 MiB).
pub const MAX_EPUB_XHTML_BYTES: usize = 8 * 1024 * 1024;
/// Maximum blocks emitted for a single EPUB spine chapter.
pub const MAX_EPUB_BLOCKS_PER_CHAPTER: usize = 20_000;
/// Maximum XML nesting depth traversed when parsing EPUB XHTML.
pub const MAX_EPUB_XML_DEPTH: usize = 128;
/// Maximum embedded image bytes retained for a single EPUB chapter (24 MiB).
pub const MAX_EPUB_CHAPTER_IMAGE_BYTES: usize = 24 * 1024 * 1024;

/// Maximum comic pages indexed per CBZ/CBR archive.
pub const MAX_COMIC_PAGES: usize = 4_096;
/// Maximum pages accepted in a PDF document.
pub const MAX_PDF_PAGES: usize = 10_000;
/// Maximum side length in pixels when rasterizing a PDF page.
pub const MAX_PDF_RENDER_SIDE: u32 = 2_560;
/// Maximum total pixels when rasterizing a PDF page.
pub const MAX_PDF_RENDER_PIXELS: u64 = (MAX_PDF_RENDER_SIDE as u64) * (MAX_PDF_RENDER_SIDE as u64);

/// Maximum decoded image side for comic/EPUB illustrations.
pub const MAX_READER_IMAGE_SIDE: u32 = 4_096;
/// Maximum decoded pixels for comic/EPUB illustrations.
pub const MAX_READER_IMAGE_PIXELS: u64 =
    (MAX_READER_IMAGE_SIDE as u64) * (MAX_READER_IMAGE_SIDE as u64);
/// Maximum RGBA allocation for comic/EPUB illustrations (64 MiB).
pub const MAX_READER_IMAGE_ALLOC: u64 = 64 * 1024 * 1024;

/// Maximum decoded/rendered page images held in the active reader memory cache.
pub const MAX_PAGE_CACHE_ENTRIES: usize = 8;
/// Maximum decoded pixel bytes held in the active reader memory cache (48 MiB).
pub const MAX_PAGE_CACHE_BYTES: usize = 48 * 1024 * 1024;

/// Image limits enforced by Hobel when decoding comic pages and EPUB illustrations.
pub const READER_IMAGE_LIMITS: ImageLimits = ImageLimits::new()
    .with_max_side(MAX_READER_IMAGE_SIDE)
    .with_max_pixels(MAX_READER_IMAGE_PIXELS)
    .with_max_alloc(MAX_READER_IMAGE_ALLOC);

/// Normalized ebook format identifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EbookFormat {
    Epub,
    Pdf,
    Cbz,
    Cbr,
    Unsupported(String),
}

impl EbookFormat {
    /// Parses a format string or extension (`"epub"`, `".PDF"`, `"cbz"`, `"cbr"`, etc.).
    pub fn parse(raw: &str) -> Option<Self> {
        let norm = normalize_format_str(raw)?;
        Some(match norm.as_str() {
            "epub" => Self::Epub,
            "pdf" => Self::Pdf,
            "cbz" => Self::Cbz,
            "cbr" => Self::Cbr,
            _ => Self::Unsupported(norm),
        })
    }

    pub fn is_supported(&self) -> bool {
        !matches!(self, Self::Unsupported(_))
    }

    /// Uppercase short badge label (`"EPUB"`, `"PDF"`, `"CBZ"`, `"CBR"`, `"MOBI"`).
    pub fn label(&self) -> String {
        match self {
            Self::Epub => "EPUB".into(),
            Self::Pdf => "PDF".into(),
            Self::Cbz => "CBZ".into(),
            Self::Cbr => "CBR".into(),
            Self::Unsupported(ext) => ext.to_ascii_uppercase(),
        }
    }

    /// Normalized lowercase extension without leading dot.
    pub fn extension(&self) -> &str {
        match self {
            Self::Epub => "epub",
            Self::Pdf => "pdf",
            Self::Cbz => "cbz",
            Self::Cbr => "cbr",
            Self::Unsupported(ext) => ext.as_str(),
        }
    }

    pub fn is_paginated(&self) -> bool {
        matches!(self, Self::Pdf | Self::Cbz | Self::Cbr)
    }
}

/// Normalizes a format string or filename extension to lowercase without a leading dot.
pub fn normalize_format_str(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches('.').to_ascii_lowercase();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

/// Returns `true` if `ext` is an ebook format recognized by OpenAudible (supported or known
/// unsupported ebook extension for clean annotation).
pub fn is_recognized_ebook_ext(ext: &str) -> bool {
    matches!(
        ext.trim()
            .trim_start_matches('.')
            .to_ascii_lowercase()
            .as_str(),
        "epub" | "pdf" | "cbz" | "cbr" | "mobi" | "azw" | "azw3" | "kfx" | "fb2" | "djvu"
    )
}

/// Reader preference theme independent of or following the app theme.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum ReaderTheme {
    #[default]
    System,
    Paper,
    Sepia,
    Night,
}

impl ReaderTheme {
    pub const ALL: [Self; 4] = [Self::System, Self::Paper, Self::Sepia, Self::Night];

    pub fn index(self) -> usize {
        match self {
            Self::System => 0,
            Self::Paper => 1,
            Self::Sepia => 2,
            Self::Night => 3,
        }
    }
}

/// Persisted reader typography and appearance settings.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct ReaderPrefs {
    pub font_scale: f32,
    pub theme: ReaderTheme,
}

impl Default for ReaderPrefs {
    fn default() -> Self {
        Self {
            font_scale: 1.0,
            theme: ReaderTheme::System,
        }
    }
}

/// Errors produced when opening, parsing, or rendering an ebook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReaderError {
    UnsupportedFormat(String),
    TooLarge { limit: usize },
    ResourceLimit(&'static str),
    Encrypted(&'static str),
    Corrupt(String),
    Empty(&'static str),
    PermissionDenied,
    SignInRequired,
    NotAvailableOffline,
    Io(String),
}

impl fmt::Display for ReaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedFormat(fmt) => write!(f, "Unsupported ebook format: {fmt}"),
            Self::TooLarge { limit } => {
                write!(
                    f,
                    "This ebook exceeds the {} limit.",
                    crate::model::fmt_bytes(*limit as u64)
                )
            }
            Self::ResourceLimit(what) => write!(f, "Ebook safety limit exceeded: {what}"),
            Self::Encrypted(what) => write!(f, "Encrypted {what} files are not supported."),
            Self::Corrupt(detail) => write!(f, "Could not open ebook: {detail}"),
            Self::Empty(what) => write!(f, "This {what} has no readable pages."),
            Self::PermissionDenied => {
                write!(f, "You do not have permission to open this ebook.")
            }
            Self::SignInRequired => write!(f, "Sign in to this server to read."),
            Self::NotAvailableOffline => {
                write!(f, "Connect to the internet to open this ebook.")
            }
            Self::Io(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for ReaderError {}

impl ReaderError {
    pub fn user_message(&self) -> String {
        match self {
            Self::UnsupportedFormat(fmt) => {
                crate::tf!("reader.err_unsupported", "format" => fmt.to_ascii_uppercase())
            }
            Self::TooLarge { limit } => crate::tf!(
                "reader.err_too_large",
                "limit" => crate::model::fmt_bytes(*limit as u64)
            ),
            Self::ResourceLimit(what) => {
                crate::tf!("reader.err_resource_limit", "detail" => *what)
            }
            Self::Encrypted(_) => crate::t!("reader.err_encrypted").into(),
            Self::Corrupt(detail) => {
                crate::tf!("reader.err_corrupt", "detail" => detail.as_str())
            }
            Self::Empty(_) => crate::t!("reader.err_empty").into(),
            Self::PermissionDenied => crate::t!("reader.err_permission").into(),
            Self::SignInRequired => crate::t!("reader.err_sign_in").into(),
            Self::NotAvailableOffline => crate::t!("reader.err_offline").into(),
            Self::Io(msg) => msg.clone(),
        }
    }
}

/// One entry in a book's table of contents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TocEntry {
    pub title: String,
    pub target: TocTarget,
    pub depth: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TocTarget {
    Epub {
        spine_index: usize,
        anchor: Option<String>,
    },
    Page(usize),
}

/// Sanitizes a relative path inside a ZIP/RAR/EPUB archive, rejecting traversal (`..`),
/// absolute paths, drive prefixes, and NUL bytes.
pub fn sanitize_archive_path(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.contains('\0') {
        return None;
    }
    let trimmed = raw.split(['#', '?']).next().unwrap_or("");
    let normalized = trimmed.replace('\\', "/");
    if normalized.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return None;
        }
        if parts.is_empty() && seg.as_bytes().get(1) == Some(&b':') {
            return None;
        }
        parts.push(seg);
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Resolves a relative reference `href` against `base_file` inside an archive, rejecting any
/// path that escapes the archive root (`..` past root, absolute paths, schemes, NUL bytes).
pub fn resolve_relative_path(base_file: &str, href: &str) -> Option<String> {
    let href = href.trim();
    if href.is_empty() || href.contains('\0') {
        return None;
    }
    let path_part = href.split(['#', '?']).next().unwrap_or("");
    if path_part.is_empty() {
        return sanitize_archive_path(base_file);
    }
    if path_part.starts_with('/')
        || path_part.contains("://")
        || path_part.starts_with("data:")
        || path_part.starts_with("mailto:")
    {
        return None;
    }
    let decoded = percent_decode(path_part);
    let mut parts: Vec<String> = Vec::new();
    if let Some((parent, _)) = base_file.replace('\\', "/").rsplit_once('/') {
        for seg in parent.split('/') {
            if !seg.is_empty() && seg != "." && seg != ".." {
                parts.push(seg.to_owned());
            }
        }
    }
    for seg in decoded.replace('\\', "/").split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            parts.pop()?;
            continue;
        }
        if parts.is_empty() && seg.as_bytes().get(1) == Some(&b':') {
            return None;
        }
        parts.push(seg.to_owned());
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Natural numeric sort order for archive page names (`page2.png` < `page10.png`).
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut ia, mut ib) = (0usize, 0usize);
    let (ba, bb) = (a.as_bytes(), b.as_bytes());
    while ia < ba.len() && ib < bb.len() {
        if ba[ia].is_ascii_digit() && bb[ib].is_ascii_digit() {
            let mut ea = ia;
            while ea < ba.len() && ba[ea].is_ascii_digit() {
                ea += 1;
            }
            let mut eb = ib;
            while eb < bb.len() && bb[eb].is_ascii_digit() {
                eb += 1;
            }
            let na = &ba[ia..ea];
            let nb = &bb[ib..eb];
            let trimmed_a = skip_leading_zeros(na);
            let trimmed_b = skip_leading_zeros(nb);
            let ord = trimmed_a
                .len()
                .cmp(&trimmed_b.len())
                .then_with(|| trimmed_a.cmp(trimmed_b))
                .then_with(|| na.len().cmp(&nb.len()));
            if ord != Ordering::Equal {
                return ord;
            }
            ia = ea;
            ib = eb;
        } else {
            let ca = ba[ia].to_ascii_lowercase();
            let cb = bb[ib].to_ascii_lowercase();
            let ord = ca.cmp(&cb).then_with(|| ba[ia].cmp(&bb[ib]));
            if ord != Ordering::Equal {
                return ord;
            }
            ia += 1;
            ib += 1;
        }
    }
    ba.len().cmp(&bb.len())
}

fn skip_leading_zeros(digits: &[u8]) -> &[u8] {
    let first_nz = digits
        .iter()
        .position(|&b| b != b'0')
        .unwrap_or(digits.len());
    &digits[first_nz..]
}

/// Formats an EPUB position `(spine_index, block_index)` as a standard EPUB CFI accepted by
/// Audiobookshelf (`epubcfi(/6/<spine_step>!/4/<block_step>/1:0)`).
pub fn format_epub_cfi(spine_index: usize, block_index: usize) -> String {
    let spine_step = (spine_index.saturating_add(1)).saturating_mul(2);
    let block_step = (block_index.saturating_add(1)).saturating_mul(2);
    format!("epubcfi(/6/{spine_step}!/4/{block_step}/1:0)")
}

/// Parses an EPUB CFI (`epubcfi(/6/4!/4/6/1:0)` or `epubcfi(/6/4!/...)`) into a 0-based
/// `(spine_index, block_index)`.
pub fn parse_epub_cfi(cfi: &str) -> Option<(usize, usize)> {
    let inner = cfi.trim().strip_prefix("epubcfi(")?.strip_suffix(')')?;
    let (pkg_path, doc_path) = inner.split_once('!').unwrap_or((inner, ""));
    let spine_step = pkg_path
        .split('/')
        .filter(|s| !s.is_empty())
        .nth(1)?
        .split(['[', ':'])
        .next()?
        .parse::<usize>()
        .ok()?;
    if spine_step < 2 {
        return None;
    }
    let spine_index = (spine_step / 2).saturating_sub(1);
    let block_step = doc_path
        .split('/')
        .filter(|s| !s.is_empty())
        .nth(1)
        .and_then(|s| s.split(['[', ':']).next())
        .and_then(|s| s.parse::<usize>().ok());
    let block_index = block_step
        .filter(|&step| step >= 2)
        .map_or(0, |step| (step / 2).saturating_sub(1));
    Some((spine_index, block_index))
}

/// Parses a paginated `ebook_location` (1-based integer string) or falls back to `progress`
/// (`0.0..=1.0`), returning a 0-based page index clamped to `0..total_pages`.
pub fn resolve_page_index(location: Option<&str>, progress: f64, total_pages: usize) -> usize {
    if total_pages == 0 {
        return 0;
    }
    if let Some(loc) = location
        && let Ok(page_one_based) = loc.trim().parse::<usize>()
        && page_one_based >= 1
    {
        return (page_one_based - 1).min(total_pages - 1);
    }
    if progress.is_finite() && progress > 0.0 {
        let clamped = progress.clamp(0.0, 1.0);
        let idx = (clamped * (total_pages.saturating_sub(1)) as f64).round() as usize;
        return idx.min(total_pages - 1);
    }
    0
}

/// Computes normalized reading progress `0.0..=1.0` for a 0-based page index.
pub fn page_progress(page_index: usize, total_pages: usize) -> f64 {
    if total_pages <= 1 {
        if total_pages == 1 { 1.0 } else { 0.0 }
    } else {
        (page_index.min(total_pages - 1) as f64 / (total_pages - 1) as f64).clamp(0.0, 1.0)
    }
}

/// Checks if a compression ratio exceeds [`MAX_COMPRESSION_RATIO`] for entries above
/// [`RATIO_CHECK_FLOOR`].
pub(crate) fn check_ratio(packed: u64, unpacked: u64) -> Result<(), ReaderError> {
    if unpacked > MAX_ENTRY_BYTES as u64 {
        return Err(ReaderError::ResourceLimit("archive entry too large"));
    }
    if unpacked > RATIO_CHECK_FLOOR {
        let ratio = unpacked / packed.max(1);
        if ratio > MAX_COMPRESSION_RATIO {
            return Err(ReaderError::ResourceLimit("compression ratio too high"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_and_resolve_block_zip_slip_and_traversal() {
        assert_eq!(
            sanitize_archive_path("OEBPS/ch1.xhtml"),
            Some("OEBPS/ch1.xhtml".into())
        );
        assert_eq!(
            sanitize_archive_path("OEBPS\\ch1.xhtml#p2"),
            Some("OEBPS/ch1.xhtml".into())
        );
        assert_eq!(sanitize_archive_path("/etc/passwd"), None);
        assert_eq!(sanitize_archive_path("../secret.txt"), None);
        assert_eq!(sanitize_archive_path("a/../../secret.txt"), None);
        assert_eq!(sanitize_archive_path("C:foo.txt"), None);
        assert_eq!(sanitize_archive_path("foo\0bar"), None);

        assert_eq!(
            resolve_relative_path("OEBPS/Text/ch1.xhtml", "../Images/fig%201.png#top"),
            Some("OEBPS/Images/fig 1.png".into())
        );
        assert_eq!(
            resolve_relative_path("OEBPS/ch1.xhtml", "../../etc/passwd"),
            None
        );
        assert_eq!(
            resolve_relative_path("OEBPS/ch1.xhtml", "https://example.com/x.png"),
            None
        );
    }

    #[test]
    fn natural_sort_orders_comic_pages_numerically() {
        let mut names = vec!["page10.jpg", "page2.jpg", "page1.jpg", "page02.jpg"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            vec!["page1.jpg", "page2.jpg", "page02.jpg", "page10.jpg"]
        );
    }

    #[test]
    fn epub_cfi_roundtrip_and_external_cfi_parse() {
        let cfi = format_epub_cfi(3, 7);
        assert_eq!(cfi, "epubcfi(/6/8!/4/16/1:0)");
        assert_eq!(parse_epub_cfi(&cfi), Some((3, 7)));
        assert_eq!(
            parse_epub_cfi("epubcfi(/6/14[chap3]!/4/2/12:4)"),
            Some((6, 0))
        );
        assert_eq!(parse_epub_cfi("invalid"), None);
    }

    #[test]
    fn page_location_prefers_explicit_page_over_fraction() {
        assert_eq!(resolve_page_index(Some("12"), 0.1, 50), 11);
        assert_eq!(resolve_page_index(Some("999"), 0.1, 50), 49);
        assert_eq!(resolve_page_index(None, 0.5, 11), 5);
        assert_eq!(resolve_page_index(Some("bad"), 0.0, 10), 0);
    }
}
