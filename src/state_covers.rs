use std::sync::Arc;

use hobel::ImageLimits;

use super::State;
use super::storage::background;
use crate::api::Client;
use crate::library_db::{read_cached_cover, write_cached_cover};
use crate::local::ScannedBook;
use crate::sources::SourceKind;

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

    pub(crate) fn queue_cover_loads(&mut self) {
        let mut local_ids = Vec::new();
        let mut server_jobs: Vec<(String, String, String)> = Vec::new();
        let mut queued = self.covers.len() + self.covers_inflight.len();
        if queued >= INITIAL_PRELOAD_COVERS {
            return;
        }
        for book in self.books.iter() {
            if !book.has_cover
                || self.cover_index.contains_key(&book.id)
                || self.covers_inflight.contains(&book.id)
                || self.covers_missing.contains(&book.id)
            {
                continue;
            }
            if queued >= INITIAL_PRELOAD_COVERS {
                break;
            }
            match book.source_kind {
                SourceKind::Local => {
                    local_ids.push(book.id.clone());
                    queued += 1;
                }
                SourceKind::Server => {
                    if let Some(remote_id) = &book.remote_id {
                        server_jobs.push((
                            book.id.clone(),
                            book.source_id.clone(),
                            remote_id.clone(),
                        ));
                        queued += 1;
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
            if self.cover_index.contains_key(&id)
                || self.covers_inflight.contains(&id)
                || self.covers_missing.contains(&id)
            {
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
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let mut items: Vec<(String, ScannedBook)> = Vec::new();
        for id in ids {
            if self.cover_index.contains_key(&id)
                || self.covers_inflight.contains(&id)
                || self.covers_missing.contains(&id)
            {
                continue;
            }
            if let Some(scanned) = self.scanned_books.get(&id).cloned() {
                self.covers_inflight.insert(id.clone());
                items.push((id, scanned));
            }
        }
        if items.is_empty() {
            return;
        }
        let attempt = self.connection_seq;
        background("local-covers", async move {
            let mut batch: Vec<(String, Option<Vec<u8>>)> = Vec::new();
            let mut last_flush = std::time::Instant::now();
            let total = items.len();
            for (idx, (id, scanned)) in items.into_iter().enumerate() {
                let cache_key = format!("{id}:{}", scanned.cover_revision());
                let bytes = read_cached_cover(&cache_key).or_else(|| {
                    let loaded = crate::local::read_cover_bytes(&scanned)?;
                    write_cached_cover(&cache_key, &loaded);
                    Some(loaded)
                });
                batch.push((id, bytes));
                let flush =
                    idx + 1 == total || batch.len() >= 6 || last_flush.elapsed().as_millis() >= 120;
                if flush {
                    last_flush = std::time::Instant::now();
                    let ready = std::mem::take(&mut batch);
                    handle.update_if(move |state, _| {
                        if state.connection_seq != attempt {
                            return false;
                        }
                        let mut changed = false;
                        for (book_id, maybe_bytes) in ready {
                            state.covers_inflight.remove(&book_id);
                            if state.cover_index.contains_key(&book_id) {
                                continue;
                            }
                            if let Some(bytes) = maybe_bytes {
                                state.store_cover(book_id, bytes);
                                changed = true;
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
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let mut resolved: Vec<(String, Client, String)> = Vec::new();
        for (book_id, source_id, remote_id) in jobs {
            if self.cover_index.contains_key(&book_id)
                || self.covers_inflight.contains(&book_id)
                || self.covers_missing.contains(&book_id)
            {
                continue;
            }
            if let Some(client) = self.client_for(&source_id) {
                self.covers_inflight.insert(book_id.clone());
                resolved.push((book_id, client, remote_id));
            }
        }
        if resolved.is_empty() {
            return;
        }
        let attempt = self.connection_seq;
        background("server-covers", async move {
            for (book_id, client, remote_id) in resolved {
                let bytes = read_cached_cover(&book_id).or_else(|| None);
                let bytes = match bytes {
                    Some(b) => Some(b),
                    None => match client.fetch_cover_bytes(&remote_id).await {
                        Ok(b) => {
                            write_cached_cover(&book_id, &b);
                            Some(b)
                        }
                        Err(_) => None,
                    },
                };
                handle.update_if(move |state, _| {
                    if state.connection_seq != attempt {
                        return false;
                    }
                    state.covers_inflight.remove(&book_id);
                    if state.cover_index.contains_key(&book_id) {
                        return false;
                    }
                    if let Some(bytes) = bytes {
                        state.store_cover(book_id, bytes);
                        true
                    } else {
                        state.covers_missing.insert(book_id);
                        false
                    }
                });
            }
        });
    }

    pub(crate) fn store_cover(&mut self, id: String, bytes: Vec<u8>) {
        if let Some(&idx) = self.cover_index.get(&id) {
            if let Some(entry) = self.covers.remove(idx) {
                self.covers.push_back(entry);
                self.rebuild_cover_index();
            }
            self.player.set_artwork(&id, &bytes);
            return;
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
    }
}

#[cfg(test)]
#[path = "state_covers_tests.rs"]
mod tests;
