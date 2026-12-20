//! Downloading Audiobookshelf books for offline listening, and caching the tracks around the
//! playing position while a book streams.

#[cfg(not(target_arch = "wasm32"))]
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::AtomicBool;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::Ordering;

#[cfg(not(target_arch = "wasm32"))]
use hobel::Tx;

#[cfg(not(target_arch = "wasm32"))]
use super::State;
#[cfg(not(target_arch = "wasm32"))]
use super::storage::background;
use crate::downloads::Store;
#[cfg(not(target_arch = "wasm32"))]
use crate::downloads::{CACHE_LIMIT_BYTES, RemoteTrack};
#[cfg(not(target_arch = "wasm32"))]
use crate::sources::SourceKind;

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, PartialEq, Eq)]
struct Job {
    book_id: String,
    track: usize,
    pinned: bool,
    generation: u64,
}

/// Downloads in progress and waiting, plus the shared store of finished files.
#[derive(Default)]
pub struct Downloads {
    pub store: Store,
    #[cfg(not(target_arch = "wasm32"))]
    queue: VecDeque<Job>,
    #[cfg(not(target_arch = "wasm32"))]
    inflight: Option<(Job, Arc<AtomicBool>)>,
    /// `(book_id, track, done_bytes_for_track, server_total_for_track)` while active.
    #[cfg(not(target_arch = "wasm32"))]
    inflight_progress: Option<(String, usize, u64, Option<u64>)>,
    #[cfg(not(target_arch = "wasm32"))]
    /// Books whose track list is on its way from the server.
    preparing: HashMap<String, Arc<AtomicBool>>,
    #[cfg(not(target_arch = "wasm32"))]
    /// Books whose last pinned download attempt failed, with the error message.
    failed: HashMap<String, String>,
    /// Download books over metered (mobile) networks too.
    pub allow_mobile: bool,
    /// Pending confirmation in Settings to remove all downloaded books.
    pub confirm_remove_all: bool,
    #[cfg(not(target_arch = "wasm32"))]
    /// The streaming book and track the cache last looked at.
    around: Option<(String, usize)>,
    #[cfg(not(target_arch = "wasm32"))]
    /// Last streaming window seen, used to reset `evicted_in_window` on switch.
    last_window: Option<(String, usize)>,
    #[cfg(not(target_arch = "wasm32"))]
    /// Tracks evicted during the active streaming window so oversized windows do not loop.
    evicted_in_window: HashSet<(String, usize)>,
    #[cfg(not(target_arch = "wasm32"))]
    /// Last `(book_id, track)` whose recency was saved to disk.
    last_touched: Option<(String, usize)>,
}

/// What the book page, menu and Settings show about a book's download.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DownloadStatus {
    /// Not downloadable: a local or demo book, or no download folder.
    Unavailable,
    NotDownloaded,
    /// Fetching track list or saving initial manifest.
    Preparing,
    /// Queued behind other downloads; eligible to run.
    Queued,
    /// Waiting for Wi-Fi (or an eligible network / sign-in).
    WaitingForWifi,
    /// Actively transferring; `Some(0.0..=1.0)` when total is known, `None` when unknown.
    Downloading(Option<f32>),
    /// Last attempt failed; user can retry or remove.
    Failed,
    Downloaded,
}

/// Summary row for a downloaded, active, waiting, or failed book in Settings.
#[derive(Clone, Debug)]
pub struct DownloadEntry {
    pub book_id: String,
    pub title: String,
    pub author: String,
    pub status: DownloadStatus,
    pub bytes_on_disk: u64,
    pub total_bytes: Option<u64>,
    pub error: Option<String>,
}

