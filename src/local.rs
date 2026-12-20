//! Scan and inspect desktop or Android audiobook folders on a worker thread.

#![forbid(unsafe_code)]

use hobel::{FileHandle, FolderHandle};
use serde::{Deserialize, Serialize};

#[cfg(not(target_arch = "wasm32"))]
mod asf;
#[cfg(not(target_arch = "wasm32"))]
mod layout;
#[cfg(not(target_arch = "wasm32"))]
mod mp4_chapters;
#[cfg(not(target_arch = "wasm32"))]
mod probe;
#[cfg(not(target_arch = "wasm32"))]
mod scan;
#[cfg(not(target_arch = "wasm32"))]
mod sidecar;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
#[cfg(not(target_arch = "wasm32"))]
mod timeline;

/// How audio files are divided into books.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum GroupingMode {
    /// Recognize book sidecars, multipart volumes and separate episodes.
    #[default]
    Auto,
    /// Treat each audio file as a separate book.
    PerFile,
    /// Treat each non-root directory's direct audio files as one book.
    PerDirectory,
}

/// A configured path-backed local library.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LocalSourceConfig {
    /// Persistent identity of this source, independent of its display name.
    pub id: String,
    /// Display name of the library.
    pub name: String,
    /// Path to its root directory.
    pub path: String,
    /// How files in the library are grouped.
    pub grouping: GroupingMode,
    /// Whether scanning this source is enabled.
    pub enabled: bool,
}

/// One playable audio file in a scanned book.
#[derive(Clone, Debug)]
pub struct LocalTrack {
    /// Native file path, or library-relative display path for a document provider.
    pub path: String,
    /// Persistent Android SAF `content://` URI, if opened from a document provider.
    pub uri: Option<String>,
    /// Tagged track title or cleaned filename.
    pub title: String,
    /// Start time within the book, in seconds.
    pub start_offset: f64,
    /// Track length in seconds, or zero if unknown.
    pub duration: f64,
    /// File byte size at scan time (for incremental change detection).
    pub file_size: Option<u64>,
    /// File modification timestamp in Unix milliseconds at scan time.
    pub modified_ms: Option<u64>,
    /// `Some(false)` after a probe opened the file and found no audio.
    /// `None` means the file has not been judged yet.
    pub playable: Option<bool>,
    #[cfg(not(target_arch = "wasm32"))]
    handle: FileHandle,
}

impl LocalTrack {
    /// Reconstructs a `LocalTrack` from the persisted library database.
    pub fn from_persisted(
        path: String,
        uri: Option<String>,
        title: String,
        start_offset: f64,
        duration: f64,
        file_size: Option<u64>,
        modified_ms: Option<u64>,
        playable: Option<bool>,
    ) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let handle = uri
            .as_deref()
            .and_then(|u| {
                let name = std::path::Path::new(&path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&path);
                FileHandle::from_uri(name, u)
            })
            .unwrap_or_else(|| FileHandle::from_path(&path));
        Self {
            path,
            uri,
            title,
            start_offset,
            duration,
            file_size,
            modified_ms,
            playable,
            #[cfg(not(target_arch = "wasm32"))]
            handle,
        }
    }

    /// Returns the file to open for playback, including provider-backed files with no OS path.
    pub fn file_handle(&self) -> FileHandle {
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(uri) = &self.uri
                && self.handle.uri().is_none()
                && let Some(reopened) = FileHandle::from_uri(self.handle.name(), uri)
            {
                return reopened;
            }
            self.handle.clone()
        }
        #[cfg(target_arch = "wasm32")]
        FileHandle::from_path(&self.path)
    }
}

/// An ebook file (companion text or standalone ebook) discovered in a local folder.
#[derive(Clone, Debug)]
pub struct LocalEbook {
    /// Native file path, or library-relative display path for a document provider.
    pub path: String,
    /// Persistent Android SAF `content://` URI, if opened from a document provider.
    pub uri: Option<String>,
    /// Normalized lowercase format extension (`"epub"`, `"pdf"`, `"cbz"`, `"cbr"`).
    pub format: String,
    /// Original filename (e.g., `"book.epub"`).
    pub filename: String,
    /// File byte size at scan time.
    pub file_size: Option<u64>,
    /// File modification timestamp in Unix milliseconds at scan time.
    pub modified_ms: Option<u64>,
    #[cfg(not(target_arch = "wasm32"))]
    handle: FileHandle,
}

