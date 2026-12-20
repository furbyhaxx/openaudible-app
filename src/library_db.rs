//! Persistent local-library index database and disk cover cache.
//!
//! Stores scanned local audiobook metadata (tracks, chapters, file size/mtime fingerprints,
//! Android SAF document URIs, cover references) as an atomic JSON database in the app's data
//! directory so cold launches show the full library immediately and incremental scans skip
//! re-probing unchanged audio files. Also manages a bounded on-disk cover image cache in the
//! app's cache directory so cover bytes are read once and reused across launches.

use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::local::{LocalChapter, LocalEbook, LocalTrack, ScannedBook};

#[cfg(not(target_arch = "wasm32"))]
const DB_VERSION: u32 = 1;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use crate::sources::STORAGE_APP_ID as APP_ID;
/// Maximum total disk footprint of cached cover artwork (64 MiB).
#[cfg(not(target_arch = "wasm32"))]
const COVER_CACHE_MAX_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum number of cached cover files kept on disk.
#[cfg(not(target_arch = "wasm32"))]
const COVER_CACHE_MAX_FILES: usize = 1200;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct LibraryDb {
    pub version: u32,
    pub sources: HashMap<String, Vec<PersistedBook>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PersistedTrack {
    pub path: String,
    #[serde(default)]
    pub uri: Option<String>,
    pub title: String,
    pub start_offset: f64,
    pub duration: f64,
    #[serde(default)]
    pub file_size: Option<u64>,
    #[serde(default)]
    pub modified_ms: Option<u64>,
    #[serde(default)]
    pub playable: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PersistedChapter {
    pub id: u32,
    pub start: f64,
    pub end: f64,
    pub title: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PersistedEbook {
    pub path: String,
    #[serde(default)]
    pub uri: Option<String>,
    pub format: String,
    pub filename: String,
    #[serde(default)]
    pub file_size: Option<u64>,
    #[serde(default)]
    pub modified_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PersistedBook {
    pub id: String,
    pub source_id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    pub author: String,
    pub narrator: String,
    pub description: String,
    pub series: String,
    pub genres: Vec<String>,
    pub year: String,
    #[serde(default)]
    pub language: String,
    pub duration: f64,
    pub chapters: Vec<PersistedChapter>,
    pub tracks: Vec<PersistedTrack>,
    #[serde(default)]
    pub ebook: Option<PersistedEbook>,
    #[serde(default)]
    pub cover_path: Option<String>,
    #[serde(default)]
    pub cover_uri: Option<String>,
    pub has_embedded_cover: bool,
    pub added_at: u64,
    pub metadata_complete: bool,
    #[serde(default)]
    pub fingerprint: u64,
}

impl PersistedBook {
    pub fn from_scanned(book: &ScannedBook) -> Self {
        Self {
            id: book.id.clone(),
            source_id: book.source_id.clone(),
            title: book.title.clone(),
            subtitle: book.subtitle().unwrap_or_default().to_owned(),
            author: book.author.clone(),
            narrator: book.narrator.clone(),
            description: book.description.clone(),
            series: book.series.clone(),
            genres: book.genres.clone(),
            year: book.year.clone(),
            language: book.language.clone(),
            duration: book.duration,
            chapters: book
                .chapters
                .iter()
                .map(|c| PersistedChapter {
                    id: c.id,
                    start: c.start,
                    end: c.end,
                    title: c.title.clone(),
                })
                .collect(),
            tracks: book
                .tracks
                .iter()
                .map(|t| PersistedTrack {
                    path: t.path.clone(),
                    uri: t.uri.clone(),
                    title: t.title.clone(),
                    start_offset: t.start_offset,
                    duration: t.duration,
                    file_size: t.file_size,
                    modified_ms: t.modified_ms,
                    playable: t.playable,
                })
                .collect(),
            ebook: book.ebook.as_ref().map(|eb| PersistedEbook {
                path: eb.path.clone(),
                uri: eb.uri.clone(),
                format: eb.format.clone(),
                filename: eb.filename.clone(),
                file_size: eb.file_size,
                modified_ms: eb.modified_ms,
            }),
            cover_path: book.cover_path.clone(),
            cover_uri: book.cover_uri(),
            has_embedded_cover: book.has_embedded_cover,
            added_at: book.added_at,
            metadata_complete: book.metadata_complete,
            fingerprint: book.fingerprint,
        }
    }

    pub fn into_scanned(self) -> ScannedBook {
        let tracks: Vec<LocalTrack> = self
            .tracks
            .into_iter()
            .map(|t| {
                LocalTrack::from_persisted(
                    t.path,
                    t.uri,
                    t.title,
                    t.start_offset,
                    t.duration,
                    t.file_size,
                    t.modified_ms,
                    t.playable,
                )
            })
            .collect();
        let chapters: Vec<LocalChapter> = self
            .chapters
            .into_iter()
            .map(|c| LocalChapter {
                id: c.id,
                start: c.start,
                end: c.end,
                title: c.title,
            })
            .collect();
        let ebook = self.ebook.map(|eb| {
            LocalEbook::from_persisted(
                eb.path,
                eb.uri,
                eb.format,
                eb.filename,
                eb.file_size,
                eb.modified_ms,
            )
        });
        ScannedBook::from_persisted(
            self.id,
            self.source_id,
            self.title,
            self.subtitle,
            self.author,
            self.narrator,
            self.description,
            self.series,
            self.genres,
            self.year,
            self.language,
            self.duration,
            chapters,
            tracks,
            self.cover_path,
            self.cover_uri,
            self.has_embedded_cover,
            self.added_at,
            self.metadata_complete,
            self.fingerprint,
            ebook,
        )
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn db_path() -> Option<PathBuf> {
    let dirs = hobel::dirs::AppDirs::new(APP_ID)?;
    Some(dirs.data().join("library_index.json"))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load_db() -> LibraryDb {
    let Some(path) = db_path() else {
        return LibraryDb::default();
    };
    load_db_from(&path)
}

#[cfg(target_arch = "wasm32")]
pub fn load_db() -> LibraryDb {
    LibraryDb::default()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load_db_from(path: &std::path::Path) -> LibraryDb {
    let Ok(bytes) = std::fs::read(path) else {
        return LibraryDb {
            version: DB_VERSION,
            sources: HashMap::new(),
        };
    };
    match serde_json::from_slice::<LibraryDb>(&bytes) {
        Ok(db) if db.version == DB_VERSION => db,
        _ => LibraryDb {
            version: DB_VERSION,
            sources: HashMap::new(),
        },
    }
}

/// Revision of the snapshot last written. Saves run on worker threads; the lock keeps two
/// from sharing the temp file, and the revision keeps an older snapshot from landing last.
#[cfg(not(target_arch = "wasm32"))]
static WRITTEN: std::sync::Mutex<u64> = std::sync::Mutex::new(0);

/// Writes `db` unless a snapshot with a later `revision` is already on disk.
#[cfg(not(target_arch = "wasm32"))]
pub fn save_db(db: &LibraryDb, revision: u64) -> Result<(), String> {
    let Some(path) = db_path() else {
        return Ok(());
    };
    save_newest(&WRITTEN, &path, db, revision)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn save_db_to_newest(
    written: &std::sync::Mutex<u64>,
    path: &std::path::Path,
    db: &LibraryDb,
    revision: u64,
) -> Result<bool, String> {
    let mut guard = written
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if revision <= *guard {
        return Ok(false);
    }
    save_db_to(path, db)?;
    *guard = revision;
    Ok(true)
}

#[cfg(not(target_arch = "wasm32"))]
fn save_newest(
    written: &std::sync::Mutex<u64>,
    path: &std::path::Path,
    db: &LibraryDb,
    revision: u64,
) -> Result<(), String> {
    let mut written = written
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if revision <= *written {
        return Ok(());
    }
    save_db_to(path, db)?;
    *written = revision;
    Ok(())
}

#[cfg(target_arch = "wasm32")]
pub fn save_db(_db: &LibraryDb, _revision: u64) -> Result<(), String> {
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn save_db_to(path: &std::path::Path, db: &LibraryDb) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create library db dir: {e}"))?;
    }
    let mut stamped = db.clone();
    stamped.version = DB_VERSION;
    let payload =
        serde_json::to_vec(&stamped).map_err(|e| format!("Could not serialize library db: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, &payload)
        .map_err(|e| format!("Could not write temporary library db: {e}"))?;
    std::fs::rename(&tmp, path)
        .map_err(|e| format!("Could not commit library db atomically: {e}"))?;
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn cover_cache_dir() -> Option<PathBuf> {
    let dirs = hobel::dirs::AppDirs::new(APP_ID)?;
    Some(dirs.cache().join("covers"))
}

#[cfg(not(target_arch = "wasm32"))]
fn cover_cache_key(book_id: &str) -> String {
    let hash = book_id.bytes().fold(0xcbf29ce484222325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    format!("{hash:016x}.img")
}

#[cfg(not(target_arch = "wasm32"))]
pub fn read_cached_cover(book_id: &str) -> Option<Vec<u8>> {
    let dir = cover_cache_dir()?;
    read_cached_cover_at(&dir, book_id)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn read_cached_cover_at(dir: &std::path::Path, book_id: &str) -> Option<Vec<u8>> {
    let path = dir.join(cover_cache_key(book_id));
    let bytes = std::fs::read(path).ok()?;
    (!bytes.is_empty()).then_some(bytes)
}

#[cfg(target_arch = "wasm32")]
pub fn read_cached_cover(_book_id: &str) -> Option<Vec<u8>> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
pub fn write_cached_cover(book_id: &str, bytes: &[u8]) {
    if let Some(dir) = cover_cache_dir() {
        write_cached_cover_at(&dir, book_id, bytes);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn write_cached_cover_at(dir: &std::path::Path, book_id: &str, bytes: &[u8]) {
    if bytes.is_empty() || bytes.len() > 4 * 1024 * 1024 {
        return;
    }
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let key = cover_cache_key(book_id);
    let target = dir.join(&key);
    let tmp = dir.join(format!("{key}.tmp"));
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, &target);
        prune_cover_cache_if_needed(dir);
    }
}

#[cfg(target_arch = "wasm32")]
pub fn write_cached_cover(_book_id: &str, _bytes: &[u8]) {}

#[cfg(not(target_arch = "wasm32"))]
pub fn remove_cached_cover(book_id: &str) {
    if let Some(dir) = cover_cache_dir() {
        remove_cached_cover_at(&dir, book_id);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn remove_cached_cover_at(dir: &std::path::Path, book_id: &str) {
    let _ = std::fs::remove_file(dir.join(cover_cache_key(book_id)));
}

#[cfg(target_arch = "wasm32")]
pub fn remove_cached_cover(_book_id: &str) {}
#[cfg(not(target_arch = "wasm32"))]
fn prune_cover_cache_if_needed(dir: &std::path::Path) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static WRITES: AtomicUsize = AtomicUsize::new(0);
    if !WRITES.fetch_add(1, Ordering::Relaxed).is_multiple_of(32) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(u64, std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
            Some((meta.len(), mtime, e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|(sz, _, _)| *sz).sum();
    if files.len() <= COVER_CACHE_MAX_FILES && total <= COVER_CACHE_MAX_BYTES {
        return;
    }
    files.sort_by_key(|(_, mtime, _)| *mtime);
    let mut remaining = files.len();
    for (sz, _, path) in files {
        if remaining <= COVER_CACHE_MAX_FILES && total <= COVER_CACHE_MAX_BYTES {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            total = total.saturating_sub(sz);
            remaining = remaining.saturating_sub(1);
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn db_roundtrip_preserves_books_tracks_chapters_and_fingerprints() {
        let dir = std::env::temp_dir().join(format!("oa-libdb-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("library_index.json");

        let mut db = LibraryDb {
            version: DB_VERSION,
            sources: HashMap::new(),
        };
        let book = ScannedBook::from_persisted(
            "local-abc".into(),
            "local-1".into(),
            "Hexen gibt es doch".into(),
            String::new(),
            "Elfie Donnelly".into(),
            "Narrator".into(),
            "Desc".into(),
            "Bibi Blocksberg #1".into(),
            vec!["Kids".into()],
            "1980".into(),
            "de".into(),
            2034.5,
            vec![LocalChapter {
                id: 0,
                start: 0.0,
                end: 2034.5,
                title: "Kapitel 1".into(),
            }],
            vec![LocalTrack::from_persisted(
                "/tmp/001.m4b".into(),
                Some("content://tree/doc/001".into()),
                "Hexen gibt es doch".into(),
                0.0,
                2034.5,
                Some(32_000_000),
                Some(1_700_000_000_000),
                None,
            )],
            Some("/tmp/001.jpg".into()),
            Some("content://tree/doc/001.jpg".into()),
            true,
            1_700_000_000_000,
            true,
            0xdead_beef_cafe_babe,
            None,
        );
        db.sources
            .insert("local-1".into(), vec![PersistedBook::from_scanned(&book)]);
        save_db_to(&path, &db).unwrap();

        let loaded = load_db_from(&path);
        assert_eq!(loaded.version, DB_VERSION);
        let books = loaded.sources.get("local-1").unwrap();
        assert_eq!(books.len(), 1);
        let restored = books[0].clone().into_scanned();
        assert_eq!(restored.id, "local-abc");
        assert_eq!(restored.title, "Hexen gibt es doch");
        assert_eq!(restored.series, "Bibi Blocksberg #1");
        assert_eq!(restored.fingerprint, 0xdead_beef_cafe_babe);
        assert_eq!(restored.tracks.len(), 1);
        assert_eq!(restored.tracks[0].file_size, Some(32_000_000));
        assert_eq!(restored.tracks[0].modified_ms, Some(1_700_000_000_000));
        assert_eq!(
            restored.tracks[0].uri.as_deref(),
            Some("content://tree/doc/001")
        );
        assert_eq!(
            restored.cover_uri().as_deref(),
            Some("content://tree/doc/001.jpg")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_saves_never_collide_and_the_newest_snapshot_wins() {
        let dir = std::env::temp_dir().join(format!("oa-libdb-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("library_index.json");
        let written = std::sync::Mutex::new(0);
        let snapshot = |revision: u64| LibraryDb {
            version: DB_VERSION,
            sources: HashMap::from([(format!("rev-{revision}"), Vec::new())]),
        };
        std::thread::scope(|scope| {
            for revision in (1..=32).rev() {
                let (written, path) = (&written, &path);
                scope.spawn(move || {
                    save_newest(written, path, &snapshot(revision), revision).unwrap()
                });
            }
        });
        let loaded = load_db_from(&path);
        assert!(
            loaded.sources.contains_key("rev-32"),
            "{:?}",
            loaded.sources.keys()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
