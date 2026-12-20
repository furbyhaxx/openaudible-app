#![forbid(unsafe_code)]

//! CBZ (ZIP) and CBR (RAR) comic archive reader with bounded extraction and natural page order.

use std::io::{Cursor, Read};
use std::sync::Arc;

use rar_reader::{Archive as RarArchive, Limits as RarLimits};
use zip::ZipArchive;

use super::{
    MAX_ARCHIVE_ENTRIES, MAX_ARCHIVE_UNPACKED_TOTAL, MAX_COMIC_PAGES, MAX_COMPRESSION_RATIO,
    MAX_ENTRY_BYTES, RATIO_CHECK_FLOOR, ReaderError, check_ratio, natural_cmp,
    sanitize_archive_path,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComicKind {
    Cbz,
    Cbr,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComicMetadata {
    pub title: Option<String>,
    pub series: Option<String>,
    pub writer: Option<String>,
    pub summary: Option<String>,
}

#[derive(Clone, Debug)]
struct PageEntry {
    archive_index: usize,
    name: String,
    packed_size: u64,
    unpacked_size: u64,
}

/// Parsed CBZ or CBR archive ready for on-demand bounded page extraction.
pub struct ComicDocument {
    kind: ComicKind,
    bytes: Arc<[u8]>,
    pages: Vec<PageEntry>,
    pub metadata: ComicMetadata,
}

impl ComicDocument {
    pub fn open(kind: ComicKind, bytes: Arc<[u8]>) -> Result<Self, ReaderError> {
        match kind {
            ComicKind::Cbz => Self::open_cbz(bytes),
            ComicKind::Cbr => Self::open_cbr(bytes),
        }
    }

    fn open_cbz(bytes: Arc<[u8]>) -> Result<Self, ReaderError> {
        let mut archive =
            ZipArchive::new(Cursor::new(bytes.as_ref())).map_err(|err| map_zip_error(err))?;
        let count = archive.len();
        if count > MAX_ARCHIVE_ENTRIES {
            return Err(ReaderError::ResourceLimit("too many archive entries"));
        }

        let mut pages = Vec::new();
        let mut comic_info_idx = None;
        for index in 0..count {
            let entry = archive.by_index_raw(index).map_err(map_zip_error)?;
            if entry.is_dir() {
                continue;
            }
            let Ok(raw_name) = entry.name() else {
                continue;
            };
            let Some(clean) = sanitize_archive_path(&raw_name) else {
                continue;
            };
            if is_ignored_entry(&clean) {
                continue;
            }
            if is_comic_info(&clean) && comic_info_idx.is_none() {
                comic_info_idx = Some(index);
                continue;
            }
            if is_comic_image(&clean) {
                check_ratio(entry.compressed_size(), entry.size())?;
                pages.push(PageEntry {
                    archive_index: index,
                    name: clean,
                    packed_size: entry.compressed_size(),
                    unpacked_size: entry.size(),
                });
            }
        }

        if pages.is_empty() {
            return Err(ReaderError::Empty("CBZ"));
        }
        if pages.len() > MAX_COMIC_PAGES {
            return Err(ReaderError::ResourceLimit("too many comic pages"));
        }
        pages.sort_by(|a, b| natural_cmp(&a.name, &b.name));

        let metadata = comic_info_idx
            .and_then(|idx| read_zip_entry_limited(&mut archive, idx, 1024 * 1024).ok())
            .and_then(|xml| parse_comic_info(&xml))
            .unwrap_or_default();

        Ok(Self {
            kind: ComicKind::Cbz,
            bytes,
            pages,
            metadata,
        })
    }

    fn open_cbr(bytes: Arc<[u8]>) -> Result<Self, ReaderError> {
        let archive = RarArchive::with_limits(Cursor::new(bytes.as_ref()), rar_limits())
            .map_err(map_rar_error)?;
        let entries = archive.entries();
        if entries.len() > MAX_ARCHIVE_ENTRIES {
            return Err(ReaderError::ResourceLimit("too many archive entries"));
        }

        let mut pages = Vec::new();
        let mut comic_info_idx = None;
        for (index, entry) in entries.iter().enumerate() {
            if !entry.is_file() {
                continue;
            }
            if entry.encrypted {
                return Err(ReaderError::Encrypted("CBR"));
            }
            let Ok(clean) = entry.sanitized_path() else {
                continue;
            };
            if is_ignored_entry(&clean) {
                continue;
            }
            if is_comic_info(&clean) && comic_info_idx.is_none() {
                comic_info_idx = Some(index);
                continue;
            }
            if is_comic_image(&clean) {
                check_ratio(entry.packed_size, entry.size)?;
                pages.push(PageEntry {
                    archive_index: index,
                    name: clean,
                    packed_size: entry.packed_size,
                    unpacked_size: entry.size,
                });
            }
        }

        if pages.is_empty() {
            return Err(ReaderError::Empty("CBR"));
        }
        if pages.len() > MAX_COMIC_PAGES {
            return Err(ReaderError::ResourceLimit("too many comic pages"));
        }
        pages.sort_by(|a, b| natural_cmp(&a.name, &b.name));

        let metadata = comic_info_idx
            .and_then(|idx| {
                let mut archive =
                    RarArchive::with_limits(Cursor::new(bytes.as_ref()), rar_limits()).ok()?;
                let mut out = Vec::new();
                archive
                    .extract(idx, &mut BoundedVecWriter::new(&mut out, 1024 * 1024))
                    .ok()?;
                parse_comic_info(&out)
            })
            .unwrap_or_default();

        Ok(Self {
            kind: ComicKind::Cbr,
            bytes,
            pages,
            metadata,
        })
    }

    pub fn kind(&self) -> ComicKind {
        self.kind
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn page_name(&self, index: usize) -> Option<&str> {
        self.pages.get(index).map(|p| p.name.as_str())
    }

    /// Extracts the encoded image bytes of `page_index` with strict size and bomb limits.
    pub fn read_page_bytes(&self, page_index: usize) -> Result<Vec<u8>, ReaderError> {
        let entry = self
            .pages
            .get(page_index)
            .ok_or_else(|| ReaderError::Corrupt("comic page out of range".into()))?;
        check_ratio(entry.packed_size, entry.unpacked_size)?;
        match self.kind {
            ComicKind::Cbz => {
                let mut archive =
                    ZipArchive::new(Cursor::new(self.bytes.as_ref())).map_err(map_zip_error)?;
                read_zip_entry_limited(&mut archive, entry.archive_index, MAX_ENTRY_BYTES)
            }
            ComicKind::Cbr => {
                let mut archive =
                    RarArchive::with_limits(Cursor::new(self.bytes.as_ref()), rar_limits())
                        .map_err(map_rar_error)?;
                let mut out = Vec::new();
                archive
                    .extract(
                        entry.archive_index,
                        &mut BoundedVecWriter::new(&mut out, MAX_ENTRY_BYTES),
                    )
                    .map_err(map_rar_error)?;
                Ok(out)
            }
        }
    }
}

fn rar_limits() -> RarLimits {
    let mut limits = RarLimits::default();
    limits.max_memory = 64 << 20;
    limits.max_entry_size = MAX_ENTRY_BYTES as u64;
    limits.max_total_size = MAX_ARCHIVE_UNPACKED_TOTAL;
    limits.max_ratio = MAX_COMPRESSION_RATIO;
    limits.ratio_floor = RATIO_CHECK_FLOOR;
    limits.max_entries = MAX_ARCHIVE_ENTRIES as u32;
    limits.max_volumes = 1;
    limits.sfx_search = 0;
    limits
}

pub(crate) fn read_zip_entry_limited(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    index: usize,
    limit: usize,
) -> Result<Vec<u8>, ReaderError> {
    let entry = archive.by_index(index).map_err(map_zip_error)?;
    check_ratio(entry.compressed_size(), entry.size())?;
    let mut out = Vec::new();
    let mut limited = entry.take(limit as u64 + 1);
    limited
        .read_to_end(&mut out)
        .map_err(|e| ReaderError::Corrupt(e.to_string()))?;
    if out.len() > limit {
        return Err(ReaderError::ResourceLimit("archive entry too large"));
    }
    Ok(out)
}

struct BoundedVecWriter<'a> {
    out: &'a mut Vec<u8>,
    limit: usize,
}

impl<'a> BoundedVecWriter<'a> {
    fn new(out: &'a mut Vec<u8>, limit: usize) -> Self {
        Self { out, limit }
    }
}

impl std::io::Write for BoundedVecWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.out.len().saturating_add(buf.len()) > self.limit {
            return Err(std::io::Error::new(
                std::io::ErrorKind::FileTooLarge,
                "archive entry exceeds maximum size",
            ));
        }
        self.out.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn map_zip_error(err: zip::result::ZipError) -> ReaderError {
    match err {
        zip::result::ZipError::UnsupportedArchive(msg) if msg.contains("encrypt") => {
            ReaderError::Encrypted("CBZ")
        }
        other => ReaderError::Corrupt(other.to_string()),
    }
}

fn map_rar_error(err: rar_reader::Error) -> ReaderError {
    match err {
        rar_reader::Error::Unsupported(rar_reader::Unsupported::EncryptedData)
        | rar_reader::Error::Unsupported(rar_reader::Unsupported::EncryptedHeaders) => {
            ReaderError::Encrypted("CBR")
        }
        rar_reader::Error::Limit(_) => ReaderError::ResourceLimit("RAR archive limit exceeded"),
        rar_reader::Error::NotRar => ReaderError::Corrupt("not a valid CBR/RAR archive".into()),
        other => ReaderError::Corrupt(other.to_string()),
    }
}

fn is_ignored_entry(path: &str) -> bool {
    path.starts_with("__MACOSX/")
        || path
            .split('/')
            .any(|seg| seg.starts_with('.') || seg.eq_ignore_ascii_case("thumbs.db"))
}

fn is_comic_info(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("ComicInfo.xml"))
}

pub(crate) fn is_comic_image(path: &str) -> bool {
    let Some((_, ext)) = path.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "avif"
    )
}