impl LocalEbook {
    /// Reconstructs a `LocalEbook` from the persisted library database.
    pub fn from_persisted(
        path: String,
        uri: Option<String>,
        format: String,
        filename: String,
        file_size: Option<u64>,
        modified_ms: Option<u64>,
    ) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let handle = uri
            .as_deref()
            .and_then(|u| {
                let name = if filename.is_empty() {
                    std::path::Path::new(&path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&path)
                } else {
                    filename.as_str()
                };
                FileHandle::from_uri(name, u)
            })
            .unwrap_or_else(|| FileHandle::from_path(&path));
        Self {
            path,
            uri,
            format,
            filename,
            file_size,
            modified_ms,
            #[cfg(not(target_arch = "wasm32"))]
            handle,
        }
    }

    /// Returns the file handle to read the ebook from disk or SAF provider.
    pub fn file_handle(&self) -> FileHandle {
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(uri) = &self.uri
                && self.handle.uri().is_none()
                && let Some(reopened) = FileHandle::from_uri(self.handle.name(), uri)
            {
                return reopened;
            }
            self.handle.clone()
        }
        #[cfg(target_arch = "wasm32")]
        FileHandle::from_path(&self.path)
    }
}

/// One chapter on the book's timeline, in seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct LocalChapter {
    /// Index of the chapter in playback order.
    pub id: u32,
    /// Start of the chapter, relative to the book.
    pub start: f64,
    /// End of the chapter, relative to the book.
    pub end: f64,
    /// Display title of the chapter.
    pub title: String,
}

/// Metadata and playback order for an audiobook found in a local library.
#[derive(Clone, Debug)]
pub struct ScannedBook {
    /// Stable identity derived from the source ID and the book's relative location.
    pub id: String,
    /// Identity of the source that owns this book.
    pub source_id: String,
    /// Display title of the book.
    pub title: String,
    /// Authors, joined by commas when there is more than one.
    pub author: String,
    /// Narrators, joined by commas when there is more than one.
    pub narrator: String,
    /// Plain-text description.
    pub description: String,
    /// Series display name, with a ` #position` suffix when available.
    pub series: String,
    /// Genre names.
    pub genres: Vec<String>,
    /// Four-digit release year, or empty if unknown.
    pub year: String,
    /// Book language from explicit metadata (a `language` tag or sidecar field), or empty.
    /// Per-stream codec language codes are ignored: encoders default them to `eng`.
    pub language: String,
    /// Length in seconds, or zero if unknown.
    pub duration: f64,
    /// Chapters in playback order.
    pub chapters: Vec<LocalChapter>,
    /// Audio files in playback order.
    pub tracks: Vec<LocalTrack>,
    /// Companion or standalone ebook file in this directory, if present.
    pub ebook: Option<LocalEbook>,
    /// Native cover path or library-relative provider cover name, if found.
    pub cover_path: Option<String>,
    /// Whether an eligible embedded image was found in an audio file.
    pub has_embedded_cover: bool,
    /// Latest track creation time in Unix milliseconds (modification time if unavailable).
    pub added_at: u64,
    /// Whether the audio files have already been deeply probed for tags, duration, and chapters.
    pub metadata_complete: bool,
    /// Fingerprint over track names, sizes, modified timestamps, and cover reference for
    /// incremental rescan diffing.
    pub fingerprint: u64,
    subtitle: String,
    cover_uri: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    cover: Option<FileHandle>,
}

impl PartialEq for ScannedBook {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.title == other.title
            && self.duration == other.duration
            && self.metadata_complete == other.metadata_complete
    }
}

impl Eq for ScannedBook {}

