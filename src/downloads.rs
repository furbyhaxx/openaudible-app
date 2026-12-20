//! Audiobookshelf books kept on the device.
//!
//! One store holds two kinds of files. Books the user downloads stay until the user removes
//! them ("pinned"). Tracks around the playing position are cached while a book streams, so
//! playback reads from disk instead of waiting on the network; above [`CACHE_LIMIT_BYTES`] the
//! least recently played cached books are removed. Every file operation runs off the UI thread;
//! the UI thread only reads the in-memory index.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::model::Book;

/// Cached (not downloaded) books may use this much space before the oldest are removed.
pub const CACHE_LIMIT_BYTES: u64 = 1_000_000_000;
#[cfg(not(target_arch = "wasm32"))]
const MANIFEST: &str = "manifest.json";

/// One audio file of a stored book.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrackFile {
    /// Server path of the file (`/api/items/<id>/file/<ino>`).
    pub content_url: String,
    pub start_offset: f64,
    pub duration: f64,
    #[serde(default)]
    pub mime_type: String,
    /// File size in bytes once known.
    #[serde(default)]
    pub size: u64,
    /// Bytes currently held in the `.part` file when `!complete`.
    #[serde(default)]
    pub part_size: u64,
    /// Unix milliseconds when this track was last cached or played, for per-track LRU.
    #[serde(default)]
    pub last_used_ms: u64,
    /// File name inside the book's folder.
    pub file: String,
    #[serde(default)]
    pub complete: bool,
}

impl TrackFile {
    pub fn bytes_on_disk(&self) -> u64 {
        if self.complete {
            self.size
        } else {
            self.part_size
        }
    }

    fn effective_last_used(&self, fallback_ms: u64) -> u64 {
        if self.last_used_ms > 0 {
            self.last_used_ms
        } else {
            fallback_ms
        }
    }
}

/// A stored book: its catalog entry, so it shows and plays without the server, and its files.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub book: Book,
    pub tracks: Vec<TrackFile>,
    /// Downloaded by the user, as opposed to cached by playback.
    pub pinned: bool,
    /// Unix milliseconds of the last playback, for cache eviction.
    #[serde(default)]
    pub last_used_ms: u64,
    /// Incremented whenever `tracks` is replaced, so stale workers and queued jobs retire.
    #[serde(default)]
    pub generation: u64,
}

impl Manifest {
    /// Every file is on disk, so the book plays offline.
    pub fn complete(&self) -> bool {
        !self.tracks.is_empty() && self.tracks.iter().all(|track| track.complete)
    }

    pub fn bytes_on_disk(&self) -> u64 {
        self.tracks.iter().map(TrackFile::bytes_on_disk).sum()
    }

    pub fn completed_bytes(&self) -> u64 {
        self.tracks
            .iter()
            .filter(|t| t.complete)
            .map(|t| t.size)
            .sum()
    }

    pub fn bytes_excluding_track(&self, track: usize) -> u64 {
        self.tracks
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != track)
            .map(|(_, t)| t.bytes_on_disk())
            .sum()
    }
}

/// Outcome of registering or refreshing a book in [`Store`].
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Clone, Debug, Default)]
pub(crate) struct TrackUpdate {
    pub generation: u64,
    pub changed: bool,
    pub stale_files: Vec<PathBuf>,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, Default)]
pub(crate) struct EvictionPlan {
    pub files: Vec<PathBuf>,
    pub folders: Vec<PathBuf>,
    pub save_books: Vec<String>,
}

/// A track as the server lists it, before anything is stored.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoteTrack {
    pub content_url: String,
    pub start_offset: f64,
    pub duration: f64,
    pub mime_type: String,
    pub size: u64,
}

/// The shared index of stored books and the folder they live in. Clones share one index.
#[derive(Clone, Default)]
pub struct Store {
    root: Option<PathBuf>,
    books: Arc<Mutex<HashMap<String, Manifest>>>,
    #[cfg(not(target_arch = "wasm32"))]
    publication: Arc<Mutex<()>>,
}

