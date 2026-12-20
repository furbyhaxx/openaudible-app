use std::sync::Arc;

use hobel::{ImageLimits, Tx};

use super::State;
use super::storage::background;
use crate::api::Client;
use crate::local::ScannedBook;
use crate::sources::SourceKind;

const COVER_RETRY_BACKOFF_MS: u64 = 10_000;

/// In-memory cover cache capacity (160x160 scaled thumbnails = ~136 KiB decoded each, so 160
/// entries stay under ~22 MiB while covering Home, Series, Authors, and several screens of
/// scrolled Library without ever evicting visible covers).
pub(super) const MAX_COVERS: usize = 160;
/// Preload window queued proactively on catalog load; additional covers load on demand as rows
/// become visible in the viewport.
const INITIAL_PRELOAD_COVERS: usize = 36;
pub(super) const COVER_SIDE: u32 = 160;
// Hobel checks the original dimensions before downsampling to the thumbnail size.
const COVER_SOURCE_LIMITS: ImageLimits = ImageLimits::new()
    .with_max_side(2560)
    .with_max_pixels(2560 * 2560)
    .with_max_alloc(32 * 1024 * 1024);

impl State {
    pub(crate) fn has_loaded_cover(&self, id: &str) -> bool {
        self.cover_index.contains_key(id)
    }

    pub(crate) fn cover_backoff_active(&self, id: &str) -> bool {
        self.covers_retry_after
            .get(id)
            .is_some_and(|&due| crate::model::now_ms() < due)
    }

    pub(crate) fn should_fetch_cover(&self, id: &str) -> bool {
        (!self.cover_index.contains_key(id) || self.covers_stale.contains(id))
            && !self.covers_inflight.contains(id)
            && !self.covers_missing.contains(id)
            && !self.cover_backoff_active(id)
    }

    pub(crate) fn queue_cover_demand(&self, id: &str) {
        let mut demand = self.cover_demand.borrow_mut();
        let was_empty = demand.is_empty();
        if demand.len() < 32 && !demand.iter().any(|existing| existing == id) {
            demand.push(id.to_owned());
            if was_empty && let Some(wake) = &self.cover_wake {
                wake();
            }
        }
    }

    pub(crate) fn remove_cover(&mut self, id: &str) {
        self.cover_epoch += 1;
        self.cover_epochs.insert(id.to_owned(), self.cover_epoch);
        if let Some(&idx) = self.cover_index.get(id) {
            self.covers.remove(idx);
            self.rebuild_cover_index();
        }
        self.covers_stale.remove(id);
        self.covers_missing.remove(id);
        self.covers_retry_after.remove(id);
        self.remove_disk_cover(id);
    }

    pub(crate) fn invalidate_cover(&mut self, id: &str, has_cover: bool) {
        if !has_cover {
            self.remove_cover(id);
            return;
        }
        self.cover_epoch += 1;
        self.cover_epochs.insert(id.to_owned(), self.cover_epoch);
        self.covers_missing.remove(id);
        self.covers_retry_after.remove(id);
        if self.cover_index.contains_key(id) {
            self.covers_stale.insert(id.to_owned());
        }
    }

    pub(crate) fn ensure_book_cover(&mut self, id: &str) {
        let Some(book) = self.book(id).cloned() else {
            return;
        };
        if !book.has_cover {
            return;
        }
        self.covers_missing.remove(id);
        self.covers_retry_after.remove(id);
        if self.has_loaded_cover(id) && !self.covers_stale.contains(id) {
            return;
        }
        match book.source_kind {
            SourceKind::Local => self.fetch_local_covers(vec![id.to_owned()]),
            SourceKind::Server => {
                if let Some(remote_id) = book.remote_id {
                    self.fetch_server_covers(vec![(id.to_owned(), book.source_id, remote_id)]);
                }
            }
            SourceKind::Demo => {}
        }
    }

    pub(crate) fn clear_cover_failures(&mut self) {
        self.covers_retry_after.clear();
    }

    pub(crate) fn poll_covers(&mut self, now: f64, tx: &mut Tx) {
        if self.covers_retry_after.is_empty() {
            return;
        }
        let now_ms = crate::model::now_ms();
        let mut expired = Vec::new();
        self.covers_retry_after.retain(|id, &mut due| {
            if now_ms >= due {
                expired.push(id.clone());
                false
            } else {
                true
            }
        });
        if !expired.is_empty() {
            let seen = self.cover_seen.borrow();
            for id in &expired {
                if seen.contains(id.as_str()) {
                    self.queue_cover_demand(id);
                }
            }
            drop(seen);
            self.queue_cover_loads();
        }
        if let Some(&min_due) = self.covers_retry_after.values().min() {
            let wait_secs = ((min_due.saturating_sub(now_ms)) as f64 / 1000.0).clamp(0.1, 30.0);
            tx.wake_at(now + wait_secs);
        }
    }