impl Downloads {
    pub fn new(store: Store) -> Self {
        Self {
            store,
            ..Self::default()
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[cfg(not(target_arch = "wasm32"))]
impl State {
    /// Returns `(bytes_done_or_on_disk, known_total_bytes)` for `id`.
    pub fn download_progress_bytes(&self, id: &str) -> (u64, Option<u64>) {
        let Some(manifest) = self.downloads.store.manifest(id) else {
            return (0, None);
        };
        #[cfg(not(target_arch = "wasm32"))]
        let inflight = self
            .downloads
            .inflight_progress
            .as_ref()
            .filter(|(book_id, ..)| book_id == id)
            .map(|(_, track, done, total)| (*track, *done, *total));
        #[cfg(target_arch = "wasm32")]
        let inflight: Option<(usize, u64, Option<u64>)> = None;

        let mut done = 0_u64;
        let mut total = 0_u64;
        let mut all_known = !manifest.tracks.is_empty();
        for (idx, track) in manifest.tracks.iter().enumerate() {
            if !track.complete
                && let Some((active_track, active_done, active_total)) = inflight
                && idx == active_track
            {
                done += active_done.max(track.part_size);
                if let Some(t) = active_total.or_else(|| (track.size > 0).then_some(track.size)) {
                    total += t;
                } else {
                    all_known = false;
                }
            } else {
                done += track.bytes_on_disk();
                if track.complete || track.size > 0 {
                    total += track.size;
                } else {
                    all_known = false;
                }
            }
        }
        (done, (all_known && total > 0).then_some(total))
    }

    pub fn download_status(&self, id: &str) -> DownloadStatus {
        let downloads = &self.downloads;
        let Some(book) = self.book(id) else {
            return DownloadStatus::Unavailable;
        };
        if book.source_kind != SourceKind::Server
            || book.ebook_only
            || !self.can_download_from(&book.source_id)
            || !downloads.store.enabled()
        {
            return DownloadStatus::Unavailable;
        }
        if downloads.store.is_pinned(id) && downloads.store.is_complete(id) {
            return DownloadStatus::Downloaded;
        }
        if downloads.preparing.contains_key(id) {
            return DownloadStatus::Preparing;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((job, cancel)) = &downloads.inflight
            && job.book_id == id
            && job.pinned
            && !cancel.load(Ordering::Acquire)
        {
            let (done, total) = self.download_progress_bytes(id);
            let share = total
                .filter(|&t| t > 0)
                .map(|t| (done as f64 / t as f64).clamp(0.0, 1.0) as f32);
            return DownloadStatus::Downloading(share);
        }
        if downloads.failed.contains_key(id) {
            return DownloadStatus::Failed;
        }
        if downloads.store.is_pinned(id) {
            #[cfg(not(target_arch = "wasm32"))]
            {
                return if self.download_network_ok() {
                    DownloadStatus::Queued
                } else {
                    DownloadStatus::WaitingForWifi
                };
            }
            #[cfg(target_arch = "wasm32")]
            return DownloadStatus::Unavailable;
        }
        DownloadStatus::NotDownloaded
    }

    pub fn download_entries(&self) -> Vec<DownloadEntry> {
        let mut ids: BTreeSet<String> = BTreeSet::new();
        for manifest in self.downloads.store.manifests() {
            if manifest.pinned {
                ids.insert(manifest.book.id);
            }
        }
        ids.extend(self.downloads.preparing.keys().cloned());
        ids.extend(self.downloads.failed.keys().cloned());

        let mut entries: Vec<DownloadEntry> = ids
            .into_iter()
            .filter_map(|id| {
                let status = self.download_status(&id);
                if matches!(
                    status,
                    DownloadStatus::Unavailable | DownloadStatus::NotDownloaded
                ) {
                    return None;
                }
                let manifest = self.downloads.store.manifest(&id);
                let book = self
                    .book(&id)
                    .or_else(|| manifest.as_ref().map(|m| &m.book))?;
                let (done, total_bytes) = self.download_progress_bytes(&id);
                let on_disk = manifest.as_ref().map_or(0, |m| m.bytes_on_disk());
                Some(DownloadEntry {
                    book_id: id.clone(),
                    title: book.title.clone(),
                    author: book.author.clone(),
                    status,
                    bytes_on_disk: done.max(on_disk),
                    total_bytes,
                    error: self.downloads.failed.get(&id).cloned(),
                })
            })
            .collect();
        entries.sort_by(|a, b| {
            let a_done = a.status == DownloadStatus::Downloaded;
            let b_done = b.status == DownloadStatus::Downloaded;
            (a_done, &a.title, &a.book_id).cmp(&(b_done, &b.title, &b.book_id))
        });
        entries
    }

    pub fn request_remove_all_downloads(&mut self) {
        self.downloads.confirm_remove_all = true;
    }

    pub fn cancel_remove_all_downloads(&mut self) {
        self.downloads.confirm_remove_all = false;
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl State {
    /// Whether pinned downloads may use the current network.
    fn download_network_ok(&self) -> bool {
        self.network_status.online()
            && (!self.network_status.metered() || self.downloads.allow_mobile)
    }

    /// Starts downloading a server book for offline listening.
    pub fn download_book(&mut self, id: String, tx: &mut Tx) {
        self.active_dialog = None;
        self.downloads.failed.remove(&id);
        let Some(mut book) = self.book(&id).cloned() else {
            return;
        };
        if book.ebook_only {
            return;
        }
        if !self.downloads.store.enabled() || self.downloads.preparing.contains_key(&id) {
            return;
        }
        if !self.network_status.online()
            && let Some(manifest) = self.downloads.store.manifest(&id)
        {
            self.downloads.store.set_pinned(&id, true);
            let store = self.downloads.store.clone();
            let save_id = id.clone();
            background("download-manifest", async move {
                let _ = store.save(&save_id);
            });
            self.queue_missing_tracks(&id, true, false, manifest.generation);
            self.toast(crate::t!("toast.download_waits_for_wifi"), tx);
            return;
        }
        if !self.can_download_from(&book.source_id) {
            self.toast(crate::t!("podcast.download_permission_denied"), tx);
            return;
        }
        let (Some(remote_id), Some(client), Some(handle)) = (
            book.remote_id.clone(),
            self.client_for(&book.source_id),
            self.handle.clone(),
        ) else {
            self.toast(crate::t!("toast.sign_in_to_download"), tx);
            return;
        };
        if !self.download_network_ok() {
            self.toast(crate::t!("toast.download_waits_for_wifi"), tx);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.downloads.preparing.insert(id.clone(), cancel.clone());
        let pending = id.clone();
        if !background("download-prepare", async move {
            let result = match &book.episode_id {
                Some(ep_id) => client.fetch_episode_tracks(&remote_id, ep_id).await,
                None => client.fetch_item_tracks(&remote_id).await,
            };
            handle.update_if(move |state, tx| {
                if cancel.load(Ordering::Acquire) {
                    return false;
                }
                state.downloads.preparing.remove(&id);
                if state.client_for(&book.source_id).is_none() {
                    return false;
                }
                let store = state.downloads.store.clone();
                let update = match result {
                    Ok((chapters, tracks)) => {
                        book.chapter_count = chapters.len();
                        book.chapters = chapters;
                        match store.upsert_book(&book, &tracks, true, now_ms()) {
                            Some(update) => Ok(update),
                            None => Err(crate::t!("toast.nothing_to_download").to_owned()),
                        }
                    }
                    Err(error) => {
                        if matches!(error, crate::api::Error::Http(401)) {
                            state.expire_server_session(&book.source_id);
                        }
                        Err(error.to_string())
                    }
                };
                let update = match update {
                    Ok(update) => update,
                    Err(error) => {
                        state.downloads.failed.insert(id.clone(), error.clone());
                        state.toast(crate::tf!("toast.download_failed", "error" => error), tx);
                        return true;
                    }
                };
                state.retire_stale_jobs(&id, update.generation);
                state.delete_paths(update.stale_files);
                let Some(handle) = state.handle.clone() else {
                    return false;
                };
                let key = id.clone();
                let expected_gen = update.generation;
                if !background("download-manifest", async move {
                    let saved = store.save(&id);
                    handle.update_if(move |state, tx| {
                        let Some(manifest) = state.downloads.store.manifest(&id) else {
                            return false;
                        };
                        if !manifest.pinned || manifest.generation != expected_gen {
                            return false;
                        }
                        if let Err(error) = saved {
                            state.downloads.store.set_pinned(&id, false);
                            state.downloads.failed.insert(id.clone(), error.clone());
                            state.toast(crate::tf!("toast.download_failed", "error" => error), tx);
                        } else {
                            state.queue_missing_tracks(&id, true, false, expected_gen);
                            state.pump_downloads();
                        }
                        true
                    });
                }) {
                    state.downloads.store.set_pinned(&key, false);
                    state.toast(crate::t!("toast.sync_start_error"), tx);
                }
                true
            });
        }) {
            self.downloads.preparing.remove(&pending);
            self.toast(crate::t!("toast.sync_start_error"), tx);
        }
    }

    pub fn retry_download(&mut self, id: &str, tx: &mut Tx) {
        self.downloads.failed.remove(id);
        self.download_book(id.to_owned(), tx);
    }

    pub(super) fn cancel_source_downloads(&mut self, source: &str, remove: bool) {
        let prefix = format!("{source}:");
        self.downloads.preparing.retain(|id, cancel| {
            if !id.starts_with(&prefix) {
                return true;
            }
            cancel.store(true, Ordering::Release);
            false
        });
        self.downloads
            .queue
            .retain(|job| !job.book_id.starts_with(&prefix));
        self.downloads
            .failed
            .retain(|id, _| !id.starts_with(&prefix));
        if let Some((job, cancel)) = &self.downloads.inflight
            && job.book_id.starts_with(&prefix)
        {
            cancel.store(true, Ordering::Release);
        }
        self.downloads.around = None;
        self.downloads.last_window = None;
        self.downloads.evicted_in_window.clear();
        if remove {
            let store = &self.downloads.store;
            let folders = store
                .manifests()
                .into_iter()
                .filter(|m| m.book.source_id == source)
                .filter_map(|m| store.forget(&m.book.id))
                .collect();
            self.delete_folders(folders);
        }
    }

    pub(super) fn enforce_download_policy(&mut self) {
        if let Some((job, cancel)) = &self.downloads.inflight
            && (!self.network_status.online() || (job.pinned && !self.download_network_ok()))
        {
            cancel.store(true, Ordering::Release);
        }
        self.resume_unscheduled_pinned();
        self.pump_downloads();
    }

    fn resume_unscheduled_pinned(&mut self) {
        for manifest in self.downloads.store.manifests() {
            let id = &manifest.book.id;
            if !manifest.pinned
                || manifest.complete()
                || self.downloads.preparing.contains_key(id)
                || self.downloads.failed.contains_key(id)
                || self.client_for(&manifest.book.source_id).is_none()
            {
                continue;
            }
            let has_pending = self
                .downloads
                .inflight
                .as_ref()
                .is_some_and(|(job, cancel)| {
                    job.pinned && job.book_id == *id && !cancel.load(Ordering::Acquire)
                })
                || self
                    .downloads
                    .queue
                    .iter()
                    .any(|job| job.pinned && job.book_id == *id);
            if !has_pending {
                let id = id.clone();
                self.queue_missing_tracks(&id, true, false, manifest.generation);
            }
        }
    }

    /// Removes a downloaded book. While it plays, its files stay as listening cache,
    /// subject to the cache budget.
    pub fn remove_download(&mut self, id: &str, tx: &mut Tx) {
        self.active_dialog = None;
        self.downloads.failed.remove(id);
        if let Some(cancel) = self.downloads.preparing.remove(id) {
            cancel.store(true, Ordering::Release);
        }
        if self
            .downloads
            .around
            .as_ref()
            .is_some_and(|(a_id, _)| a_id == id)
        {
            self.downloads.around = None;
        }
        self.downloads
            .queue
            .retain(|job| job.book_id != id || !job.pinned);
        if let Some((job, cancel)) = &self.downloads.inflight
            && job.book_id == id
            && job.pinned
        {
            cancel.store(true, Ordering::Release);
        }
        let store = self.downloads.store.clone();
        if self.player.book().is_some_and(|b| b.id == id) {
            store.set_pinned(id, false);
            let save_id = id.to_owned();
            background("download-unpin", async move {
                let _ = store.save(&save_id);
            });
            self.evict_cache();
        } else if let Some(folder) = store.forget(id) {
            self.delete_folders(vec![folder]);
        }
        self.toast(crate::t!("toast.download_removed"), tx);
    }

    /// Removes every pinned download, leaving listening cache intact. A playing downloaded
    /// book is unpinned and remains buffered until stopped, subject to the cache budget.
    pub fn confirm_remove_all_downloads(&mut self, tx: &mut Tx) {
        self.downloads.confirm_remove_all = false;
        self.downloads.failed.clear();
        for (_, cancel) in self.downloads.preparing.drain() {
            cancel.store(true, Ordering::Release);
        }
        self.downloads.queue.retain(|job| !job.pinned);
        if let Some((job, cancel)) = &self.downloads.inflight
            && job.pinned
        {
            cancel.store(true, Ordering::Release);
        }
        let playing_id = self.player.book().map(|b| b.id.clone());
        let store = self.downloads.store.clone();
        let mut folders = Vec::new();
        let mut unpinned_playing = None;
        for manifest in store.manifests() {
            if !manifest.pinned {
                continue;
            }
            if playing_id.as_deref() == Some(manifest.book.id.as_str()) {
                store.set_pinned(&manifest.book.id, false);
                unpinned_playing = Some(manifest.book.id);
            } else if let Some(folder) = store.forget(&manifest.book.id) {
                folders.push(folder);
            }
        }
        if let Some(save_id) = unpinned_playing {
            let store_save = store.clone();
            background("download-unpin", async move {
                let _ = store_save.save(&save_id);
            });
        }
        self.delete_folders(folders);
        self.evict_cache();
        self.toast(crate::t!("toast.downloads_removed"), tx);
    }

    /// Removes every cached track except the currently playing track. Downloads stay.
    pub fn clear_listening_cache(&mut self, tx: &mut Tx) {
        self.downloads.around = None;
        self.downloads.last_window = None;
        self.downloads.evicted_in_window.clear();
        let keep_owned = self.player.active_track().map(|(id, t)| (id.to_owned(), t));
        let keep = keep_owned.as_ref().map(|(id, t)| (id.as_str(), *t));
        self.downloads.queue.retain(|job| {
            job.pinned
                || keep.is_some_and(|(k_id, k_idx)| k_id == job.book_id && k_idx == job.track)
        });
        if let Some((job, cancel)) = &self.downloads.inflight
            && !job.pinned
            && keep.is_none_or(|(k_id, k_idx)| k_id != job.book_id || k_idx != job.track)
        {
            cancel.store(true, Ordering::Release);
        }
        let plan = self.downloads.store.clear_cache(keep);
        self.apply_eviction(plan);
        self.toast(crate::t!("toast.cache_cleared"), tx);
    }

    fn delete_folders(&self, folders: Vec<std::path::PathBuf>) {
        if folders.is_empty() {
            return;
        }
        let store = self.downloads.store.clone();
        background("download-delete", async move {
            store.delete_files(folders);
        });
    }

    fn delete_paths(&self, paths: Vec<std::path::PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let store = self.downloads.store.clone();
        background("download-clean", async move {
            store.delete_paths(paths);
        });
    }

    fn apply_eviction(&self, plan: crate::downloads::EvictionPlan) {
        if plan.files.is_empty() && plan.folders.is_empty() && plan.save_books.is_empty() {
            return;
        }
        let store = self.downloads.store.clone();
        background("cache-evict", async move {
            store.apply_eviction(plan);
        });
    }

    fn retire_stale_jobs(&mut self, book_id: &str, generation: u64) {
        self.downloads
            .queue
            .retain(|job| job.book_id != book_id || job.generation == generation);
        if let Some((job, cancel)) = &self.downloads.inflight
            && job.book_id == book_id
            && job.generation != generation
        {
            cancel.store(true, Ordering::Release);
        }
    }

    fn is_job_pending(&self, book_id: &str, track: usize) -> bool {
        if let Some((running, cancel)) = &self.downloads.inflight
            && running.book_id == book_id
            && running.track == track
            && !cancel.load(Ordering::Acquire)
        {
            return true;
        }
        self.downloads
            .queue
            .iter()
            .any(|job| job.book_id == book_id && job.track == track)
    }

    fn queue_missing_tracks(&mut self, id: &str, pinned: bool, front: bool, generation: u64) {
        let Some(manifest) = self.downloads.store.manifest(id) else {
            return;
        };
        if manifest.generation != generation {
            return;
        }
        for (track, file) in manifest.tracks.iter().enumerate() {
            if !file.complete {
                self.enqueue_download(
                    Job {
                        book_id: id.to_owned(),
                        track,
                        pinned,
                        generation,
                    },
                    front,
                );
            }
        }
    }

    fn enqueue_download(&mut self, job: Job, front: bool) {
        let same = |queued: &Job| {
            queued.book_id == job.book_id
                && queued.track == job.track
                && queued.generation == job.generation
        };
        if let Some((running, cancel)) = &mut self.downloads.inflight
            && same(running)
            && !cancel.load(Ordering::Acquire)
        {
            running.pinned |= job.pinned;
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

    /// Reconciles any existing cached/downloaded manifest against a freshly opened play session
    /// before playback opens tracks on disk, retiring stale jobs and files when the track list changed.
    pub(crate) fn reconcile_streaming_manifest(
        &mut self,
        book: &crate::model::Book,
        tracks: &[crate::api::AudioTrack],
    ) {
        let Some(existing) = self.downloads.store.manifest(&book.id) else {
            self.downloads.last_window = None;
            self.downloads.evicted_in_window.clear();
            return;
        };
        if self.downloads.store.matches_session(&book.id, tracks) {
            self.downloads.last_window = None;
            self.downloads.evicted_in_window.clear();
            return;
        }
        self.downloads.around = None;
        self.downloads.last_window = None;
        self.downloads.evicted_in_window.clear();
        let remote = remote_tracks_from_session(tracks);
        let Some(update) =
            self.downloads
                .store
                .upsert_book(book, &remote, existing.pinned, now_ms())
        else {
            return;
        };
        self.retire_stale_jobs(&book.id, update.generation);
        self.delete_paths(update.stale_files);
        let store = self.downloads.store.clone();
        let save_id = book.id.clone();
        background("cache-manifest", async move {
            let _ = store.save(&save_id);
        });
        if existing.pinned {
            self.queue_missing_tracks(&book.id, true, false, update.generation);
        }
    }

    fn touch_active_track_if_changed(&mut self) {
        let Some((book_id, track_idx)) = self.player.active_track() else {
            return;
        };
        if self
            .downloads
            .last_touched
            .as_ref()
            .is_some_and(|(id, t)| id == book_id && *t == track_idx)
        {
            return;
        }
        let book_id = book_id.to_owned();
        self.downloads.last_touched = Some((book_id.clone(), track_idx));
        let store = self.downloads.store.clone();
        if store.touch_track(&book_id, track_idx, now_ms()) {
            background("cache-touch", async move {
                let _ = store.save(&book_id);
            });
        }
    }

    /// While a server book streams, keeps the playing track and the next one on disk.
    pub(super) fn cache_around_playback(&mut self) {
        self.touch_active_track_if_changed();
        let Some((book, tracks, current)) = self.player.streaming() else {
            self.downloads.around = None;
            self.downloads.last_window = None;
            self.downloads.evicted_in_window.clear();
            return;
        };
        if self.downloads.failed.contains_key(&book.id) {
            return;
        }
        let (book, id, tracks) = (book.clone(), book.id.clone(), tracks.to_vec());
        if self
            .downloads
            .last_window
            .as_ref()
            .is_none_or(|(w_id, w_t)| *w_id != id || *w_t != current)
        {
            self.downloads.evicted_in_window.clear();
            self.downloads.last_window = Some((id.clone(), current));
        }
        let store = self.downloads.store.clone();
        if !store.enabled() {
            return;
        }
        let session_matches = store.matches_session(&id, &tracks);
        if self
            .downloads
            .around
            .as_ref()
            .is_some_and(|(a_id, a_t)| *a_id == id && *a_t == current)
            && session_matches
        {
            let manifest = store.manifest(&id);
            let all_handled = [current + 1, current]
                .into_iter()
                .filter(|&t| t < tracks.len())
                .all(|t| {
                    store.cached_track(&id, t).is_some()
                        || self.is_job_pending(&id, t)
                        || self.downloads.evicted_in_window.contains(&(id.clone(), t))
                        || manifest
                            .as_ref()
                            .and_then(|m| m.tracks.get(t))
                            .is_some_and(|tf| tf.size > CACHE_LIMIT_BYTES)
                });
            if all_handled {
                return;
            }
        }
        self.downloads.around = Some((id.clone(), current));
        let remote = remote_tracks_from_session(&tracks);
        let count = remote.len();
        let Some(update) = store.upsert_book(&book, &remote, false, now_ms()) else {
            return;
        };
        let generation = update.generation;
        if update.changed {
            self.retire_stale_jobs(&id, generation);
            self.delete_paths(update.stale_files);
        }
        let touched = store.touch_track(&id, current, now_ms());
        if update.changed || touched {
            let store_save = store.clone();
            let save_id = id.clone();
            background("cache-manifest", async move {
                let _ = store_save.save(&save_id);
            });
        }
        let manifest = store.manifest(&id);
        let cur_size = manifest
            .as_ref()
            .and_then(|m| m.tracks.get(current))
            .map_or(0, |t| t.size);
        for track in [current + 1, current].into_iter().filter(|&t| t < count) {
            if store.cached_track(&id, track).is_some()
                || self
                    .downloads
                    .evicted_in_window
                    .contains(&(id.clone(), track))
            {
                continue;
            }
            let track_size = manifest
                .as_ref()
                .and_then(|m| m.tracks.get(track))
                .map_or(0, |t| t.size);
            if track_size > CACHE_LIMIT_BYTES {
                continue;
            }
            if track != current
                && cur_size > 0
                && track_size > 0
                && cur_size.saturating_add(track_size) > CACHE_LIMIT_BYTES
            {
                continue;
            }
            self.enqueue_download(
                Job {
                    book_id: id.clone(),
                    track,
                    pinned: false,
                    generation,
                },
                true,
            );
        }
        self.ensure_offline_shows();
        self.pump_downloads();
    }

    /// Starts the next allowed download if none is running.
    pub(super) fn pump_downloads(&mut self) {
        if self.handle.is_none()
            || self.downloads.inflight.is_some()
            || !self.network_status.online()
        {
            return;
        }
        let pinned_ok = self.download_network_ok();
        let Some(index) = self
            .downloads
            .queue
            .iter()
            .position(|job| !job.pinned || pinned_ok)
        else {
            return;
        };
        let job = self.downloads.queue.remove(index).expect("queued job");
        self.start_download(job);
    }

    fn start_download(&mut self, job: Job) {
        let store = self.downloads.store.clone();
        let Some(manifest) = store.manifest(&job.book_id) else {
            self.pump_downloads();
            return;
        };
        if manifest.generation != job.generation {
            self.pump_downloads();
            return;
        }
        let Some(track) = manifest.tracks.get(job.track) else {
            self.pump_downloads();
            return;
        };
        if track.complete || (!job.pinned && track.size > CACHE_LIMIT_BYTES) {
            self.pump_downloads();
            return;
        }
        let Some((part, dest)) = store.part_and_final(&job.book_id, job.track) else {
            self.pump_downloads();
            return;
        };
        let Some(client) = self.client_for(&manifest.book.source_id) else {
            if job.pinned {
                self.downloads
                    .queue
                    .retain(|queued| queued.book_id != job.book_id);
                self.downloads.failed.insert(
                    job.book_id.clone(),
                    crate::t!("toast.sign_in_to_download").to_owned(),
                );
            }
            self.pump_downloads();
            return;
        };
        let Ok(stream) = client.stream(&track.content_url) else {
            if job.pinned {
                self.downloads
                    .queue
                    .retain(|queued| queued.book_id != job.book_id);
                self.downloads.failed.insert(
                    job.book_id.clone(),
                    "Audiobookshelf returned an invalid stream URL.".into(),
                );
            }
            self.pump_downloads();
            return;
        };
        let Some(handle) = self.handle.clone() else {
            self.pump_downloads();
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.downloads.inflight = Some((job.clone(), cancel.clone()));
        self.downloads.inflight_progress = job.pinned.then(|| {
            (
                job.book_id.clone(),
                job.track,
                track.part_size,
                (track.size > 0).then_some(track.size),
            )
        });
        let progress_handle = handle.clone();
        let book_id = job.book_id.clone();
        let track_idx = job.track;
        let expected_gen = job.generation;
        let max_bytes = (!job.pinned).then_some(CACHE_LIMIT_BYTES);

        let started = background("download", async move {
            let mut last = std::time::Instant::now();
            let mut first = true;
            let result = crate::downloads::fetch_bounded(
                &stream.url,
                &stream.authorization,
                &part,
                &dest,
                &cancel,
                max_bytes,
                |done, total| {
                    if first || last.elapsed().as_millis() >= 250 {
                        first = false;
                        last = std::time::Instant::now();
                        let id = book_id.clone();
                        progress_handle.update_if(move |state, _| {
                            state.download_progress(&id, track_idx, expected_gen, done, total)
                        });
                    }
                },
            );
            let result = match result {
                Ok(size) => {
                    if cancel.load(Ordering::Acquire) {
                        let _ = std::fs::remove_file(&dest);
                        Err("cancelled".into())
                    } else if size == 0 {
                        let _ = std::fs::remove_file(&dest);
                        Err("Audio size differs from the catalog.".into())
                    } else {
                        store
                            .finish_track_checked(
                                &job.book_id,
                                job.track,
                                Some(job.generation),
                                Some(&dest),
                                size,
                                Some(now_ms()),
                            )
                            .map(|()| size)
                    }
                }
                Err(error) => {
                    store.sync_part_size(&job.book_id, job.track);
                    Err(error)
                }
            };
            handle.update_if(move |state, tx| {
                state.download_finished(job, result, tx);
                true
            });
        });
        if !started {
            self.downloads.inflight = None;
            self.downloads.inflight_progress = None;
        }
    }

    fn download_progress(
        &mut self,
        id: &str,
        track: usize,
        generation: u64,
        done: u64,
        total: u64,
    ) -> bool {
        let Some((running, _)) = &self.downloads.inflight else {
            return false;
        };
        if running.book_id != id || running.track != track || running.generation != generation {
            return false;
        }
        let pinned = running.pinned;
        self.downloads.store.set_part_size(id, track, done);
        if pinned {
            self.downloads.inflight_progress =
                Some((id.to_owned(), track, done, (total > 0).then_some(total)));
        }
        pinned
    }

    fn download_finished(&mut self, mut job: Job, result: Result<u64, String>, tx: &mut Tx) {
        self.downloads.inflight_progress = None;
        if let Some((running, cancel)) = self.downloads.inflight.take() {
            job.pinned = running.pinned;
            if cancel.load(Ordering::Acquire) {
                if let Some(manifest) = self.downloads.store.manifest(&job.book_id)
                    && manifest.pinned
                    && manifest.generation == job.generation
                    && self.client_for(&manifest.book.source_id).is_some()
                {
                    self.queue_missing_tracks(&job.book_id, true, false, job.generation);
                }
                self.pump_downloads();
                return;
            }
        }
        let current_gen = self
            .downloads
            .store
            .manifest(&job.book_id)
            .map(|m| m.generation);
        if current_gen != Some(job.generation) {
            self.pump_downloads();
            return;
        }
        match result {
            Ok(_) => {
                self.downloads.failed.remove(&job.book_id);
                if self.player.adopt_cached(&job.book_id, job.track) {
                    self.playback_changed(tx);
                }
                if job.pinned
                    && let Some(manifest) = self.downloads.store.manifest(&job.book_id)
                    && manifest.complete()
                {
                    self.toast(
                        crate::tf!("toast.download_done", "title" => manifest.book.title),
                        tx,
                    );
                }
                self.evict_cache();
            }
            Err(error) if error == "cancelled" => {}
            Err(error) => {
                if job.pinned && !self.download_network_ok() {
                    self.enqueue_download(job, true);
                } else if job.pinned {
                    self.downloads
                        .queue
                        .retain(|queued| queued.book_id != job.book_id);
                    self.downloads
                        .failed
                        .insert(job.book_id.clone(), error.clone());
                    self.toast(crate::tf!("toast.download_failed", "error" => error), tx);
                } else {
                    if error == "Track exceeds cache budget." {
                        self.downloads
                            .evicted_in_window
                            .insert((job.book_id.clone(), job.track));
                    }
                    self.downloads.around = None;
                }
            }
        }
        self.pump_downloads();
    }

    fn evict_cache(&mut self) {
        let keep_owned = self.player.active_track().map(|(id, t)| (id.to_owned(), t));
        let keep = keep_owned.as_ref().map(|(id, t)| (id.as_str(), *t));
        let victims = self
            .downloads
            .store
            .over_limit_tracks(keep, CACHE_LIMIT_BYTES);
        if victims.is_empty() {
            return;
        }
        for (book_id, track) in &victims {
            self.downloads
                .queue
                .retain(|job| job.pinned || job.book_id != *book_id || job.track != *track);
            if let Some((running, cancel)) = &self.downloads.inflight
                && !running.pinned
                && running.book_id == *book_id
                && running.track == *track
            {
                cancel.store(true, Ordering::Release);
            }
            if self
                .downloads
                .around
                .as_ref()
                .is_some_and(|(a_id, _)| a_id == book_id)
            {
                self.downloads
                    .evicted_in_window
                    .insert((book_id.clone(), *track));
                self.downloads.around = None;
            }
        }
        let plan = self.downloads.store.evict_tracks(&victims);
        self.apply_eviction(plan);
    }
    pub(super) fn invalidate_downloaded_track(
        &mut self,
        book_id: &str,
        track: usize,
        reason: &str,
    ) {
        if let Some((pinned, path, remove_folder)) =
            self.downloads.store.mark_track_invalid(book_id, track)
        {
            let store = self.downloads.store.clone();
            let save_id = book_id.to_owned();
            if self.ui_dispatcher().is_some() {
                background("download-invalidate", async move {
                    store.commit_track_invalidation(&save_id, path, remove_folder);
                });
            } else {
                store.commit_track_invalidation(&save_id, path, remove_folder);
            }
            if pinned {
                self.downloads
                    .failed
                    .insert(book_id.to_owned(), reason.to_owned());
            } else {
                self.downloads
                    .evicted_in_window
                    .insert((book_id.to_owned(), track));
                self.downloads.around = None;
            }
        }
    }

    /// Plays a fully downloaded server book from disk, with or without a network.
    pub(super) fn play_downloaded(
        &mut self,
        book: crate::model::Book,
        at: Option<f64>,
        tx: &mut Tx,
    ) -> bool {
        let store = &self.downloads.store;
        let Some(manifest) = store.manifest(&book.id).filter(|m| m.complete()) else {
            return false;
        };
        if manifest.book.source_id != book.source_id
            || manifest.book.remote_id != book.remote_id
            || manifest.book.episode_id != book.episode_id
        {
            return false;
        }
        let mut book = book;
        if manifest.book.chapters.len() > book.chapters.len() {
            book.chapters = manifest.book.chapters;
            book.chapter_count = book.chapters.len();
        }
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
                if crate::model::reached_end(book.position, book.duration) {
                    0.0
                } else {
                    book.position
                }
            })
            .clamp(0.0, book.duration.max(0.0));
        let index = tracks
            .iter()
            .rposition(|t| position >= t.start_offset)
            .unwrap_or(0);
        let path = tracks[index].path.clone();
        let id = book.id.clone();
        #[cfg(not(target_arch = "wasm32"))]
        if !super::network::local_file_intact(&tracks[index]) {
            let error = format!("Downloaded audio file is missing or incomplete: {path}");
            self.invalidate_downloaded_track(&id, index, &error);
            if self.network_status.online() && self.client_for(&book.source_id).is_some() {
                return false;
            }
            if self.is_loaded(&id) {
                self.player.set_error_paused(error.clone(), Some(position));
            }
            self.toast(error, tx);
            return true;
        }
        if store.touch_track(&id, index, now_ms()) {
            let store_save = store.clone();
            let save_id = id.clone();
            background("cache-touch", async move {
                let _ = store_save.save(&save_id);
            });
        }
        self.downloads.last_touched = Some((id.clone(), index));
        match self.player.play_local_book(
            book.clone(),
            tracks,
            path,
            index,
            Some(position),
            tx.clock(),
        ) {
            Ok(()) => {
                self.start_listening_session(&book, None, self.player.position(), tx.clock());
                self.attach_cached_artwork(&id);
                self.playback_changed(tx);
                true
            }
            Err(error) => {
                self.invalidate_downloaded_track(&id, index, &error);
                if self.network_status.online() && self.client_for(&book.source_id).is_some() {
                    false
                } else {
                    if self.is_loaded(&id) {
                        self.player.set_error_paused(error.clone(), Some(position));
                    }
                    self.toast(error, tx);
                    true
                }
            }
        }
    }

    /// After the stored books load: shows downloaded books of servers whose catalog has not
    /// arrived (offline), and resumes unfinished downloads.
    pub(super) fn downloads_loaded(&mut self) {
        let mut added = false;
        for manifest in self.downloads.store.manifests() {
            let id = manifest.book.id.clone();
            if !self
                .server_sources
                .iter()
                .any(|s| s.id == manifest.book.source_id && s.enabled)
            {
                continue;
            }
            if manifest.pinned
                && !manifest.complete()
                && self.client_for(&manifest.book.source_id).is_some()
            {
                self.queue_missing_tracks(&id, true, false, manifest.generation);
            }
            if !manifest.complete() {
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
        self.evict_cache();
        self.pump_downloads();
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn remote_tracks_from_session(tracks: &[crate::api::AudioTrack]) -> Vec<RemoteTrack> {
    tracks
        .iter()
        .map(|t| RemoteTrack {
            content_url: t.content_url.clone(),
            start_offset: t.start_offset,
            duration: t.duration,
            mime_type: t.mime_type.clone(),
            size: 0,
        })
        .collect()
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "state_downloads_tests.rs"]
mod tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
pub use tests::live_tests;