impl Store {
    /// The app's download folder; `None` on the web and when the platform has no data folder.
    pub fn open_default() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let root = hobel::dirs::AppDirs::new(crate::library_db::APP_ID)
            .map(|dirs| dirs.data().join("downloads"));
        #[cfg(target_arch = "wasm32")]
        let root = None;
        Self {
            root,
            ..Self::default()
        }
    }

    /// A store in `root`, for tests.
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self {
            root: Some(root.into()),
            ..Self::default()
        }
    }

    pub fn enabled(&self) -> bool {
        self.root.is_some()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Manifest>> {
        self.books.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn folder(&self, book_id: &str) -> Option<PathBuf> {
        let hash = book_id
            .bytes()
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
            });
        Some(self.root.as_ref()?.join(format!("b-{hash:016x}")))
    }

    pub fn manifest(&self, book_id: &str) -> Option<Manifest> {
        self.lock().get(book_id).cloned()
    }

    pub fn manifests(&self) -> Vec<Manifest> {
        self.lock().values().cloned().collect()
    }

    pub fn is_complete(&self, book_id: &str) -> bool {
        self.lock().get(book_id).is_some_and(Manifest::complete)
    }

    pub fn is_pinned(&self, book_id: &str) -> bool {
        self.lock().get(book_id).is_some_and(|m| m.pinned)
    }

    /// The finished file of one track, if it is on disk.
    pub fn cached_track(&self, book_id: &str, track: usize) -> Option<PathBuf> {
        let books = self.lock();
        let file = books
            .get(book_id)?
            .tracks
            .get(track)
            .filter(|t| t.complete)?;
        Some(self.folder(book_id)?.join(&file.file))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn part_and_final(&self, book_id: &str, track: usize) -> Option<(PathBuf, PathBuf)> {
        let books = self.lock();
        let file = books.get(book_id)?.tracks.get(track)?;
        let folder = self.folder(book_id)?;
        Some((
            folder.join(format!("{}.part", file.file)),
            folder.join(&file.file),
        ))
    }

    pub(crate) fn matches_session(&self, id: &str, tracks: &[crate::api::AudioTrack]) -> bool {
        self.lock().get(id).is_some_and(|m| {
            m.tracks.len() == tracks.len()
                && m.tracks.iter().zip(tracks).all(|(a, b)| {
                    a.content_url == b.content_url
                        && a.start_offset == b.start_offset
                        && a.duration == b.duration
                        && (a.mime_type.is_empty()
                            || b.mime_type.is_empty()
                            || a.mime_type == b.mime_type)
                })
        })
    }

    /// Adds `book` with `tracks` to the index, or refreshes it, and pins it when `pinned`.
    /// An existing pin and finished files are kept. Returns false when downloads are off.
    pub fn track_book(
        &self,
        book: &Book,
        tracks: &[RemoteTrack],
        pinned: bool,
        now_ms: u64,
    ) -> bool {
        self.upsert_book(book, tracks, pinned, now_ms).is_some()
    }

    pub(crate) fn upsert_book(
        &self,
        book: &Book,
        tracks: &[RemoteTrack],
        pinned: bool,
        now_ms: u64,
    ) -> Option<TrackUpdate> {
        let folder = self.folder(&book.id)?;
        if tracks.is_empty() {
            return None;
        }
        let mut books = self.lock();
        let entry = books.entry(book.id.clone()).or_insert_with(|| Manifest {
            book: book.clone(),
            tracks: Vec::new(),
            pinned,
            last_used_ms: now_ms,
            generation: 0,
        });
        let old_chapters = std::mem::take(&mut entry.book.chapters);
        entry.book.clone_from(book);
        entry.pinned |= pinned;
        let same = entry.tracks.len() == tracks.len()
            && entry.tracks.iter().zip(tracks).all(|(a, b)| {
                a.content_url == b.content_url
                    && a.start_offset == b.start_offset
                    && a.duration == b.duration
                    && (a.mime_type.is_empty()
                        || b.mime_type.is_empty()
                        || a.mime_type == b.mime_type)
                    && (a.size == 0 || b.size == 0 || a.size == b.size)
            });
        if same && entry.book.chapters.is_empty() && !old_chapters.is_empty() {
            entry.book.chapters = old_chapters;
            entry.book.chapter_count = entry.book.chapters.len();
        }
        let mut stale_files = Vec::new();
        if same {
            for (existing, remote) in entry.tracks.iter_mut().zip(tracks) {
                if existing.size == 0 && remote.size > 0 {
                    existing.size = remote.size;
                }
                if existing.mime_type.is_empty() && !remote.mime_type.is_empty() {
                    existing.mime_type = remote.mime_type.clone();
                }
            }
        } else {
            for old in &entry.tracks {
                let final_path = folder.join(&old.file);
                let part_path = folder.join(format!("{}.part", old.file));
                let mut origin_name = part_path.as_os_str().to_os_string();
                origin_name.push(".origin");
                stale_files.push(final_path);
                stale_files.push(part_path);
                stale_files.push(PathBuf::from(origin_name));
            }
            entry.generation = entry.generation.saturating_add(1).max(1);
            entry.tracks = tracks
                .iter()
                .enumerate()
                .map(|(i, t)| TrackFile {
                    content_url: t.content_url.clone(),
                    start_offset: t.start_offset,
                    duration: t.duration,
                    mime_type: t.mime_type.clone(),
                    size: t.size,
                    part_size: 0,
                    last_used_ms: now_ms,
                    file: format!(
                        "{i:03}-{}.{}",
                        uuid::Uuid::new_v4(),
                        extension(&t.mime_type)
                    ),
                    complete: false,
                })
                .collect();
        }
        Some(TrackUpdate {
            generation: entry.generation,
            changed: !same,
            stale_files,
        })
    }

    pub fn touch(&self, book_id: &str, now_ms: u64) {
        if let Some(manifest) = self.lock().get_mut(book_id) {
            manifest.last_used_ms = now_ms;
        }
    }

    pub fn touch_track(&self, book_id: &str, track: usize, now_ms: u64) -> bool {
        let mut books = self.lock();
        let Some(manifest) = books.get_mut(book_id) else {
            return false;
        };
        manifest.last_used_ms = now_ms;
        if let Some(file) = manifest.tracks.get_mut(track) {
            file.last_used_ms = now_ms;
        }
        true
    }

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn set_part_size(&self, book_id: &str, track: usize, part_size: u64) {
        if let Some(file) = self
            .lock()
            .get_mut(book_id)
            .and_then(|m| m.tracks.get_mut(track))
            && !file.complete
        {
            file.part_size = part_size;
        }
    }

    pub fn set_pinned(&self, book_id: &str, pinned: bool) {
        if let Some(manifest) = self.lock().get_mut(book_id) {
            manifest.pinned = pinned;
        }
    }

    /// Drops `book_id` from the index. Its folder goes with the next [`Store::delete_files`].
    pub fn forget(&self, book_id: &str) -> Option<PathBuf> {
        self.lock().remove(book_id)?;
        self.folder(book_id)
    }

    /// Bytes on disk of downloaded and of cached books.
    pub fn usage(&self) -> (u64, u64) {
        self.lock().values().fold((0, 0), |(pinned, cached), m| {
            if m.pinned {
                (pinned + m.bytes_on_disk(), cached)
            } else {
                (pinned, cached + m.bytes_on_disk())
            }
        })
    }

    /// Cached books to remove, least recently played first, until the cache fits its limit.
    /// `keep` (the playing book) is never chosen.
    pub fn over_limit(&self, keep: Option<&str>, limit: u64) -> Vec<String> {
        let books = self.lock();
        let mut cached: Vec<&Manifest> = books.values().filter(|m| !m.pinned).collect();
        let mut total: u64 = cached.iter().map(|m| m.bytes_on_disk()).sum();
        cached.sort_by_key(|m| m.last_used_ms);
        let mut victims = Vec::new();
        for manifest in cached {
            if total <= limit {
                break;
            }
            if Some(manifest.book.id.as_str()) == keep {
                continue;
            }
            total = total.saturating_sub(manifest.bytes_on_disk());
            victims.push(manifest.book.id.clone());
        }
        victims
    }

    /// Cached tracks to evict, least recently used first, until unpinned bytes fit `limit`.
    /// Only `keep` (the single currently playing track) is exempted, not the entire book.
    pub fn over_limit_tracks(
        &self,
        keep: Option<(&str, usize)>,
        limit: u64,
    ) -> Vec<(String, usize)> {
        let books = self.lock();
        let mut candidates: Vec<(u64, String, usize, u64)> = Vec::new();
        let mut total = 0_u64;
        for manifest in books.values().filter(|m| !m.pinned) {
            for (idx, track) in manifest.tracks.iter().enumerate() {
                let bytes = track.bytes_on_disk();
                if bytes == 0 {
                    continue;
                }
                total += bytes;
                candidates.push((
                    track.effective_last_used(manifest.last_used_ms),
                    manifest.book.id.clone(),
                    idx,
                    bytes,
                ));
            }
        }
        candidates.sort_by(|a, b| (a.0, &a.1, a.2).cmp(&(b.0, &b.1, b.2)));
        let mut victims = Vec::new();
        for (_, book_id, idx, bytes) in candidates {
            if total <= limit {
                break;
            }
            if keep.is_some_and(|(k_id, k_idx)| k_id == book_id && k_idx == idx) {
                continue;
            }
            total = total.saturating_sub(bytes);
            victims.push((book_id, idx));
        }
        victims
    }
}

