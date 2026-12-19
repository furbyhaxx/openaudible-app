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
    /// File name inside the book's folder.
    pub file: String,
    #[serde(default)]
    pub complete: bool,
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
}

impl Manifest {
    /// Every file is on disk, so the book plays offline.
    pub fn complete(&self) -> bool {
        !self.tracks.is_empty() && self.tracks.iter().all(|track| track.complete)
    }

    pub fn bytes_on_disk(&self) -> u64 {
        self.tracks.iter().filter(|t| t.complete).map(|t| t.size).sum()
    }
}

/// A track as the server lists it, before anything is stored.
#[derive(Clone, Debug)]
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
}

impl Store {
    /// The app's download folder; `None` on the web and when the platform has no data folder.
    pub fn open_default() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let root = hobel::dirs::AppDirs::new(crate::library_db::APP_ID)
            .map(|dirs| dirs.data().join("downloads"));
        #[cfg(target_arch = "wasm32")]
        let root = None;
        Self { root, books: Arc::default() }
    }

    /// A store in `root`, for tests.
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: Some(root.into()), books: Arc::default() }
    }

    pub fn enabled(&self) -> bool {
        self.root.is_some()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Manifest>> {
        self.books.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn folder(&self, book_id: &str) -> Option<PathBuf> {
        let hash = book_id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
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
        let file = books.get(book_id)?.tracks.get(track).filter(|t| t.complete)?;
        Some(self.folder(book_id)?.join(&file.file))
    }

    pub(crate) fn part_and_final(&self, book_id: &str, track: usize) -> Option<(PathBuf, PathBuf)> {
        let books = self.lock();
        let file = books.get(book_id)?.tracks.get(track)?;
        let folder = self.folder(book_id)?;
        Some((folder.join(format!("{}.part", file.file)), folder.join(&file.file)))
    }

    /// Adds `book` with `tracks` to the index, or refreshes it, and pins it when `pinned`.
    /// An existing pin and finished files are kept. Returns false when downloads are off.
    pub fn track_book(&self, book: &Book, tracks: &[RemoteTrack], pinned: bool, now_ms: u64) -> bool {
        if self.root.is_none() || tracks.is_empty() {
            return false;
        }
        let mut books = self.lock();
        let entry = books.entry(book.id.clone()).or_insert_with(|| Manifest {
            book: book.clone(),
            tracks: Vec::new(),
            pinned,
            last_used_ms: now_ms,
        });
        entry.book = book.clone();
        entry.pinned |= pinned;
        let same = entry.tracks.len() == tracks.len()
            && entry.tracks.iter().zip(tracks).all(|(a, b)| a.content_url == b.content_url);
        if !same {
            entry.tracks = tracks
                .iter()
                .enumerate()
                .map(|(i, t)| TrackFile {
                    content_url: t.content_url.clone(),
                    start_offset: t.start_offset,
                    duration: t.duration,
                    mime_type: t.mime_type.clone(),
                    size: t.size,
                    file: format!("{i:03}.{}", extension(&t.mime_type)),
                    complete: false,
                })
                .collect();
        }
        true
    }

    pub fn touch(&self, book_id: &str, now_ms: u64) {
        if let Some(manifest) = self.lock().get_mut(book_id) {
            manifest.last_used_ms = now_ms;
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
    use std::fs;
    use std::io::{Read, Write};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use super::{Manifest, Store, MANIFEST};

    impl Store {
        /// Reads every stored book's manifest. A file marked finished but missing or cut
        /// short on disk counts as not downloaded again.
        pub fn load(&self) {
            let Some(root) = &self.root else { return };
            let Ok(entries) = fs::read_dir(root) else { return };
            let mut found = Vec::new();
            for entry in entries.flatten() {
                let folder = entry.path();
                let Ok(bytes) = fs::read(folder.join(MANIFEST)) else { continue };
                let Ok(mut manifest) = serde_json::from_slice::<Manifest>(&bytes) else { continue };
                for track in &mut manifest.tracks {
                    track.complete = track.complete
                        && fs::metadata(folder.join(&track.file))
                            .is_ok_and(|meta| track.size == 0 || meta.len() == track.size);
                }
                found.push(manifest);
            }
            let mut books = self.lock();
            for manifest in found {
                books.entry(manifest.book.id.clone()).or_insert(manifest);
            }
        }

        /// Writes one book's manifest.
        pub fn save(&self, book_id: &str) -> Result<(), String> {
            let (Some(manifest), Some(folder)) = (self.manifest(book_id), self.folder(book_id)) else {
                return Ok(());
            };
            fs::create_dir_all(&folder).map_err(|e| format!("Could not create download folder: {e}"))?;
            let bytes = serde_json::to_vec(&manifest).map_err(|e| e.to_string())?;
            let tmp = folder.join(format!("{MANIFEST}.tmp"));
            fs::write(&tmp, bytes).map_err(|e| format!("Could not save download: {e}"))?;
            fs::rename(&tmp, folder.join(MANIFEST)).map_err(|e| format!("Could not save download: {e}"))
        }

        /// Marks a track finished with its final size, then saves the manifest.
        pub fn finish_track(&self, book_id: &str, track: usize, size: u64) -> Result<(), String> {
            if let Some(file) = self.lock().get_mut(book_id).and_then(|m| m.tracks.get_mut(track)) {
                file.complete = true;
                file.size = size;
            }
            self.save(book_id)
        }

        /// Removes the folders of books no longer in the index.
        pub fn delete_files(folders: Vec<PathBuf>) {
            for folder in folders {
                let _ = fs::remove_dir_all(folder);
            }
        }
    }

    /// Downloads `url` to `dest`, resuming an earlier `part` file with a byte range. Calls
    /// `progress(done, total)` as bytes arrive and stops when `cancel` is set.
    pub fn fetch(
        url: &str,
        authorization: &str,
        part: &Path,
        dest: &Path,
        cancel: &AtomicBool,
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
            fs::create_dir_all(folder).map_err(|e| format!("Could not create download folder: {e}"))?;
        }
        let have = fs::metadata(part).map_or(0, |meta| meta.len());
        let mut request = agent.get(url).header("authorization", authorization);
        if have > 0 {
            request = request.header("range", format!("bytes={have}-"));
        }
        let mut response = request.call().map_err(|_| "Could not reach the server.".to_string())?;
        let status = response.status().as_u16();
        let resumed = status == 206;
        if !(status == 200 || resumed) {
            return Err(format!("The server answered HTTP {status}."));
        }
        let length = response
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
        let start = if resumed { have } else { 0 };
        let total = length.map(|len| start + len).unwrap_or(0);
        let mut file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(resumed)
            .truncate(!resumed)
            .open(part)
            .map_err(|e| format!("Could not write the download: {e}"))?;
        let mut reader = response.body_mut().as_reader();
        let mut buf = vec![0u8; 64 * 1024];
        let mut done = start;
        let mut reported = 0;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            let n = reader.read(&mut buf).map_err(|_| "The download was interrupted.".to_string())?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n]).map_err(|e| format!("Could not write the download: {e}"))?;
            done += n as u64;
            if done - reported >= 512 * 1024 {
                reported = done;
                progress(done, total);
            }
        }
        file.sync_all().map_err(|e| format!("Could not write the download: {e}"))?;
        if total > 0 && done != total {
            return Err("The download was interrupted.".into());
        }
        fs::rename(part, dest).map_err(|e| format!("Could not save the download: {e}"))?;
        progress(done, done);
        Ok(done)
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use disk::fetch;

#[cfg(test)]
mod tests {
    use super::{RemoteTrack, Store};

    fn book(id: &str) -> crate::model::Book {
        let mut book = crate::model::demo_books().remove(0);
        book.id = id.into();
        book
    }

    fn tracks(n: usize) -> Vec<RemoteTrack> {
        (0..n)
            .map(|i| RemoteTrack {
                content_url: format!("/api/items/x/file/{i}"),
                start_offset: i as f64 * 100.0,
                duration: 100.0,
                mime_type: "audio/mp4".into(),
                size: 0,
            })
            .collect()
    }

    #[test]
    fn the_cache_drops_the_least_recently_played_books_but_never_downloads_or_the_playing_one() {
        let store = Store::at("/nonexistent");
        for (id, used, pinned) in [("old", 1, false), ("playing", 2, false), ("new", 3, false), ("kept", 0, true)] {
            store.track_book(&book(id), &tracks(1), pinned, used);
            store.lock().get_mut(id).unwrap().tracks[0].complete = true;
            store.lock().get_mut(id).unwrap().tracks[0].size = 400;
        }
        assert_eq!(store.over_limit(Some("playing"), 1200), Vec::<String>::new());
        assert_eq!(store.over_limit(Some("playing"), 1000), vec!["old".to_string()]);
        assert_eq!(store.over_limit(Some("playing"), 0), vec!["old".to_string(), "new".to_string()]);
        assert_eq!(store.usage(), (400, 1200));
    }

    #[test]
    fn downloads_survive_a_restart_and_a_lost_file_counts_as_missing() {
        let root = std::env::temp_dir().join(format!("oa-downloads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = Store::at(&root);
        store.track_book(&book("srv:a"), &tracks(2), true, 5);
        for track in 0..2 {
            let (_, dest) = store.part_and_final("srv:a", track).unwrap();
            std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
            std::fs::write(&dest, b"audio").unwrap();
            store.finish_track("srv:a", track, 5).unwrap();
        }
        assert!(store.is_complete("srv:a"));

        let reopened = Store::at(&root);
        reopened.load();
        assert!(reopened.is_complete("srv:a") && reopened.is_pinned("srv:a"));
        assert_eq!(reopened.manifest("srv:a").unwrap().book.id, "srv:a");

        std::fs::remove_file(reopened.cached_track("srv:a", 1).unwrap()).unwrap();
        let again = Store::at(&root);
        again.load();
        assert!(!again.is_complete("srv:a"));
        assert!(again.cached_track("srv:a", 0).is_some() && again.cached_track("srv:a", 1).is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
