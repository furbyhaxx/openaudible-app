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
        self.tracks
            .iter()
            .filter(|t| t.complete)
            .map(|t| t.size)
            .sum()
    }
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
        let old_chapters = std::mem::take(&mut entry.book.chapters);
        entry.book.clone_from(book);
        entry.pinned |= pinned;
        let same = entry.tracks.len() == tracks.len()
            && entry.tracks.iter().zip(tracks).all(|(a, b)| {
                a.content_url == b.content_url
                    && a.start_offset == b.start_offset
                    && a.duration == b.duration
                    && (a.size == 0 || b.size == 0 || a.size == b.size)
            });
        if same && entry.book.chapters.is_empty() && !old_chapters.is_empty() {
            entry.book.chapters = old_chapters;
            entry.book.chapter_count = entry.book.chapters.len();
        }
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
                    file: format!(
                        "{i:03}-{}.{}",
                        uuid::Uuid::new_v4(),
                        extension(&t.mime_type)
                    ),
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

    use serde::{Deserialize, Serialize};

    use super::{MANIFEST, Manifest, Store};

    impl Store {
        /// Reads every stored book's manifest. A file marked finished but missing or cut
        /// short on disk counts as not downloaded again.
        pub fn load(&self) {
            let Some(root) = &self.root else { return };
            let Ok(entries) = fs::read_dir(root) else {
                return;
            };
            let mut found = Vec::new();
            for entry in entries.flatten() {
                let folder = entry.path();
                let Ok(bytes) = fs::read(folder.join(MANIFEST)) else {
                    continue;
                };
                let Ok(mut manifest) = serde_json::from_slice::<Manifest>(&bytes) else {
                    continue;
                };
                if self.folder(&manifest.book.id).as_ref() != Some(&folder)
                    || !entry.file_type().is_ok_and(|kind| kind.is_dir())
                    || manifest.tracks.iter().any(|t| {
                        std::path::Path::new(&t.file).file_name()
                            != Some(std::ffi::OsStr::new(&t.file))
                    })
                {
                    continue;
                }
                for track in &mut manifest.tracks {
                    track.complete = track.complete
                        && fs::symlink_metadata(folder.join(&track.file)).is_ok_and(|meta| {
                            meta.is_file()
                                && meta.len() > 0
                                && (track.size == 0 || meta.len() == track.size)
                        });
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
            let _guard = self
                .publication
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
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
            let mismatch = match self
                .lock()
                .get_mut(book_id)
                .and_then(|m| m.tracks.get_mut(track))
            {
                Some(file) if file.size != 0 && file.size != size => {
                    file.complete = false;
                    true
                }
                Some(file) => {
                    file.complete = true;
                    file.size = size;
                    false
                }
                None => false,
            };
            if mismatch {
                if let Some((_, dest)) = self.part_and_final(book_id, track) {
                    let _ = fs::remove_file(dest);
                }
                return Err("The downloaded file does not have the announced size.".into());
            }
            self.save(book_id)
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
        if origin.total.is_some_and(|total| have > total) {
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
        for (id, used, pinned) in [
            ("old", 1, false),
            ("playing", 2, false),
            ("new", 3, false),
            ("kept", 0, true),
        ] {
            store.track_book(&book(id), &tracks(1), pinned, used);
            store.lock().get_mut(id).unwrap().tracks[0].complete = true;
            store.lock().get_mut(id).unwrap().tracks[0].size = 400;
        }
        assert_eq!(
            store.over_limit(Some("playing"), 1200),
            Vec::<String>::new()
        );
        assert_eq!(
            store.over_limit(Some("playing"), 1000),
            vec!["old".to_string()]
        );
        assert_eq!(
            store.over_limit(Some("playing"), 0),
            vec!["old".to_string(), "new".to_string()]
        );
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
        assert!(
            again.cached_track("srv:a", 0).is_some() && again.cached_track("srv:a", 1).is_none()
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod fetch_tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicBool;
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use super::{RemoteTrack, Store, fetch};

    const V1: &str = "\"v1\"";

    #[derive(Debug)]
    struct Req {
        range: Option<String>,
        if_range: Option<String>,
    }

    type Reply = Box<dyn FnOnce(&Req) -> Vec<u8> + Send>;

    /// Serves one scripted reply per connection on a private loopback port and returns the
    /// requests it saw. Stops early when the client makes fewer requests than scripted.
    fn serve(replies: Vec<Reply>) -> (String, JoinHandle<Vec<Req>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let thread = std::thread::spawn(move || {
            let mut seen = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(10);
            for reply in replies {
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(_) if Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(5))
                        }
                        Err(_) => return seen,
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if stream.read(&mut byte).unwrap_or(0) == 0 {
                        break;
                    }
                    head.push(byte[0]);
                }
                let text = String::from_utf8_lossy(&head).to_ascii_lowercase();
                let header = |name: &str| {
                    text.lines()
                        .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
                        .map(|v| v.trim().to_string())
                };
                let req = Req {
                    range: header("range"),
                    if_range: header("if-range"),
                };
                let _ = stream.write_all(&reply(&req));
                seen.push(req);
            }
            seen
        });
        (url, thread)
    }

    /// A raw response that declares `declared` body bytes and sends `body`.
    fn response(status: &str, headers: &[(&str, String)], declared: usize, body: &[u8]) -> Vec<u8> {
        let mut out =
            format!("HTTP/1.1 {status}\r\nconnection: close\r\ncontent-length: {declared}\r\n");
        for (name, value) in headers {
            out.push_str(&format!("{name}: {value}\r\n"));
        }
        out.push_str("\r\n");
        let mut out = out.into_bytes();
        out.extend_from_slice(body);
        out
    }

    fn full(object: &[u8], etag: Option<&str>) -> Reply {
        let object = object.to_vec();
        let headers: Vec<_> = etag.map(|e| ("etag", e.to_string())).into_iter().collect();
        Box::new(move |_| response("200 OK", &headers, object.len(), &object))
    }

    /// A 206 for the object from `start`, with `content_range` and `etag` as given.
    fn partial(
        object: &[u8],
        start: usize,
        content_range: Option<String>,
        etag: Option<&str>,
    ) -> Reply {
        let body = object[start..].to_vec();
        let mut headers: Vec<_> = etag.map(|e| ("etag", e.to_string())).into_iter().collect();
        headers.extend(content_range.map(|v| ("content-range", v)));
        Box::new(move |_| response("206 Partial Content", &headers, body.len(), &body))
    }

    fn range(start: usize, end: usize, total: &str) -> Option<String> {
        Some(format!("bytes {start}-{end}/{total}"))
    }

    /// A deterministic pseudo-random object, so a wrong splice cannot go unnoticed.
    fn object() -> Vec<u8> {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        (0..200_000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect()
    }

    struct Fixture {
        dir: PathBuf,
        part: PathBuf,
        dest: PathBuf,
        cancel: AtomicBool,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("oa-fetch-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self {
                part: dir.join("0.part"),
                dest: dir.join("0.m4a"),
                dir,
                cancel: AtomicBool::new(false),
            }
        }

        fn fetch(&self, url: &str) -> Result<u64, String> {
            fetch(
                url,
                "Bearer t",
                &self.part,
                &self.dest,
                &self.cancel,
                |_, _| {},
            )
        }

        /// Cuts a download off after `cut` bytes of `object`; returns how many the part holds.
        fn interrupt(&self, object: &[u8], cut: usize, etag: Option<&str>) -> usize {
            let headers: Vec<_> = etag.map(|e| ("etag", e.to_string())).into_iter().collect();
            let (url, server) = serve(vec![Box::new({
                let body = object[..cut].to_vec();
                let declared = object.len();
                move |_| response("200 OK", &headers, declared, &body)
            })]);
            assert!(self.fetch(&url).is_err());
            server.join().unwrap();
            let held = std::fs::metadata(&self.part).unwrap().len() as usize;
            assert_eq!(held, cut);
            assert!(!self.dest.exists());
            held
        }

        fn finish(self, object: &[u8]) {
            assert_eq!(std::fs::read(&self.dest).unwrap(), object);
            assert!(!self.part.exists());
            assert!(!super::disk::origin_path(&self.part).exists());
            std::fs::remove_dir_all(&self.dir).unwrap();
        }
    }

    #[test]
    fn a_valid_range_answer_continues_the_part() {
        let object = object();
        let fx = Fixture::new("valid");
        let half = fx.interrupt(&object, 70_000, Some(V1));
        let len = object.len();
        let (url, server) = serve(vec![partial(
            &object,
            half,
            range(half, len - 1, &len.to_string()),
            Some(V1),
        )]);
        assert_eq!(fx.fetch(&url), Ok(len as u64));
        let seen = server.join().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0].range.as_deref(),
            Some(format!("bytes={half}-").as_str())
        );
        assert_eq!(
            seen[0].if_range.as_deref(),
            Some(V1.to_ascii_lowercase().as_str())
        );
        fx.finish(&object);
    }

    #[test]
    fn a_part_without_validators_on_either_side_continues_when_the_range_checks_out() {
        let object = object();
        let len = object.len();
        let fx = Fixture::new("plain");
        let half = fx.interrupt(&object, 1_000, None);
        let (url, server) = serve(vec![partial(
            &object,
            half,
            range(half, len - 1, &len.to_string()),
            None,
        )]);
        assert_eq!(fx.fetch(&url), Ok(len as u64));
        assert_eq!(server.join().unwrap().len(), 1);
        fx.finish(&object);
    }

    #[test]
    fn an_invalid_range_answer_restarts_from_the_first_byte() {
        let object = object();
        let len = object.len();
        let half = 90_000;
        let total = len.to_string();
        let cases: Vec<(&str, Reply)> = vec![
            (
                "wrong offset",
                partial(
                    &object,
                    half + 10,
                    range(half + 10, len - 1, &total),
                    Some(V1),
                ),
            ),
            ("no content-range", partial(&object, half, None, Some(V1))),
            (
                "end before start",
                partial(
                    &object,
                    half,
                    Some(format!("bytes {half}-{}/{total}", half - 1)),
                    Some(V1),
                ),
            ),
            (
                "unknown total",
                partial(&object, half, range(half, len - 1, "*"), Some(V1)),
            ),
            (
                "other unit",
                partial(
                    &object,
                    half,
                    Some(format!("items {half}-{}/{total}", len - 1)),
                    Some(V1),
                ),
            ),
            (
                "changed total",
                partial(
                    &object,
                    half,
                    range(half, len, &(len + 1).to_string()),
                    Some(V1),
                ),
            ),
            (
                "length disagrees with range",
                partial(&object, half + 5, range(half, len - 1, &total), Some(V1)),
            ),
            (
                "changed validator",
                partial(&object, half, range(half, len - 1, &total), Some("\"v2\"")),
            ),
            (
                "missing validator",
                partial(&object, half, range(half, len - 1, &total), None),
            ),
        ];
        for (name, bad) in cases {
            let fx = Fixture::new("bad-range");
            fx.interrupt(&object, half, Some(V1));
            let (url, server) = serve(vec![bad, full(&object, Some("\"v2\""))]);
            assert_eq!(fx.fetch(&url), Ok(len as u64), "{name}");
            let seen = server.join().unwrap();
            assert_eq!(seen.len(), 2, "{name}");
            assert!(
                seen[0].range.is_some() && seen[1].range.is_none() && seen[1].if_range.is_none(),
                "{name}"
            );
            fx.finish(&object);
        }
    }

    #[test]
    fn a_full_answer_to_a_range_request_replaces_the_part() {
        let object = object();
        let fx = Fixture::new("full");
        fx.interrupt(&object, 50_000, Some(V1));
        let (url, server) = serve(vec![full(&object, Some("\"v2\""))]);
        assert_eq!(fx.fetch(&url), Ok(object.len() as u64));
        let seen = server.join().unwrap();
        assert_eq!((seen.len(), seen[0].range.is_some()), (1, true));
        fx.finish(&object);
    }

    #[test]
    fn an_unsatisfiable_range_discards_the_part_and_downloads_again() {
        let object = object();
        let fx = Fixture::new("416");
        fx.interrupt(&object, 50_000, Some(V1));
        let unsatisfiable: Reply = Box::new({
            let headers = vec![("content-range", format!("bytes */{}", object.len() - 1))];
            move |_| response("416 Range Not Satisfiable", &headers, 0, b"")
        });
        let (url, server) = serve(vec![unsatisfiable, full(&object, Some(V1))]);
        assert_eq!(fx.fetch(&url), Ok(object.len() as u64));
        let seen = server.join().unwrap();
        assert!(seen.len() == 2 && seen[0].range.is_some() && seen[1].range.is_none());
        fx.finish(&object);
    }

    #[test]
    fn truncated_data_is_never_published_and_the_next_try_continues() {
        let object = object();
        let len = object.len();
        let fx = Fixture::new("truncated");
        let first = fx.interrupt(&object, 40_000, Some(V1));
        let short: Reply = Box::new({
            let body = object[first..first + 30_000].to_vec();
            let headers = vec![
                ("etag", V1.to_string()),
                ("content-range", format!("bytes {first}-{}/{len}", len - 1)),
            ];
            let declared = len - first;
            move |_| response("206 Partial Content", &headers, declared, &body)
        });
        let (url, server) = serve(vec![short]);
        assert!(fx.fetch(&url).is_err());
        server.join().unwrap();
        assert!(!fx.dest.exists());
        let held = std::fs::metadata(&fx.part).unwrap().len() as usize;
        assert_eq!(held, first + 30_000);
        assert_eq!(std::fs::read(&fx.part).unwrap(), &object[..held]);

        let (url, server) = serve(vec![partial(
            &object,
            held,
            range(held, len - 1, &len.to_string()),
            Some(V1),
        )]);
        assert_eq!(fx.fetch(&url), Ok(len as u64));
        let seen = server.join().unwrap();
        assert_eq!(
            seen[0].range.as_deref(),
            Some(format!("bytes={held}-").as_str())
        );
        fx.finish(&object);
    }

    #[test]
    fn an_error_status_keeps_the_part_for_the_next_try() {
        let object = object();
        let fx = Fixture::new("503");
        fx.interrupt(&object, 40_000, Some(V1));
        let (url, server) = serve(vec![Box::new(|_| {
            response("503 Service Unavailable", &[], 0, b"")
        })]);
        assert_eq!(
            fx.fetch(&url),
            Err("The server answered HTTP 503.".to_string())
        );
        server.join().unwrap();
        assert_eq!(std::fs::metadata(&fx.part).unwrap().len(), 40_000);
        std::fs::remove_dir_all(&fx.dir).unwrap();
    }

    #[test]
    fn a_file_that_misses_the_announced_size_is_not_marked_finished() {
        let root = std::env::temp_dir().join(format!("oa-fetch-size-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = Store::at(&root);
        let track = |size| RemoteTrack {
            content_url: "/t".into(),
            start_offset: 0.0,
            duration: 1.0,
            mime_type: "audio/mp4".into(),
            size,
        };
        let mut book = crate::model::demo_books().remove(0);
        book.id = "srv:size".into();
        assert!(store.track_book(&book, &[track(10)], true, 1));
        let (_, dest) = store.part_and_final("srv:size", 0).unwrap();
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, b"123456789").unwrap();
        assert!(store.finish_track("srv:size", 0, 9).is_err());
        assert!(!store.is_complete("srv:size") && !dest.exists());
        std::fs::write(&dest, b"1234567890").unwrap();
        store.finish_track("srv:size", 0, 10).unwrap();
        assert!(store.is_complete("srv:size"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
