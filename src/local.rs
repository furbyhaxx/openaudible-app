//! Scan and inspect desktop or Android audiobook folders on a worker thread.

#![forbid(unsafe_code)]

use rune::{FileHandle, FolderHandle};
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
    /// Tagged track title or cleaned filename.
    pub title: String,
    /// Start time within the book, in seconds.
    pub start_offset: f64,
    /// Track length in seconds, or zero if unknown.
    pub duration: f64,
    #[cfg(not(target_arch = "wasm32"))]
    handle: FileHandle,
}

impl LocalTrack {
    /// Returns the file to open for playback, including provider-backed files with no OS path.
    pub fn file_handle(&self) -> FileHandle {
        #[cfg(not(target_arch = "wasm32"))]
        {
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
    /// Length in seconds, or zero if unknown.
    pub duration: f64,
    /// Chapters in playback order.
    pub chapters: Vec<LocalChapter>,
    /// Audio files in playback order.
    pub tracks: Vec<LocalTrack>,
    /// Native cover path or library-relative provider cover name, if found.
    pub cover_path: Option<String>,
    /// Whether an eligible embedded image was found in an audio file.
    pub has_embedded_cover: bool,
    /// Latest track creation time in Unix milliseconds (modification time if unavailable).
    pub added_at: u64,
    /// Whether the audio files have already been deeply probed for tags, duration, and chapters.
    pub metadata_complete: bool,
    subtitle: String,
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

/// Two-pass progressive scan:
/// 1. Quick index pass (directory walk + lightweight sidecars + filename/folder layout) -> emits
///    `ScanProgress::Listing` updates and `ScanProgress::Indexed { books }` so the UI is usable
///    immediately.
/// 2. Background detail pass (audio tag/duration/chapter probing) -> emits batched
///    `ScanProgress::Enriched` updates until complete.
pub fn scan_folder_progressive(
    source_id: &str,
    folder: &FolderHandle,
    grouping: GroupingMode,
    mut on_progress: impl FnMut(ScanProgress),
) -> Result<Vec<ScannedBook>, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        scan::folder_progressive(source_id, folder, grouping, &mut on_progress)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (source_id, folder, grouping, &mut on_progress);
        Err(UNSUPPORTED.into())
    }
}

/// Progressive scan of an enabled native directory path.
pub fn scan_directory_progressive(
    source: &LocalSourceConfig,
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
            &mut on_progress,
        )
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (source, &mut on_progress);
        Err(UNSUPPORTED.into())
    }
}

/// Probes one local book's audio files immediately (used if a user opens/plays a book before
/// the background enrichment pass reaches it).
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
        book.cover
            .as_ref()
            .and_then(|file| scan::read_limited(file, probe::COVER_LIMIT))
            .or_else(|| {
                if book.has_embedded_cover {
                    book.tracks
                        .iter()
                        .find_map(|track| probe::embedded_cover(&track.handle))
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

#[cfg(target_arch = "wasm32")]
const UNSUPPORTED: &str = "Local folders are only available on desktop and Android.";
