//! Downloading Audiobookshelf books for offline listening, and caching the tracks around the
//! playing position while a book streams.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hobel::Tx;

use super::State;
use super::storage::background;
use crate::downloads::{RemoteTrack, Store, CACHE_LIMIT_BYTES};
use crate::sources::SourceKind;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Job {
    book_id: String,
    track: usize,
    pinned: bool,
}

/// Downloads in progress and waiting, plus the shared store of finished files.
#[derive(Default)]
pub struct Downloads {
    pub store: Store,
    queue: VecDeque<Job>,
    inflight: Option<(Job, Arc<AtomicBool>)>,
    /// Bytes done and total of books the user downloads.
    progress: HashMap<String, (u64, u64)>,
    /// Books whose track list is on its way from the server.
    preparing: HashSet<String>,
    /// Download books over metered (mobile) networks too.
    pub allow_mobile: bool,
    /// The streaming book and track the cache last looked at.
    around: Option<(String, usize)>,
}

/// What the book page and menu show about a book's download.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DownloadStatus {
    /// Not downloadable: a local or demo book, or no download folder.
    Unavailable,
    NotDownloaded,
    /// Waiting for its track list or for Wi-Fi.
    Waiting,
    /// Share of bytes done, 0 to 1.
    Downloading(f32),
    Downloaded,
}