fn extension(mime: &str) -> &'static str {
    match mime {
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/ogg" => "ogg",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/webm" => "webm",
        _ => "m4a",
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod disk {
    use std::collections::HashSet;
    use std::ffi::{OsStr, OsString};
    use std::fs;
    use std::io::{Read, Write};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use serde::{Deserialize, Serialize};

    use super::{EvictionPlan, MANIFEST, Manifest, Store};

    impl Store {
        /// Reads every stored book's manifest, reconciles partial files, and cleans up orphaned
        /// folders and unreferenced files left by interrupted transfers or replaced manifests.
        pub fn load(&self) {
            let Some(root) = &self.root else { return };
            let _guard = self
                .publication
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Ok(entries) = fs::read_dir(root) else {
                return;
            };
            let mut found = Vec::new();
            for entry in entries.flatten() {
                let folder = entry.path();
                if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    let _ = fs::remove_file(&folder);
                    continue;
                }
                let Ok(bytes) = fs::read(folder.join(MANIFEST)) else {
                    let _ = fs::remove_dir_all(&folder);
                    continue;
                };
                let Ok(mut manifest) = serde_json::from_slice::<Manifest>(&bytes) else {
                    let _ = fs::remove_dir_all(&folder);
                    continue;
                };
                if self.folder(&manifest.book.id).as_ref() != Some(&folder)
                    || manifest
                        .tracks
                        .iter()
                        .any(|t| Path::new(&t.file).file_name() != Some(OsStr::new(&t.file)))
                {
                    let _ = fs::remove_dir_all(&folder);
                    continue;
                }
                let mut expected: HashSet<OsString> = HashSet::new();
                expected.insert(OsString::from(MANIFEST));
                for track in &mut manifest.tracks {
                    let final_path = folder.join(&track.file);
                    let part_name = format!("{}.part", track.file);
                    let part_path = folder.join(&part_name);
                    let origin = origin_path(&part_path);
                    let valid_complete = track.complete
                        && fs::symlink_metadata(&final_path).is_ok_and(|meta| {
                            meta.is_file()
                                && meta.len() > 0
                                && (track.size == 0 || meta.len() == track.size)
                        });
                    if valid_complete {
                        if track.size == 0
                            && let Ok(meta) = fs::symlink_metadata(&final_path)
                        {
                            track.size = meta.len();
                        }
                        track.part_size = 0;
                        expected.insert(OsString::from(&track.file));
                    } else {
                        track.complete = false;
                        let _ = fs::remove_file(&final_path);
                        let part_len = fs::symlink_metadata(&part_path)
                            .ok()
                            .filter(|meta| meta.is_file() && meta.len() > 0)
                            .map_or(0, |meta| meta.len());
                        track.part_size = part_len;
                        if part_len > 0 {
                            expected.insert(OsString::from(&part_name));
                            if origin.exists()
                                && let Some(origin_name) = origin.file_name()
                            {
                                expected.insert(origin_name.to_os_string());
                            }
                        }
                    }
                }
                if let Ok(files) = fs::read_dir(&folder) {
                    for file in files.flatten() {
                        if !expected.contains(&file.file_name()) {
                            let path = file.path();
                            if file.file_type().is_ok_and(|k| k.is_dir()) {
                                let _ = fs::remove_dir_all(path);
                            } else {
                                let _ = fs::remove_file(path);
                            }
                        }
                    }
                }
                if !manifest.pinned
                    && manifest
                        .tracks
                        .iter()
                        .all(|t| !t.complete && t.part_size == 0)
                {
                    let _ = fs::remove_dir_all(&folder);
                    continue;
                }
                found.push(manifest);
            }
            let mut books = self.lock();
            for manifest in found {
                books.entry(manifest.book.id.clone()).or_insert(manifest);
            }
        }

        pub fn sync_part_size(&self, book_id: &str, track: usize) {
            let len = self
                .part_and_final(book_id, track)
                .and_then(|(part, _)| fs::symlink_metadata(part).ok())
                .filter(|m| m.is_file())
                .map_or(0, |m| m.len());
            self.set_part_size(book_id, track, len);
        }

        /// Writes one book's manifest.
        pub fn save(&self, book_id: &str) -> Result<(), String> {
            let _guard = self
                .publication
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            self.save_locked(book_id)
        }

        fn save_locked(&self, book_id: &str) -> Result<(), String> {
            let (Some(manifest), Some(folder)) = (self.manifest(book_id), self.folder(book_id))
            else {
                return Ok(());
            };
            fs::create_dir_all(&folder)
                .map_err(|e| format!("Could not create download folder: {e}"))?;
            let bytes = serde_json::to_vec(&manifest).map_err(|e| e.to_string())?;
            let tmp = folder.join(format!("{MANIFEST}.tmp"));
            fs::write(&tmp, bytes).map_err(|e| format!("Could not save download: {e}"))?;
            fs::rename(&tmp, folder.join(MANIFEST))
                .map_err(|e| format!("Could not save download: {e}"))
        }

        /// Marks a track finished with its final size, then saves the manifest. A file whose
        /// size differs from the size the catalog announced is removed and stays unfinished.
        pub fn finish_track(&self, book_id: &str, track: usize, size: u64) -> Result<(), String> {
            self.finish_track_checked(book_id, track, None, None, size, None)
        }

        pub(crate) fn finish_track_checked(
            &self,
            book_id: &str,
            track: usize,
            expected_generation: Option<u64>,
            expected_dest: Option<&Path>,
            size: u64,
            now_ms: Option<u64>,
        ) -> Result<(), String> {
            let _guard = self
                .publication
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let folder = self.folder(book_id);
            enum Outcome {
                Ok,
                Cancelled,
                SizeMismatch,
            }
            let outcome = {
                let mut books = self.lock();
                match books.get_mut(book_id) {
                    Some(manifest)
                        if expected_generation.is_some_and(|g| manifest.generation != g) =>
                    {
                        Outcome::Cancelled
                    }
                    Some(manifest) => match (manifest.tracks.get_mut(track), folder.as_ref()) {
                        (Some(file), Some(folder))
                            if expected_dest.is_some_and(|d| folder.join(&file.file) != d) =>
                        {
                            Outcome::Cancelled
                        }
                        (Some(file), _) if file.size != 0 && file.size != size => {
                            file.complete = false;
                            file.part_size = 0;
                            Outcome::SizeMismatch
                        }
                        (Some(file), _) => {
                            file.complete = true;
                            file.size = size;
                            file.part_size = 0;
                            if let Some(ms) = now_ms {
                                file.last_used_ms = ms;
                                manifest.last_used_ms = ms;
                            }
                            Outcome::Ok
                        }
                        (None, _) => Outcome::Cancelled,
                    },
                    None => Outcome::Cancelled,
                }
            };
            match outcome {
                Outcome::Cancelled => {
                    if let Some(dest) = expected_dest {
                        let _ = fs::remove_file(dest);
                    }
                    Err("cancelled".into())
                }
                Outcome::SizeMismatch => {
                    if let Some(dest) = expected_dest {
                        let _ = fs::remove_file(dest);
                    } else if let Some((_, dest)) = self.part_and_final(book_id, track) {
                        let _ = fs::remove_file(dest);
                    }
                    Err("The downloaded file does not have the announced size.".into())
                }
                Outcome::Ok => self.save_locked(book_id),
            }
        }
        /// Marks `track` incomplete in memory so it is never reopened while invalidation flushes.
        /// Returns `(pinned, file_to_remove, remove_folder)` when `track` was previously complete.
        pub(crate) fn mark_track_invalid(
            &self,
            book_id: &str,
            track: usize,
        ) -> Option<(bool, Option<PathBuf>, bool)> {
            let folder = self.folder(book_id);
            let mut books = self.lock();
            let manifest = books.get_mut(book_id)?;
            let pinned = manifest.pinned;
            let file = manifest.tracks.get_mut(track)?;
            if !file.complete {
                return None;
            }
            file.complete = false;
            file.part_size = 0;
            let path = folder.map(|f| f.join(&file.file));
            let remove_folder = !pinned
                && manifest
                    .tracks
                    .iter()
                    .all(|t| !t.complete && t.part_size == 0);
            if remove_folder {
                books.remove(book_id);
            }
            Some((pinned, path, remove_folder))
        }

        /// Deletes an invalidated track file from disk and persists the updated manifest.
        pub(crate) fn commit_track_invalidation(
            &self,
            book_id: &str,
            path: Option<PathBuf>,
            remove_folder: bool,
        ) {
            let _guard = self
                .publication
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(file) = path
                && !self.live_track_paths().contains(&file)
            {
                let _ = fs::remove_file(file);
            }
            if remove_folder {
                if let Some(folder) = self.folder(book_id)
                    && !self.lock().contains_key(book_id)
                {
                    let _ = fs::remove_dir_all(folder);
                }
            } else {
                let _ = self.save_locked(book_id);
            }
        }

        pub(crate) fn evict_tracks(&self, victims: &[(String, usize)]) -> EvictionPlan {
            let mut plan = EvictionPlan::default();
            if victims.is_empty() {
                return plan;
            }
            let mut books = self.lock();
            let mut touched: HashSet<String> = HashSet::new();
            for (book_id, track_idx) in victims {
                let Some(folder) = self.folder(book_id) else {
                    continue;
                };
                let Some(manifest) = books.get_mut(book_id) else {
                    continue;
                };
                if manifest.pinned {
                    continue;
                }
                if let Some(track) = manifest.tracks.get_mut(*track_idx) {
                    track.complete = false;
                    track.part_size = 0;
                    let part = folder.join(format!("{}.part", track.file));
                    plan.files.push(folder.join(&track.file));
                    plan.files.push(origin_path(&part));
                    plan.files.push(part);
                    touched.insert(book_id.clone());
                }
            }
            for book_id in touched {
                let remove_whole = books.get(&book_id).is_some_and(|m| {
                    !m.pinned && m.tracks.iter().all(|t| !t.complete && t.part_size == 0)
                });
                if remove_whole {
                    books.remove(&book_id);
                    if let Some(folder) = self.folder(&book_id) {
                        plan.folders.push(folder);
                    }
                } else if books.contains_key(&book_id) {
                    plan.save_books.push(book_id);
                }
            }
            plan
        }

        pub(crate) fn clear_cache(&self, keep: Option<(&str, usize)>) -> EvictionPlan {
            let mut plan = EvictionPlan::default();
            let mut books = self.lock();
            let mut drop_ids = Vec::new();
            for (book_id, manifest) in books.iter_mut() {
                if manifest.pinned {
                    continue;
                }
                let Some(folder) = self.folder(book_id) else {
                    continue;
                };
                if keep.is_some_and(|(k_id, _)| k_id == book_id) {
                    let keep_idx = keep.unwrap().1;
                    for (idx, track) in manifest.tracks.iter_mut().enumerate() {
                        if idx != keep_idx {
                            track.complete = false;
                            track.part_size = 0;
                            let part = folder.join(format!("{}.part", track.file));
                            plan.files.push(folder.join(&track.file));
                            plan.files.push(origin_path(&part));
                            plan.files.push(part);
                        }
                    }
                    if manifest
                        .tracks
                        .iter()
                        .all(|t| !t.complete && t.part_size == 0)
                    {
                        drop_ids.push(book_id.clone());
                        plan.folders.push(folder);
                    } else {
                        plan.save_books.push(book_id.clone());
                    }
                } else {
                    drop_ids.push(book_id.clone());
                    plan.folders.push(folder);
                }
            }
            for id in drop_ids {
                books.remove(&id);
            }
            plan
        }

        pub(crate) fn apply_eviction(&self, plan: EvictionPlan) {
            let _guard = self
                .publication
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let live_paths = self.live_track_paths();
            for file in plan.files {
                if !live_paths.contains(&file) {
                    let _ = fs::remove_file(file);
                }
            }
            let live_folders: HashSet<PathBuf> = {
                let books = self.lock();
                books.keys().filter_map(|id| self.folder(id)).collect()
            };
            for folder in plan.folders {
                if !live_folders.contains(&folder) {
                    let _ = fs::remove_dir_all(folder);
                }
            }
            for book_id in plan.save_books {
                let _ = self.save_locked(&book_id);
            }
        }

        pub(crate) fn delete_paths(&self, paths: Vec<PathBuf>) {
            if paths.is_empty() {
                return;
            }
            let _guard = self
                .publication
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let live = self.live_track_paths();
            for path in paths {
                if !live.contains(&path) {
                    let _ = fs::remove_file(path);
                }
            }
        }

        fn live_track_paths(&self) -> HashSet<PathBuf> {
            let books = self.lock();
            let mut out = HashSet::new();
            for (id, manifest) in books.iter() {
                let Some(folder) = self.folder(id) else {
                    continue;
                };
                for track in &manifest.tracks {
                    let part = folder.join(format!("{}.part", track.file));
                    out.insert(folder.join(&track.file));
                    out.insert(origin_path(&part));
                    out.insert(part);
                }
            }
            out
        }

        /// Removes the folders of books no longer in the index.
        pub fn delete_files(&self, folders: Vec<PathBuf>) {
            let _guard = self
                .publication
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for folder in folders {
                if self
                    .lock()
                    .keys()
                    .any(|id| self.folder(id).as_ref() == Some(&folder))
                {
                    continue;
                }
                let _ = fs::remove_dir_all(folder);
            }
        }
    }
    /// What a part file is a prefix of: the validator and length the server announced when
    /// the download started, kept next to the part so a later run can prove it resumes the
    /// same object.
    #[derive(Default, Serialize, Deserialize)]
    struct Origin {
        validator: Option<String>,
        total: Option<u64>,
    }

    pub(super) fn origin_path(part: &Path) -> PathBuf {
        let mut name = part.as_os_str().to_os_string();
        name.push(".origin");
        PathBuf::from(name)
    }

    fn read_origin(part: &Path) -> Origin {
        fs::read(origin_path(part))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn discard(part: &Path) {
        let _ = fs::remove_file(part);
        let _ = fs::remove_file(origin_path(part));
    }

    /// The strongest identity the response offers: a strong ETag, else Last-Modified.
    fn validator(headers: &ureq::http::HeaderMap) -> Option<String> {
        let text = |name: &str| {
            headers
                .get(name)?
                .to_str()
                .ok()
                .map(|v| v.trim().to_string())
        };
        text("etag")
            .filter(|tag| !tag.starts_with("W/") && !tag.is_empty())
            .or_else(|| text("last-modified"))
    }

    /// `bytes START-END/TOTAL` with every part a number; anything else is malformed.
    fn content_range(value: &str) -> Option<(u64, u64, u64)> {
        let (range, total) = value.trim().strip_prefix("bytes ")?.split_once('/')?;
        let (start, end) = range.split_once('-')?;
        Some((
            start.trim().parse().ok()?,
            end.trim().parse().ok()?,
            total.trim().parse().ok()?,
        ))
    }

    /// How a response continues the download.
    struct Plan {
        /// Bytes of the part file that stay; 0 starts the file over.
        keep: u64,
        /// Whole-object length when the server told it.
        total: Option<u64>,
        validator: Option<String>,
    }

    enum Reject {
        /// The partial file cannot be continued; drop it and ask for the whole object.
        Restart,
        Fail(String),
    }

    fn classify(
        status: u16,
        headers: &ureq::http::HeaderMap,
        have: u64,
        origin: &Origin,
    ) -> Result<Plan, Reject> {
        let length = headers
            .get("content-length")
            .and_then(|v| v.to_str().ok()?.trim().parse::<u64>().ok());
        let offered = validator(headers);
        match status {
            200 => Ok(Plan {
                keep: 0,
                total: length,
                validator: offered,
            }),
            206 if have == 0 => Err(Reject::Fail(
                "The server sent a partial answer to a full request.".into(),
            )),
            206 => {
                let (start, end, total) = headers
                    .get("content-range")
                    .and_then(|v| content_range(v.to_str().ok()?))
                    .ok_or(Reject::Restart)?;
                let consistent = start == have
                    && end >= start
                    && total > end
                    && length.is_none_or(|len| len == end - start + 1)
                    && origin.total.is_none_or(|known| known == total)
                    && origin.validator == offered;
                if consistent {
                    Ok(Plan {
                        keep: have,
                        total: Some(total),
                        validator: offered,
                    })
                } else {
                    Err(Reject::Restart)
                }
            }
            416 if have > 0 => Err(Reject::Restart),
            _ => Err(Reject::Fail(format!("The server answered HTTP {status}."))),
        }
    }

    /// Downloads `url` to `dest`, resuming an earlier `part` file with a byte range. Calls
    /// `progress(done, total)` as bytes arrive and stops when `cancel` is set.
    ///
    /// A part file is continued only when the server proves it is the same object: the
    /// answer must be a 206 whose `Content-Range` starts exactly at the end of the part and
    /// agrees with the earlier length and validator. Any other answer to the range request
    /// (a full 200, a wrong or missing range, a changed validator, a 416) discards the part
    /// and downloads the whole object once. The part is published only when exactly the
    /// announced number of bytes arrived; a short transfer stays resumable.
    pub fn fetch(
        url: &str,
        authorization: &str,
        part: &Path,
        dest: &Path,
        cancel: &AtomicBool,
        progress: impl FnMut(u64, u64),
    ) -> Result<u64, String> {
        fetch_bounded(url, authorization, part, dest, cancel, None, progress)
    }

    pub(crate) fn fetch_bounded(
        url: &str,
        authorization: &str,
        part: &Path,
        dest: &Path,
        cancel: &AtomicBool,
        max_bytes: Option<u64>,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<u64, String> {
        static AGENT: std::sync::LazyLock<ureq::Agent> = std::sync::LazyLock::new(|| {
            ureq::Agent::config_builder()
                .timeout_connect(Some(Duration::from_secs(15)))
                .timeout_recv_response(Some(Duration::from_secs(30)))
                .timeout_recv_body(Some(Duration::from_secs(30 * 60)))
                .http_status_as_error(false)
                .max_redirects(0)
                .build()
                .into()
        });
        let agent = &*AGENT;
        if let Some(folder) = part.parent() {
            fs::create_dir_all(folder)
                .map_err(|e| format!("Could not create download folder: {e}"))?;
        }
        let mut have = fs::metadata(part).map_or(0, |meta| meta.len());
        let mut origin = if have > 0 {
            read_origin(part)
        } else {
            Origin::default()
        };
        if origin.total.is_some_and(|total| have > total)
            || max_bytes.is_some_and(|limit| have > limit)
        {
            discard(part);
            have = 0;
            origin = Origin::default();
        }
        let (mut response, plan) = loop {
            let mut request = agent.get(url).header("authorization", authorization);
            if have > 0 {
                request = request.header("range", format!("bytes={have}-"));
                if let Some(validator) = &origin.validator {
                    request = request.header("if-range", validator);
                }
            }
            let response = request
                .call()
                .map_err(|_| "Could not reach the server.".to_string())?;
            match classify(
                response.status().as_u16(),
                response.headers(),
                have,
                &origin,
            ) {
                Ok(plan) => break (response, plan),
                Err(Reject::Restart) => {
                    discard(part);
                    have = 0;
                    origin = Origin::default();
                }
                Err(Reject::Fail(message)) => return Err(message),
            }
        };
        let Plan {
            keep,
            total,
            validator,
        } = plan;
        if let Some(total) = total
            && max_bytes.is_some_and(|limit| total > limit)
        {
            discard(part);
            return Err("Track exceeds cache budget.".into());
        }
        if keep == 0 {
            discard(part);
        }
        let origin = Origin { validator, total };
        let bytes = serde_json::to_vec(&origin).map_err(|e| e.to_string())?;
        fs::write(origin_path(part), bytes)
            .map_err(|e| format!("Could not write the download: {e}"))?;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(keep > 0)
            .truncate(keep == 0)
            .open(part)
            .map_err(|e| format!("Could not write the download: {e}"))?;
        let mut reader = response.body_mut().as_reader();
        let mut buf = vec![0u8; 64 * 1024];
        let mut done = keep;
        let mut reported = 0;
        if done > 0 || total.is_some() {
            progress(done, total.unwrap_or(0));
        }
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            let n = reader
                .read(&mut buf)
                .map_err(|_| "The download was interrupted.".to_string())?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])
                .map_err(|e| format!("Could not write the download: {e}"))?;
            done += n as u64;
            if max_bytes.is_some_and(|limit| done > limit) {
                discard(part);
                return Err("Track exceeds cache budget.".into());
            }
            if total.is_some_and(|total| done > total) {
                discard(part);
                return Err("The server sent more data than announced.".into());
            }
            if done - reported >= 512 * 1024 {
                reported = done;
                progress(done, total.unwrap_or(0));
            }
        }
        file.sync_all()
            .map_err(|e| format!("Could not write the download: {e}"))?;
        if total.is_some_and(|total| done != total) {
            return Err("The download was interrupted.".into());
        }
        fs::rename(part, dest).map_err(|e| format!("Could not save the download: {e}"))?;
        let _ = fs::remove_file(origin_path(part));
        progress(done, done);
        Ok(done)
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use disk::fetch;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use disk::fetch_bounded;

#[cfg(test)]
#[path = "downloads_tests.rs"]
mod tests;