impl ScannedBook {
    /// Reconstructs a `ScannedBook` from persisted database rows.
    #[allow(clippy::too_many_arguments)]
    pub fn from_persisted(
        id: String,
        source_id: String,
        title: String,
        subtitle: String,
        author: String,
        narrator: String,
        description: String,
        series: String,
        genres: Vec<String>,
        year: String,
        language: String,
        duration: f64,
        chapters: Vec<LocalChapter>,
        tracks: Vec<LocalTrack>,
        cover_path: Option<String>,
        cover_uri: Option<String>,
        has_embedded_cover: bool,
        added_at: u64,
        metadata_complete: bool,
        fingerprint: u64,
        ebook: Option<LocalEbook>,
    ) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let cover = cover_uri
            .as_deref()
            .and_then(|u| {
                let name = cover_path
                    .as_deref()
                    .and_then(|p| std::path::Path::new(p).file_name().and_then(|n| n.to_str()))
                    .unwrap_or("cover.jpg");
                FileHandle::from_uri(name, u)
            })
            .or_else(|| {
                cover_path
                    .as_deref()
                    .filter(|p| std::path::Path::new(p).is_file())
                    .map(FileHandle::from_path)
            });
        Self {
            id,
            source_id,
            title,
            author,
            narrator,
            description,
            series,
            genres,
            year,
            language,
            duration,
            chapters,
            tracks,
            cover_path,
            has_embedded_cover,
            added_at,
            metadata_complete,
            fingerprint,
            subtitle,
            cover_uri,
            #[cfg(not(target_arch = "wasm32"))]
            cover,
            ebook,
        }
    }

    /// Persistent Android SAF URI for the external cover file, if any.
    pub fn cover_uri(&self) -> Option<String> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(uri) = self.cover.as_ref().and_then(|c| c.uri()) {
            return Some(uri.to_owned());
        }
        self.cover_uri.clone()
    }

    /// A key that changes whenever the book's artwork source changes: the external cover's
    /// location, size and modification time, or for embedded art the audio files' sizes and
    /// modification times. Use it to expire cached thumbnails and decoded covers. Reads file
    /// metadata, so call it on a worker thread.
    pub fn cover_revision(&self) -> u64 {
        let mut hash = 0xcbf29ce484222325_u64;
        let mut feed = |bytes: &[u8]| {
            for &byte in bytes {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        let external = self
            .cover
            .as_ref()
            .map(|file| (file.size(), file.modified_ms()));
        #[cfg(target_arch = "wasm32")]
        let external: Option<(Option<u64>, Option<u64>)> = None;
        if let Some((size, modified)) = external {
            feed(b"external\0");
            feed(self.cover_path.as_deref().unwrap_or_default().as_bytes());
            feed(&size.unwrap_or(0).to_le_bytes());
            feed(&modified.unwrap_or(0).to_le_bytes());
        } else if self.has_embedded_cover {
            feed(b"embedded\0");
            for track in &self.tracks {
                feed(track.path.as_bytes());
                feed(&track.file_size.unwrap_or(0).to_le_bytes());
                feed(&track.modified_ms.unwrap_or(0).to_le_bytes());
            }
            if self.tracks.is_empty()
                && let Some(eb) = &self.ebook
            {
                feed(eb.path.as_bytes());
                feed(&eb.file_size.unwrap_or(0).to_le_bytes());
                feed(&eb.modified_ms.unwrap_or(0).to_le_bytes());
            }
        }
        hash
    }

    /// An optional subtitle from the book's metadata.
    pub fn subtitle(&self) -> Option<&str> {
        (!self.subtitle.is_empty()).then_some(&self.subtitle)
    }
}

/// Progress update reported while indexing and enriching a local folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScanProgress {
    /// Walking directories in the quick index pass.
    Listing { folders: usize, files: usize },
    /// Quick index pass finished; books are ready to browse and play immediately.
    Indexed { books: Vec<ScannedBook> },
    /// Background metadata pass enriched a batch of books with audio tags, duration, and chapters.
    Enriched {
        completed: usize,
        total: usize,
        batch: Vec<ScannedBook>,
    },
}

/// Scans an enabled native directory, without following directory symlinks. Blocks on I/O.
pub fn scan_directory(source: &LocalSourceConfig) -> Result<Vec<ScannedBook>, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if !source.enabled {
            return Ok(Vec::new());
        }
        scan::folder(
            &source.id,
            &FolderHandle::from_path(&source.path),
            source.grouping,
        )
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = source;
        Err(UNSUPPORTED.into())
    }
}

/// Scans a desktop path handle or an Android document tree. Blocks on I/O.
pub fn scan_folder_handle(
    source_id: &str,
    folder: &FolderHandle,
    grouping: GroupingMode,
) -> Result<Vec<ScannedBook>, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        scan::folder(source_id, folder, grouping)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (source_id, folder, grouping);
        Err(UNSUPPORTED.into())
    }
}

/// Two-pass incremental progressive scan:
/// 1. Quick index pass (directory walk + lightweight sidecars + filename/folder layout), reusing
///    any previously persisted book from `existing` whose file fingerprint is unchanged.
/// 2. Background detail pass (audio tag/duration/chapter probing) that ONLY probes books that are
///    new, changed, or not yet `metadata_complete`, emitting batched `ScanProgress::Enriched`
///    updates until complete.
pub fn scan_folder_progressive(
    source_id: &str,
    folder: &FolderHandle,
    grouping: GroupingMode,
    mut on_progress: impl FnMut(ScanProgress),
) -> Result<Vec<ScannedBook>, String> {
    scan_folder_incremental(
        source_id,
        folder,
        grouping,
        &std::collections::HashMap::new(),
        &mut on_progress,
    )
}

/// Incremental two-pass progressive scan reusing unchanged books from `existing`.
pub fn scan_folder_incremental(
    source_id: &str,
    folder: &FolderHandle,
    grouping: GroupingMode,
    existing: &std::collections::HashMap<String, ScannedBook>,
    mut on_progress: impl FnMut(ScanProgress),
) -> Result<Vec<ScannedBook>, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        scan::folder_progressive(source_id, folder, grouping, existing, &mut on_progress)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (source_id, folder, grouping, existing, &mut on_progress);
        Err(UNSUPPORTED.into())
    }
}