impl Downloads {
    pub fn new(store: Store) -> Self {
        Self { store, ..Self::default() }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl State {
    pub fn download_status(&self, id: &str) -> DownloadStatus {
        let downloads = &self.downloads;
        let server = self.book(id).is_some_and(|b| b.source_kind == SourceKind::Server);
        if !server || !downloads.store.enabled() {
            return DownloadStatus::Unavailable;
        }
        if downloads.store.is_pinned(id) && downloads.store.is_complete(id) {
            return DownloadStatus::Downloaded;
        }
        if let Some(&(done, total)) = downloads.progress.get(id) {
            return DownloadStatus::Downloading(if total > 0 { done as f32 / total as f32 } else { 0.0 });
        }
        if downloads.preparing.contains(id) || downloads.store.is_pinned(id) {
            return DownloadStatus::Waiting;
        }
        DownloadStatus::NotDownloaded
    }

    /// Whether pinned downloads may use the current network.
    fn download_network_ok(&self) -> bool {
        self.network_status.online() && (!self.network_status.metered() || self.downloads.allow_mobile)
    }

    /// Starts downloading a server book for offline listening.
    pub fn download_book(&mut self, id: String, tx: &mut Tx) {
        self.active_dialog = None;
        let Some(book) = self.book(&id).cloned() else { return };
        let (Some(remote_id), Some(client), Some(handle)) =
            (book.remote_id.clone(), self.client_for(&book.source_id), self.handle.clone())
        else {
            self.toast(crate::t!("toast.sign_in_to_download"), tx);
            return;
        };
        if !self.downloads.preparing.insert(id.clone()) {
            return;
        }
        if !self.download_network_ok() {
            self.toast(crate::t!("toast.download_waits_for_wifi"), tx);
        }
        let store = self.downloads.store.clone();
        background("download-prepare", async move {
            let result = client.fetch_item_tracks(&remote_id).await;
            let saved = match &result {
                Ok(tracks) if store.track_book(&book, tracks, true, now_ms()) => {
                    store.save(&book.id).err()
                }
                Ok(_) => Some(crate::t!("toast.nothing_to_download").to_owned()),
                Err(error) => Some(error.to_string()),
            };
            handle.update_if(move |state, tx| {
                state.downloads.preparing.remove(&id);
                if let Some(error) = saved {
                    state.toast(crate::tf!("toast.download_failed", "error" => error), tx);
                    return true;
                }
                state.queue_missing_tracks(&id, true, false);
                state.pump_downloads();
                true
            });
        });
    }

    /// Removes a downloaded book. While it plays, its files stay as listening cache.
    pub fn remove_download(&mut self, id: &str, tx: &mut Tx) {
        self.active_dialog = None;
        self.downloads.queue.retain(|job| job.book_id != id || !job.pinned);
        self.downloads.progress.remove(id);
        if let Some((job, cancel)) = &self.downloads.inflight
            && job.book_id == id
            && job.pinned
        {
            cancel.store(true, Ordering::Relaxed);
        }
        let store = self.downloads.store.clone();
        if self.player.book().is_some_and(|b| b.id == id) {
            store.set_pinned(id, false);
            let id = id.to_owned();
            background("download-unpin", async move {
                let _ = store.save(&id);
            });
        } else if let Some(folder) = store.forget(id) {
            Self::delete_folders(vec![folder]);
        }
        self.toast(crate::t!("toast.download_removed"), tx);
    }

    /// Removes every cached book except the playing one. Downloads stay.
    pub fn clear_listening_cache(&mut self, tx: &mut Tx) {
        let playing = self.player.book().map(|b| b.id.clone());
        let store = &self.downloads.store;
        let folders = store
            .manifests()
            .into_iter()
            .filter(|m| !m.pinned && Some(&m.book.id) != playing.as_ref())
            .filter_map(|m| store.forget(&m.book.id))
            .collect();
        Self::delete_folders(folders);
        self.toast(crate::t!("toast.cache_cleared"), tx);
    }

    fn delete_folders(folders: Vec<std::path::PathBuf>) {
        if folders.is_empty() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        background("download-delete", async move {
            Store::delete_files(folders);
        });
    }

    fn queue_missing_tracks(&mut self, id: &str, pinned: bool, front: bool) {
        let Some(manifest) = self.downloads.store.manifest(id) else { return };
        let total: u64 = manifest.tracks.iter().map(|t| t.size).sum();
        if pinned {
            self.downloads.progress.insert(id.to_owned(), (manifest.bytes_on_disk(), total));
        }
        for (track, file) in manifest.tracks.iter().enumerate() {
            if !file.complete {
                self.enqueue_download(Job { book_id: id.to_owned(), track, pinned }, front);
            }
        }
    }

    fn enqueue_download(&mut self, job: Job, front: bool) {
        let same = |queued: &Job| queued.book_id == job.book_id && queued.track == job.track;
        if self.downloads.inflight.as_ref().is_some_and(|(running, _)| same(running)) {
            return;
        }
        if let Some(existing) = self.downloads.queue.iter_mut().find(|queued| same(queued)) {
            existing.pinned |= job.pinned;
            return;
        }
        if front {
            self.downloads.queue.push_front(job);
        } else {
            self.downloads.queue.push_back(job);
        }
    }

    /// While a server book streams, keeps the playing track and the next one on disk.
    pub(super) fn cache_around_playback(&mut self) {
        let Some((book, tracks, current)) = self.player.streaming() else { return };
        if self.downloads.around.as_ref().is_some_and(|(id, t)| *id == book.id && *t == current) {
            return;
        }
        self.downloads.around = Some((book.id.clone(), current));
        let (book, id) = (book.clone(), book.id.clone());
        let remote: Vec<RemoteTrack> = tracks
            .iter()
            .map(|t| RemoteTrack {
                content_url: t.content_url.clone(),
                start_offset: t.start_offset,
                duration: t.duration,
                mime_type: t.mime_type.clone(),
                size: 0,
            })
            .collect();
        let count = remote.len();
        let store = self.downloads.store.clone();
        if store.manifest(&id).is_none() && !store.track_book(&book, &remote, false, now_ms()) {
            return;
        }
        store.touch(&id, now_ms());
        for track in [current + 1, current].into_iter().filter(|&t| t < count) {
            if store.cached_track(&id, track).is_none() {
                self.enqueue_download(Job { book_id: id.clone(), track, pinned: false }, true);
            }
        }
        self.pump_downloads();
    }

    /// Starts the next allowed download if none is running.
    pub(super) fn pump_downloads(&mut self) {
        if self.downloads.inflight.is_some() || !self.network_status.online() {
            return;
        }
        let pinned_ok = self.download_network_ok();
        let Some(index) = self.downloads.queue.iter().position(|job| !job.pinned || pinned_ok) else {
            return;
        };
        let job = self.downloads.queue.remove(index).expect("queued job");
        self.start_download(job);
    }

    #[cfg(target_arch = "wasm32")]
    fn start_download(&mut self, _job: Job) {}

    #[cfg(not(target_arch = "wasm32"))]
    fn start_download(&mut self, job: Job) {
        let store = self.downloads.store.clone();
        let manifest = store.manifest(&job.book_id);
        let paths = store.part_and_final(&job.book_id, job.track);
        let stream = manifest.as_ref().and_then(|m| {
            let client = self.client_for(&m.book.source_id)?;
            client.stream(&m.tracks[job.track].content_url).ok()
        });
        let (Some(handle), Some((part, dest)), Some(stream)) = (self.handle.clone(), paths, stream)
        else {
            self.pump_downloads();
            return;
        };
        let done_before = manifest.map_or(0, |m| m.bytes_on_disk());
        let cancel = Arc::new(AtomicBool::new(false));
        self.downloads.inflight = Some((job.clone(), cancel.clone()));
        let progress_handle = handle.clone();
        let pinned = job.pinned;
        let book_id = job.book_id.clone();
        let started = background("download", async move {
            let mut last = std::time::Instant::now();
            let result = crate::downloads::fetch(
                &stream.url,
                &stream.authorization,
                &part,
                &dest,
                &cancel,
                |done, _| {
                    if pinned && last.elapsed().as_millis() >= 250 {
                        last = std::time::Instant::now();
                        let id = book_id.clone();
                        progress_handle.update_if(move |state, _| {
                            state.download_progress(&id, done_before + done)
                        });
                    }
                },
            )
            .and_then(|size| store.finish_track(&job.book_id, job.track, size).map(|()| size));
            handle.update_if(move |state, tx| {
                state.download_finished(job, result, tx);
                true
            });
        });
        if !started {
            self.downloads.inflight = None;
        }
    }

    fn download_progress(&mut self, id: &str, done: u64) -> bool {
        match self.downloads.progress.get_mut(id) {
            Some(entry) => {
                entry.0 = done.min(entry.1.max(done));
                true
            }
            None => false,
        }
    }

    fn download_finished(&mut self, job: Job, result: Result<u64, String>, tx: &mut Tx) {
        self.downloads.inflight = None;
        match result {
            Ok(_) => {
                if self.player.adopt_cached(&job.book_id, job.track) {
                    self.playback_changed(tx);
                }
                if let Some(manifest) = self.downloads.store.manifest(&job.book_id) {
                    let total = manifest.tracks.iter().map(|t| t.size).sum::<u64>();
                    if manifest.complete() {
                        if self.downloads.progress.remove(&job.book_id).is_some() {
                            self.toast(
                                crate::tf!("toast.download_done", "title" => manifest.book.title),
                                tx,
                            );
                        }
                    } else if let Some(entry) = self.downloads.progress.get_mut(&job.book_id) {
                        *entry = (manifest.bytes_on_disk(), total.max(manifest.bytes_on_disk()));
                    }
                }
                self.evict_cache();
            }
            Err(error) if error == "cancelled" => {}
            Err(error) => {
                if job.pinned && self.network_status.online() {
                    self.downloads.progress.remove(&job.book_id);
                    self.downloads.queue.retain(|queued| queued.book_id != job.book_id);
                    self.toast(crate::tf!("toast.download_failed", "error" => error), tx);
                } else if job.pinned {
                    self.enqueue_download(job, true);
                } else {
                    self.downloads.around = None;
                }
            }
        }
        self.pump_downloads();
    }

    fn evict_cache(&mut self) {
        let playing = self.player.book().map(|b| b.id.clone());
        let store = &self.downloads.store;
        let folders = store
            .over_limit(playing.as_deref(), CACHE_LIMIT_BYTES)
            .into_iter()
            .filter_map(|id| store.forget(&id))
            .collect();
        Self::delete_folders(folders);
    }

    /// Plays a fully downloaded server book from disk, with or without a network.
    pub(super) fn play_downloaded(&mut self, book: crate::model::Book, at: Option<f64>, tx: &mut Tx) -> bool {
        let store = &self.downloads.store;
        let Some(manifest) = store.manifest(&book.id).filter(|m| m.complete()) else { return false };
        let tracks: Vec<crate::local::LocalTrack> = manifest
            .tracks
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                let path = store.cached_track(&book.id, i)?;
                Some(crate::local::LocalTrack::from_persisted(
                    path.to_string_lossy().into_owned(),
                    None,
                    manifest.book.title.clone(),
                    t.start_offset,
                    t.duration,
                    Some(t.size),
                    None,
                    Some(true),
                ))
            })
            .collect();
        if tracks.len() != manifest.tracks.len() {
            return false;
        }
        let position = at
            .unwrap_or_else(|| {
                if crate::model::reached_end(book.position, book.duration) { 0.0 } else { book.position }
            })
            .clamp(0.0, book.duration.max(0.0));
        let index = tracks.iter().rposition(|t| position >= t.start_offset).unwrap_or(0);
        let path = tracks[index].path.clone();
        store.touch(&book.id, now_ms());
        match self.player.play_local_book(book, tracks, path, index, Some(position), tx.clock()) {
            Ok(()) => {
                self.playback_changed(tx);
                true
            }
            Err(error) => {
                self.toast(error, tx);
                true
            }
        }
    }