    pub(crate) fn queue_cover_loads(&mut self) {
        let mut local_ids = Vec::new();
        let mut server_jobs: Vec<(String, String, String)> = Vec::new();
        let stale_loaded = self
            .covers
            .iter()
            .filter(|(id, _, _)| self.covers_stale.contains(id.as_str()))
            .count();
        let mut non_stale_queued =
            self.covers.len().saturating_sub(stale_loaded) + self.covers_inflight.len();
        let mut dispatched = 0usize;
        for book in self.books.iter() {
            if !book.has_cover || !self.should_fetch_cover(&book.id) {
                continue;
            }
            let is_stale = self.covers_stale.contains(&book.id);
            if !is_stale && non_stale_queued >= INITIAL_PRELOAD_COVERS {
                continue;
            }
            if dispatched >= INITIAL_PRELOAD_COVERS {
                break;
            }
            match book.source_kind {
                SourceKind::Local => {
                    local_ids.push(book.id.clone());
                    dispatched += 1;
                    if !is_stale {
                        non_stale_queued += 1;
                    }
                }
                SourceKind::Server => {
                    if let Some(remote_id) = &book.remote_id {
                        server_jobs.push((
                            book.id.clone(),
                            book.source_id.clone(),
                            remote_id.clone(),
                        ));
                        dispatched += 1;
                        if !is_stale {
                            non_stale_queued += 1;
                        }
                    }
                }
                SourceKind::Demo => {}
            }
        }
        self.fetch_local_covers(local_ids);
        self.fetch_server_covers(server_jobs);
    }

    /// Dispatches any visible book covers requested during the last `view()` pass.
    pub(crate) fn flush_cover_demand(&mut self) {
        let demanded: Vec<String> = {
            let mut demand = self.cover_demand.borrow_mut();
            if demand.is_empty() {
                return;
            }
            std::mem::take(&mut *demand)
        };
        let mut local_ids = Vec::new();
        let mut server_jobs = Vec::new();
        for id in demanded {
            if !self.should_fetch_cover(&id) {
                continue;
            }
            let Some(book) = self.book(&id) else {
                if let Some((source_id, remote_id)) = self.podcasts.cover_target(&id) {
                    server_jobs.push((id, source_id, remote_id));
                }
                continue;
            };
            match book.source_kind {
                SourceKind::Local => local_ids.push(id),
                SourceKind::Server => {
                    if let Some(remote_id) = &book.remote_id {
                        server_jobs.push((id, book.source_id.clone(), remote_id.clone()));
                    }
                }
                SourceKind::Demo => {}
            }
        }
        self.fetch_local_covers(local_ids);
        self.fetch_server_covers(server_jobs);
    }

    pub(crate) fn fetch_local_covers(&mut self, ids: Vec<String>) {
        if ids.is_empty() {
            return;
        }
        let Some(dispatcher) = self.ui_dispatcher() else {
            return;
        };
        let mut items: Vec<(String, ScannedBook, u64)> = Vec::new();
        for id in ids {
            if !self.should_fetch_cover(&id) {
                continue;
            }
            if let Some(scanned) = self.scanned_books.get(&id).cloned() {
                let epoch = self.cover_epochs.get(&id).copied().unwrap_or(0);
                self.covers_inflight.insert(id.clone());
                items.push((id, scanned, epoch));
            }
        }
        if items.is_empty() {
            return;
        }
        let attempt = self.connection_seq;
        #[cfg(not(target_arch = "wasm32"))]
        let cache_dir = self.cover_cache_root();
        #[cfg(target_arch = "wasm32")]
        let cache_dir: Option<()> = None;
        background("local-covers", async move {
            let mut batch: Vec<(String, Option<Vec<u8>>, u64)> = Vec::new();
            let mut last_flush = crate::model::now_ms();
            let total = items.len();
            for (idx, (id, scanned, epoch)) in items.into_iter().enumerate() {
                let cache_key = format!("{id}:{}", scanned.cover_revision());
                let bytes = read_disk_cover(&cache_dir, &cache_key).or_else(|| {
                    let loaded = crate::local::read_cover_bytes(&scanned)?;
                    write_disk_cover(&cache_dir, &cache_key, &loaded);
                    Some(loaded)
                });
                batch.push((id, bytes, epoch));
                let now = crate::model::now_ms();
                let flush =
                    idx + 1 == total || batch.len() >= 6 || now.saturating_sub(last_flush) >= 120;
                if flush {
                    last_flush = now;
                    let ready = std::mem::take(&mut batch);
                    dispatcher.clone().update_if(move |state, tx| {
                        if state.connection_seq != attempt {
                            return false;
                        }
                        let mut changed = false;
                        for (book_id, maybe_bytes, epoch) in ready {
                            state.covers_inflight.remove(&book_id);
                            let cur_epoch = state.cover_epochs.get(&book_id).copied().unwrap_or(0);
                            if cur_epoch != epoch {
                                if let Some(wake) = &state.cover_wake {
                                    wake();
                                }
                                continue;
                            }
                            if state.cover_index.contains_key(&book_id)
                                && !state.covers_stale.contains(&book_id)
                            {
                                continue;
                            }
                            if let Some(bytes) = maybe_bytes {
                                state.store_cover(book_id, bytes);
                                changed = true;
                            } else if state.cover_index.contains_key(&book_id) {
                                state.covers_retry_after.insert(
                                    book_id,
                                    crate::model::now_ms() + COVER_RETRY_BACKOFF_MS,
                                );
                                tx.wake_at(tx.clock() + (COVER_RETRY_BACKOFF_MS as f64 / 1000.0));
                            } else {
                                state.covers_missing.insert(book_id);
                            }
                        }
                        changed
                    });
                }
            }
        });
    }