/// Progressive scan of an enabled native directory path.
pub fn scan_directory_progressive(
    source: &LocalSourceConfig,
    mut on_progress: impl FnMut(ScanProgress),
) -> Result<Vec<ScannedBook>, String> {
    scan_directory_incremental(source, &std::collections::HashMap::new(), &mut on_progress)
}

/// Incremental progressive scan of an enabled native directory path reusing `existing` entries.
pub fn scan_directory_incremental(
    source: &LocalSourceConfig,
    existing: &std::collections::HashMap<String, ScannedBook>,
    mut on_progress: impl FnMut(ScanProgress),
) -> Result<Vec<ScannedBook>, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if !source.enabled {
            on_progress(ScanProgress::Indexed { books: Vec::new() });
            return Ok(Vec::new());
        }
        scan::folder_progressive(
            &source.id,
            &FolderHandle::from_path(&source.path),
            source.grouping,
            existing,
            &mut on_progress,
        )
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (source, existing, &mut on_progress);
        Err(UNSUPPORTED.into())
    }
}

/// Probes one local book's audio files immediately (used if a user opens/plays a book before
/// the background enrichment pass reaches it).
/// Opens one track and reports whether it holds decodable audio, or `None` if it can't be read.
/// Blocking I/O; run on a worker thread.
pub fn track_playable(track: &LocalTrack) -> Option<bool> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        probe::track(&track.file_handle()).playable
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = track;
        None
    }
}

pub fn probe_book_on_demand(book: &ScannedBook) -> ScannedBook {
    #[cfg(not(target_arch = "wasm32"))]
    {
        scan::enrich_single_book(book)
    }
    #[cfg(target_arch = "wasm32")]
    {
        book.clone()
    }
}

/// Reads the preferred external or embedded cover, up to 4 MiB. Blocks on I/O.
pub fn read_cover_bytes(book: &ScannedBook) -> Option<Vec<u8>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let cover_handle = book.cover.clone().or_else(|| {
            book.cover_uri
                .as_deref()
                .and_then(|u| FileHandle::from_uri("cover.jpg", u))
        });
        cover_handle
            .as_ref()
            .and_then(|file| scan::read_limited(file, probe::COVER_LIMIT))
            .or_else(|| {
                if book.has_embedded_cover {
                    book.tracks
                        .iter()
                        .find_map(|track| {
                            let handle = track.file_handle();
                            probe::embedded_cover(&handle)
                        })
                        .or_else(|| read_ebook_cover_bytes(book))
                } else {
                    None
                }
            })
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = book;
        None
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn read_ebook_cover_bytes(book: &ScannedBook) -> Option<Vec<u8>> {
    let eb = book.ebook.as_ref()?;
    let bytes = read_ebook_bytes(eb).ok()?;
    let shared: std::sync::Arc<[u8]> = std::sync::Arc::from(bytes);
    match crate::reader::EbookFormat::parse(&eb.format)? {
        crate::reader::EbookFormat::Epub => {
            let doc = crate::reader::epub::EpubDocument::open(shared).ok()?;
            doc.read_cover_bytes(probe::COVER_LIMIT)
        }
        crate::reader::EbookFormat::Cbz => {
            let doc = crate::reader::comic::ComicDocument::open(
                crate::reader::comic::ComicKind::Cbz,
                shared,
            )
            .ok()?;
            let first = doc.read_page_bytes(0).ok()?;
            (first.len() <= probe::COVER_LIMIT).then_some(first)
        }
        crate::reader::EbookFormat::Cbr => {
            let doc = crate::reader::comic::ComicDocument::open(
                crate::reader::comic::ComicKind::Cbr,
                shared,
            )
            .ok()?;
            let first = doc.read_page_bytes(0).ok()?;
            (first.len() <= probe::COVER_LIMIT).then_some(first)
        }
        _ => None,
    }
}

/// Reads the raw bytes of a local ebook up to [`crate::reader::MAX_EBOOK_BYTES`]. Blocks on I/O.
pub fn read_ebook_bytes(ebook: &LocalEbook) -> Result<Vec<u8>, crate::reader::ReaderError> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::io::Read;
        let handle = ebook.file_handle();
        let limit = crate::reader::MAX_EBOOK_BYTES;
        let mut bytes = Vec::new();
        let mut reader = handle.reader().map_err(|e| {
            crate::reader::ReaderError::Io(format!("Could not open {}: {e}", ebook.filename))
        })?;
        reader
            .by_ref()
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| {
                crate::reader::ReaderError::Io(format!("Could not read {}: {e}", ebook.filename))
            })?;
        if bytes.len() > limit {
            return Err(crate::reader::ReaderError::TooLarge { limit });
        }
        Ok(bytes)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ebook;
        Err(crate::reader::ReaderError::Io(UNSUPPORTED.into()))
    }
}

#[cfg(target_arch = "wasm32")]
const UNSUPPORTED: &str = "Local folders are only available on desktop and Android.";