fn parse_comic_info(xml: &[u8]) -> Option<ComicMetadata> {
    let text = std::str::from_utf8(xml).ok()?;
    let doc = roxmltree::Document::parse(text).ok()?;
    let root = doc.root_element();
    let field = |name: &str| {
        root.children()
            .find(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case(name))
            .and_then(|n| n.text())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    Some(ComicMetadata {
        title: field("Title"),
        series: field("Series"),
        writer: field("Writer"),
        summary: field("Summary"),
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use zip::write::SimpleFileOptions;

    use super::*;

    fn make_cbz(entries: &[(&str, &[u8])]) -> Arc<[u8]> {
        let mut buf = Vec::new();
        {
            let mut w = zip::ZipWriter::new(Cursor::new(&mut buf));
            let opts = SimpleFileOptions::default();
            for (name, data) in entries {
                w.start_file(name, opts).unwrap();
                w.write_all(data).unwrap();
            }
            w.finish().unwrap();
        }
        Arc::from(buf)
    }

    #[test]
    fn cbz_sorts_pages_naturally_and_skips_traversal_and_macosx() {
        let bytes = make_cbz(&[
            ("__MACOSX/._page1.png", b"junk"),
            ("../escape.png", b"evil"),
            ("ch1/page10.png", b"ten"),
            ("ch1/page2.png", b"two"),
            ("ch1/page1.jpg", b"one"),
            (
                "ComicInfo.xml",
                b"<ComicInfo><Title>Issue One</Title><Writer>Jane</Writer></ComicInfo>",
            ),
        ]);
        let doc = ComicDocument::open(ComicKind::Cbz, bytes).unwrap();
        assert_eq!(doc.page_count(), 3);
        assert_eq!(doc.page_name(0), Some("ch1/page1.jpg"));
        assert_eq!(doc.page_name(1), Some("ch1/page2.png"));
        assert_eq!(doc.page_name(2), Some("ch1/page10.png"));
        assert_eq!(doc.read_page_bytes(1).unwrap(), b"two");
        assert_eq!(doc.metadata.title.as_deref(), Some("Issue One"));
        assert_eq!(doc.metadata.writer.as_deref(), Some("Jane"));
    }

    #[test]
    fn cbr_rejects_corrupt_data_cleanly() {
        let err = ComicDocument::open(ComicKind::Cbr, Arc::from(b"not-a-rar".as_slice()))
            .err()
            .unwrap();
        assert!(matches!(err, ReaderError::Corrupt(_)));
    }
}