    pub(crate) fn fetch_server_covers(&mut self, jobs: Vec<(String, String, String)>) {
        if jobs.is_empty() {
            return;
        }
        let Some(dispatcher) = self.ui_dispatcher() else {
            return;
        };
        let mut resolved: Vec<(String, Option<Client>, String, bool, u64)> = Vec::new();
        for (book_id, source_id, remote_id) in jobs {
            if !self.should_fetch_cover(&book_id) {
                continue;
            }
            let client = self.client_for(&source_id);
            let bypass_disk = self.covers_stale.contains(&book_id);
            let epoch = self.cover_epochs.get(&book_id).copied().unwrap_or(0);
            self.covers_inflight.insert(book_id.clone());
            resolved.push((book_id, client, remote_id, bypass_disk, epoch));
        }
        if resolved.is_empty() {
            return;
        }
        let attempt = self.connection_seq;
        #[cfg(not(target_arch = "wasm32"))]
        let cache_dir = self.cover_cache_root();
        #[cfg(target_arch = "wasm32")]
        let cache_dir: Option<()> = None;
        background("server-covers", async move {
            for (book_id, client, remote_id, bypass_disk, epoch) in resolved {
                let outcome =
                    if !bypass_disk && let Some(cached) = read_disk_cover(&cache_dir, &book_id) {
                        ServerCoverFetch::Bytes(cached)
                    } else if let Some(client) = client {
                        match client.fetch_cover_bytes(&remote_id).await {
                            Ok(bytes) => {
                                write_disk_cover(&cache_dir, &book_id, &bytes);
                                ServerCoverFetch::Bytes(bytes)
                            }
                            Err(err) if err == crate::api::status_error(404) => {
                                ServerCoverFetch::NotFound
                            }
                            Err(_) => ServerCoverFetch::Transient {
                                fallback: if bypass_disk {
                                    read_disk_cover(&cache_dir, &book_id)
                                } else {
                                    None
                                },
                            },
                        }
                    } else {
                        ServerCoverFetch::Transient {
                            fallback: read_disk_cover(&cache_dir, &book_id),
                        }
                    };
                dispatcher.clone().update_if(move |state, tx| {
                    if state.connection_seq != attempt {
                        return false;
                    }
                    state.covers_inflight.remove(&book_id);
                    let cur_epoch = state.cover_epochs.get(&book_id).copied().unwrap_or(0);
                    if cur_epoch != epoch {
                        if let Some(wake) = &state.cover_wake {
                            wake();
                        }
                        return false;
                    }
                    if state.cover_index.contains_key(&book_id)
                        && !state.covers_stale.contains(&book_id)
                    {
                        return false;
                    }
                    match outcome {
                        ServerCoverFetch::Bytes(bytes) => {
                            state.store_cover(book_id, bytes);
                            true
                        }
                        ServerCoverFetch::NotFound => {
                            state.covers_stale.remove(&book_id);
                            state.covers_retry_after.remove(&book_id);
                            if !state.cover_index.contains_key(&book_id) {
                                state.covers_missing.insert(book_id);
                            }
                            false
                        }
                        ServerCoverFetch::Transient { fallback } => {
                            let mut changed = false;
                            if !state.cover_index.contains_key(&book_id)
                                && let Some(bytes) = fallback
                            {
                                state.store_cover_keeping_stale(book_id.clone(), bytes);
                                changed = true;
                            }
                            state
                                .covers_retry_after
                                .insert(book_id, crate::model::now_ms() + COVER_RETRY_BACKOFF_MS);
                            tx.wake_at(tx.clock() + (COVER_RETRY_BACKOFF_MS as f64 / 1000.0));
                            changed
                        }
                    }
                });
            }
        });
    }