    /// After the stored books load: shows downloaded books of servers whose catalog has not
    /// arrived (offline), and resumes unfinished downloads.
    pub(super) fn downloads_loaded(&mut self) {
        let mut added = false;
        for manifest in self.downloads.store.manifests() {
            let id = manifest.book.id.clone();
            if manifest.pinned && !manifest.complete() {
                self.queue_missing_tracks(&id, true, false);
            }
            if !manifest.complete()
                || !self.server_sources.iter().any(|s| s.id == manifest.book.source_id && s.enabled)
            {
                continue;
            }
            let mut book = manifest.book;
            self.restore_position(&mut book);
            let books = self.source_books.entry(book.source_id.clone()).or_default();
            if !books.iter().any(|b| b.id == id) {
                books.push(book);
                added = true;
            }
        }
        if added {
            self.rebuild_merged_catalog();
        }
        self.pump_downloads();
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod live_tests {
    use std::sync::atomic::AtomicBool;

    use crate::api::Client;
    use crate::downloads::{fetch, Store};
    use crate::sources::{tag_server_book, SourceKind};
    use crate::state::State;

    /// Downloads a real book from the Audiobookshelf dev server (see `scripts/dev-library.sh`),
    /// resumes a cut-off download, and plays the book with the network marked offline.
    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn a_downloaded_book_resumes_and_plays_offline() {
        let Some(password) = std::env::var("OPENAUDIBLE_TEST_PASSWORD").ok().filter(|p| !p.is_empty())
        else {
            eprintln!("Set OPENAUDIBLE_TEST_PASSWORD to test downloads against Audiobookshelf.");
            return;
        };
        let server = std::env::var("OPENAUDIBLE_TEST_SERVER")
            .unwrap_or_else(|_| "http://127.0.0.1:13378".into());
        let username = std::env::var("OPENAUDIBLE_TEST_USERNAME").unwrap_or_else(|_| "dev".into());
        let (client, book, tracks) = pollster::block_on(async {
            let account = Client::new(&server).unwrap().login(&username, &password).await.unwrap();
            let client = Client::authorized(&account.session).unwrap();
            let library = client.fetch_libraries().await.unwrap().remove(0);
            let raw = client
                .fetch_library_items(&library.id)
                .await
                .unwrap()
                .into_iter()
                .min_by(|a, b| a.duration.total_cmp(&b.duration))
                .unwrap();
            let remote = raw.remote_id.clone().unwrap();
            let book = tag_server_book(client.fetch_item_detail(&remote).await.unwrap(), "srv-1", "ABS");
            let tracks = client.fetch_item_tracks(&remote).await.unwrap();
            (client, book, tracks)
        });
        assert!(!tracks.is_empty() && tracks.iter().all(|t| t.size > 0));

        let root = std::env::temp_dir().join(format!("oa-live-downloads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = Store::at(&root);
        assert!(store.track_book(&book, &tracks, true, 1));
        let cancel = AtomicBool::new(false);
        for (i, track) in tracks.iter().enumerate() {
            let (part, dest) = store.part_and_final(&book.id, i).unwrap();
            let stream = client.stream(&track.content_url).unwrap();
            if i == 0 {
                // A download cut off half-way continues from where it stopped.
                fetch(&stream.url, &stream.authorization, &part, &dest, &cancel, |_, _| {}).unwrap();
                let bytes = std::fs::read(&dest).unwrap();
                std::fs::remove_file(&dest).unwrap();
                std::fs::write(&part, &bytes[..bytes.len() / 2]).unwrap();
            }
            let size = fetch(&stream.url, &stream.authorization, &part, &dest, &cancel, |_, _| {}).unwrap();
            assert_eq!(size, track.size);
            assert_eq!(std::fs::metadata(&dest).unwrap().len(), track.size);
            store.finish_track(&book.id, i, size).unwrap();
        }
        assert!(store.is_complete(&book.id));

        let mut state = State::default();
        state.downloads = super::Downloads::new(store.clone());
        state.player.files = store;
        state.network_status = hobel::connectivity::NetworkStatus {
            online: false,
            ..hobel::connectivity::NetworkStatus::unknown()
        };
        state.source_books.insert("srv-1".into(), vec![book.clone()]);
        state.server_sources.push(crate::sources::ServerSourceConfig {
            id: "srv-1".into(),
            name: "ABS".into(),
            server: server.clone(),
            username,
            library_id: None,
            library_name: None,
            enabled: true,
        });
        state.rebuild_merged_catalog();
        let mut app = hobel::test::TestApp::phone(state, crate::spec().view);
        let id = book.id.clone();
        app.runtime_mut().update(move |s, tx| s.play_book(&id, None, tx));
        let playing = app.state().player.book().unwrap();
        assert_eq!(playing.id, book.id);
        assert_eq!(playing.source_kind, SourceKind::Server);
        assert!(app.state().player.error.is_none(), "{:?}", app.state().player.error);
        assert!(app.state().toast_msg.is_none(), "{:?}", app.state().toast_msg);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
