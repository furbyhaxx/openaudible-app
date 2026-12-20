use super::{State, download_manager::DownloadStatus, storage::background};
use crate::{
    api::{AudioTrack, Client, PlaySession},
    downloads::RemoteTrack,
    model::Book,
    sources::SourceKind,
};
use hobel::Tx;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/web/oa-offline.js")]
extern "C" {
    #[wasm_bindgen(catch)]
    async fn catalog() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn pin(id: &str, manifest: &str, token: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = openBook)]
    async fn open_book_files(id: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn forget(id: &str) -> Result<JsValue, JsValue>;
    fn release(id: &str);
}

#[derive(Serialize, Deserialize)]
struct Pin {
    book: Book,
    tracks: Vec<RemoteTrack>,
}

#[derive(Default)]
pub(super) struct BrowserStorage {
    available: bool,
    pins: HashMap<String, Pin>,
    pending: HashMap<String, u64>,
    generation: u64,
    removed: HashSet<String>,
    playing: Option<String>,
}

impl State {
    pub(super) fn load_browser_downloads(&mut self) {
        let Some(handle) = self.handle.clone() else {
            return;
        };
        background("browser-library", async move {
            let result = if crate::api::ensure_browser_media().await.is_ok() {
                catalog().await.ok()
            } else {
                None
            }
            .and_then(|js| js.as_string())
            .and_then(|s| serde_json::from_str::<Vec<Pin>>(&s).ok());
            handle.update_if(move |s, tx| {
                let Some(items) = result else {
                    s.toast(crate::t!("download.browser_unavailable"), tx);
                    return true;
                };
                s.browser_storage.available = true;
                for mut item in items {
                    let book = &mut item.book;
                    if !s
                        .server_sources
                        .iter()
                        .any(|source| source.id == book.source_id)
                        || s.browser_storage.removed.contains(&book.id)
                    {
                        continue;
                    }
                    s.restore_position(book);
                    let books = s.source_books.entry(book.source_id.clone()).or_default();
                    if !books.iter().any(|b| b.id == book.id) {
                        books.push(book.clone());
                    }
                    s.browser_storage.pins.insert(book.id.clone(), item);
                }
                if !s.demo_mode && !s.browser_storage.pins.is_empty() {
                    s.rebuild_merged_catalog();
                }
                true
            });
        });
    }

    pub fn download_status(&self, id: &str) -> DownloadStatus {
        if self.browser_storage.pins.contains_key(id) {
            return DownloadStatus::Downloaded;
        }
        if self.browser_storage.pending.contains_key(id) {
            return DownloadStatus::Downloading(None);
        }
        if self.browser_storage.available
            && self.book(id).is_some_and(|book| {
                book.source_kind == SourceKind::Server
                    && !book.ebook_only
                    && self.server_sessions.contains_key(&book.source_id)
                    && self.can_download_from(&book.source_id)
            })
        {
            DownloadStatus::NotDownloaded
        } else {
            DownloadStatus::Unavailable
        }
    }

    pub fn retry_download(&mut self, id: &str, tx: &mut Tx) {
        self.download_book(id.to_owned(), tx);
    }

    pub fn download_book(&mut self, id: String, tx: &mut Tx) {
        self.active_dialog = None;
        if self.download_status(&id) != DownloadStatus::NotDownloaded {
            return;
        }
        let Some(book) = self.book(&id).cloned() else {
            return;
        };
        let (Some(handle), Some(client)) = (self.handle.clone(), self.client_for(&book.source_id))
        else {
            return;
        };
        self.browser_storage.generation += 1;
        let generation = self.browser_storage.generation;
        self.browser_storage.pending.insert(id.clone(), generation);
        self.browser_storage.removed.remove(&id);
        self.toast(crate::t!("download.browser_started"), tx);
        background("browser-pin", async move {
            let result = prepare(book, &client).await;
            handle.update_if(move |s, tx| {
                if s.browser_storage.pending.get(&id) != Some(&generation) {
                    return false;
                }
                let Ok(item) = result else {
                    s.browser_storage.pending.remove(&id);
                    s.toast(crate::t!("download.browser_failed"), tx);
                    return true;
                };
                let handle = s.handle.clone().expect("running app");
                background("browser-files", async move {
                    let ok = match serde_json::to_string(&item) {
                        Ok(data) => pin(&id, &data, client.media_token()).await.is_ok(),
                        Err(_) => false,
                    };
                    handle.update_if(move |s, tx| {
                        if s.browser_storage.pending.get(&id) != Some(&generation) {
                            return false;
                        }
                        s.browser_storage.pending.remove(&id);
                        if ok {
                            s.browser_storage.pins.insert(id, item);
                            s.toast(crate::t!("download.downloaded"), tx);
                        } else {
                            s.toast(crate::t!("download.browser_failed"), tx);
                        }
                        true
                    });
                });
                true
            });
        });
    }