    pub(crate) fn clear_missing_server_covers(&mut self, source_id: Option<&str>) {
        match source_id {
            Some(sid) => {
                let prefix = format!("{sid}:");
                self.covers_missing.retain(|id| !id.starts_with(&prefix));
            }
            None => {
                let local_ids: std::collections::HashSet<&str> =
                    self.scanned_books.keys().map(String::as_str).collect();
                self.covers_missing
                    .retain(|id| local_ids.contains(id.as_str()));
            }
        }
    }

    pub(crate) fn store_cover(&mut self, id: String, bytes: Vec<u8>) {
        self.covers_stale.remove(&id);
        self.covers_missing.remove(&id);
        self.covers_retry_after.remove(&id);
        self.store_cover_inner(id, bytes);
    }

    fn store_cover_keeping_stale(&mut self, id: String, bytes: Vec<u8>) {
        self.covers_missing.remove(&id);
        self.store_cover_inner(id, bytes);
    }

    fn store_cover_inner(&mut self, id: String, bytes: Vec<u8>) {
        if let Some(&idx) = self.cover_index.get(&id) {
            if self.covers[idx].2.as_ref() == bytes.as_slice() {
                if let Some(entry) = self.covers.remove(idx) {
                    self.covers.push_back(entry);
                    self.rebuild_cover_index();
                }
                self.player.set_artwork(&id, &bytes);
                return;
            }
            self.covers.remove(idx);
            self.rebuild_cover_index();
        }
        self.player.set_artwork(&id, &bytes);
        let bytes = Arc::<[u8]>::from(bytes);
        #[cfg(target_os = "android")]
        super::android_auto::store_cover(&id, bytes.clone());
        let image = self.images.load_scaled_with_limits(
            bytes.clone(),
            COVER_SIDE as f32,
            1.0,
            COVER_SOURCE_LIMITS,
        );
        while self.covers.len() >= MAX_COVERS {
            // Never evict the currently playing book's cover OR any cover rendered in the latest
            // frame (`cover_seen`), so visible rows never vanish and re-enter a fetch/evict loop.
            let active_id = self.player.book().map(|b| b.id.as_str());
            let seen = self.cover_seen.borrow();
            let evict_idx = self
                .covers
                .iter()
                .position(|(k, _, _)| active_id != Some(k.as_str()) && !seen.contains(k.as_str()))
                .or_else(|| {
                    self.covers
                        .iter()
                        .position(|(k, _, _)| active_id != Some(k.as_str()))
                })
                .unwrap_or(0);
            drop(seen);
            self.covers.remove(evict_idx);
        }
        self.covers.push_back((id, image, bytes));
        self.rebuild_cover_index();
        self.attach_active_artwork();
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn cover_cache_root(&self) -> Option<std::path::PathBuf> {
        #[cfg(test)]
        if let Some(dir) = &self.cover_cache_dir {
            return Some(dir.clone());
        }
        crate::library_db::cover_cache_dir()
    }

    fn remove_disk_cover(&self, id: &str) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(dir) = self.cover_cache_root() {
            crate::library_db::remove_cached_cover_at(&dir, id);
        }
        #[cfg(target_arch = "wasm32")]
        crate::library_db::remove_cached_cover(id);
    }
}

enum ServerCoverFetch {
    Bytes(Vec<u8>),
    NotFound,
    Transient { fallback: Option<Vec<u8>> },
}

#[cfg(not(target_arch = "wasm32"))]
fn read_disk_cover(dir: &Option<std::path::PathBuf>, key: &str) -> Option<Vec<u8>> {
    dir.as_deref()
        .and_then(|dir| crate::library_db::read_cached_cover_at(dir, key))
}

#[cfg(target_arch = "wasm32")]
fn read_disk_cover(_dir: &Option<()>, _key: &str) -> Option<Vec<u8>> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn write_disk_cover(dir: &Option<std::path::PathBuf>, key: &str, bytes: &[u8]) {
    if let Some(dir) = dir.as_deref() {
        crate::library_db::write_cached_cover_at(dir, key, bytes);
    }
}

#[cfg(target_arch = "wasm32")]
fn write_disk_cover(_dir: &Option<()>, _key: &str, _bytes: &[u8]) {}
#[cfg(test)]
#[path = "state_covers_tests.rs"]
mod tests;
