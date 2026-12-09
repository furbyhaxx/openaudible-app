use std::sync::Arc;

use rune::ImageLimits;

use super::storage::background;
use super::State;
use crate::api::Client;
use crate::local::ScannedBook;
use crate::sources::SourceKind;

pub(super) const MAX_COVERS: usize = 24;
pub(super) const COVER_SIDE: u32 = 400;

impl State {
    pub(crate) fn queue_cover_loads(&mut self) {
        let mut local_ids = Vec::new();
        let mut server_jobs: Vec<(String, String, String)> = Vec::new();
        for book in self.books.iter() {
            if !book.has_cover || self.cover(&book.id).is_some() {
                continue;
            }
            if local_ids.len() + server_jobs.len() >= MAX_COVERS {
                break;
            }
            match book.source_kind {
                SourceKind::Local => local_ids.push(book.id.clone()),
                SourceKind::Server => {
                    if let Some(remote_id) = &book.remote_id {
                        server_jobs.push((
                            book.id.clone(),
                            book.source_id.clone(),
                            remote_id.clone(),
                        ));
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
        let items: Vec<(String, ScannedBook)> = ids
            .into_iter()
            .filter_map(|id| self.scanned_books.get(&id).cloned().map(|b| (id, b)))
            .collect();
        if items.is_empty() {
            return;
        }
        let attempt = self.connection_seq;
        background("local-covers", async move {
            for (id, scanned) in items {
                if let Some(bytes) = crate::local::read_cover_bytes(&scanned) {
                    handle.update_if(move |state, _| {
                        if state.connection_seq != attempt || state.cover(&id).is_some() {
                            return false;
                        }
                        state.store_cover(id, bytes);
                        true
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
        let resolved: Vec<(String, Client, String)> = jobs
            .into_iter()
            .filter_map(|(book_id, source_id, remote_id)| {
                self.client_for(&source_id)
                    .map(|client| (book_id, client, remote_id))
            })
            .collect();
        if resolved.is_empty() {
            return;
        }
        let attempt = self.connection_seq;
        background("server-covers", async move {
            for (book_id, client, remote_id) in resolved {
                if let Ok(bytes) = client.fetch_cover_bytes(&remote_id).await {
                    handle.update_if(move |state, _| {
                        if state.connection_seq != attempt || state.cover(&book_id).is_some() {
                            return false;
                        }
                        state.store_cover(book_id, bytes);
                        true
                    });
                }
            }
        });
    }

    pub(crate) fn store_cover(&mut self, id: String, bytes: Vec<u8>) {
        let limits = ImageLimits::new()
            .with_max_side(1024)
            .with_max_pixels(1024 * 1024)
            .with_max_alloc(4 * 1024 * 1024);
        self.player.set_artwork(&id, bytes.clone());
        let bytes = Arc::<[u8]>::from(bytes);
        let image = self
            .images
            .load_scaled_with_limits(bytes.clone(), COVER_SIDE as f32, 1.0, limits);
        while self.covers.len() >= MAX_COVERS {
            self.covers.pop_front();
        }
        self.covers.push_back((id, image, bytes));
        self.rebuild_cover_index();
    }
}