    fn forget_browser_book(&mut self, id: String) {
        self.browser_storage.pending.remove(&id);
        self.browser_storage.removed.insert(id.clone());
        self.browser_storage.pins.remove(&id);
        let Some(handle) = self.handle.clone() else {
            return;
        };
        background("unpin", async move {
            if forget(&id).await.is_err() {
                handle.update_if(move |s, tx| {
                    s.browser_storage.removed.remove(&id);
                    s.toast(crate::t!("download.browser_remove_failed"), tx);
                    s.load_browser_downloads();
                    true
                });
            }
        });
    }

    pub fn remove_download(&mut self, id: &str, _tx: &mut Tx) {
        self.active_dialog = None;
        self.forget_browser_book(id.to_owned());
    }

    pub(super) fn cancel_source_downloads(&mut self, source: &str, remove: bool) {
        let prefix = format!("{source}:");
        let ids: Vec<_> = self
            .browser_storage
            .pending
            .keys()
            .filter(|id| id.starts_with(&prefix))
            .chain(
                self.browser_storage
                    .pins
                    .keys()
                    .filter(|id| remove && id.starts_with(&prefix)),
            )
            .cloned()
            .collect();
        for id in ids {
            self.forget_browser_book(id);
        }
    }

    pub(super) fn play_downloaded(
        &mut self,
        mut book: Book,
        at: Option<f64>,
        _tx: &mut Tx,
    ) -> bool {
        let Some(item) = self.browser_storage.pins.get(&book.id) else {
            return false;
        };
        let Some(source) = self
            .server_sources
            .iter()
            .find(|s| s.enabled && s.id == book.source_id)
        else {
            return false;
        };
        let (Some(handle), Ok(client)) = (self.handle.clone(), Client::new(&source.server)) else {
            return false;
        };
        book.chapters.clone_from(&item.book.chapters);
        book.duration = item.book.duration;
        let id = book.id.clone();
        self.play_seq += 1;
        let generation = self.play_seq;
        self.play_loading = Some(id.clone());
        background("browser-open", async move {
            let urls = open_book_files(&id)
                .await
                .ok()
                .and_then(|v| v.as_string())
                .and_then(|data| serde_json::from_str::<Vec<String>>(&data).ok());
            handle.update_if(move |s, tx| {
                if s.play_seq != generation || s.queue_expired(tx.clock()) {
                    return false;
                }
                s.play_loading = None;
                let Some(item) = s.browser_storage.pins.get(&id) else {
                    return true;
                };
                let Some(urls) = urls.filter(|v| !v.is_empty() && v.len() == item.tracks.len())
                else {
                    s.browser_storage.pins.remove(&id);
                    s.toast(crate::t!("download.browser_failed"), tx);
                    return true;
                };
                let audio_tracks = item
                    .tracks
                    .iter()
                    .zip(urls)
                    .map(|(t, content_url)| AudioTrack {
                        index: None,
                        content_url,
                        duration: t.duration,
                        start_offset: t.start_offset,
                        mime_type: t.mime_type.clone(),
                    })
                    .collect();
                let session = PlaySession {
                    id: String::new(),
                    audio_tracks,
                };
                if let Err(error) = s.player.play_book(book, client, session, at, tx.clock()) {
                    release(&id);
                    s.toast(error.to_string(), tx);
                } else {
                    if let Some(old) = s.browser_storage.playing.replace(id.clone())
                        && old != id
                    {
                        release(&old);
                    }
                    s.playback_changed(tx);
                }
                true
            });
        });
        true
    }
}

async fn prepare(mut book: Book, client: &Client) -> Result<Pin, crate::api::Error> {
    let item = book.remote_id.as_deref().unwrap_or_default();
    let (chapters, mut tracks) = match &book.episode_id {
        Some(ep) => client.fetch_episode_tracks(item, ep).await?,
        None => client.fetch_item_tracks(item).await?,
    };
    book.chapters = chapters;
    for track in &mut tracks {
        track.content_url = client.media_url(&track.content_url)?.into();
    }
    Ok(Pin { book, tracks })
}
