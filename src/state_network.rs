use std::collections::HashMap;
use std::sync::Arc;

use hobel::{AppHandle, TextEdit, Tx};

use super::State;
use super::storage::{self, background};
use crate::api::{Client, Error, PlaySession};
use crate::local::{LocalTrack, ScannedBook};
use crate::model::Book;
use crate::playable::FileStamp;
use crate::player::{local_track_at, resolve_local_track_path};
use crate::sources::book_from_scanned;
use crate::sources::{SourceKind, tag_server_book};

const MAX_DETAILS: usize = 24;

impl State {
    pub fn on_ready(&mut self, handle: AppHandle<Self>, _tx: &mut Tx) {
        self.handle = Some(handle.clone());
        #[cfg(target_os = "android")]
        super::android_auto::attach_app(handle.clone());
        self.sync_window_scheme();
        // Android drains app updates while locked, but defers frame polls until unlock. The
        // player's background clock and the media controls wake this poll, which keeps the
        // position, chapter and progress checkpoints moving with the screen off.
        let media = handle.clone();
        self.player.setup(Arc::new(move || {
            media.update_if(|state, tx| state.poll_playback(tx.clock(), tx));
        }));
        self.network_status = hobel::connectivity::current();
        if self._net_sub.is_none() {
            let wake = handle.clone();
            self._net_sub = Some(hobel::connectivity::subscribe(move || {
                let status = hobel::connectivity::current();
                wake.update_if(move |state, tx| {
                    if state.network_status != status {
                        let reconnect = !state.network_status.online() && status.online();
                        state.network_status = status;
                        #[cfg(not(target_arch = "wasm32"))]
                        state.enforce_download_policy();
                        if reconnect {
                            let ids: Vec<_> = state
                                .server_sources
                                .iter()
                                .filter(|s| s.enabled)
                                .map(|s| s.id.clone())
                                .collect();
                            for id in ids {
                                state.refresh_server_source(&id, tx);
                            }
                        }
                        if status.online() {
                            state.flush_progress();
                            state.flush_sessions();
                            state.flush_bookmarks();
                            state.check_current_position();
                            state.sync_event_subscriptions(tx);
                        } else {
                            state.stop_all_events();
                        }
                        #[cfg(target_os = "android")]
                        state.sync_android_auto();
                        true
                    } else {
                        false
                    }
                });
            }));
        }
        if self.demo_scene || self.storage.has_backend() {
            return;
        }
        let attempt = self.connection_seq;
        background("start", async move {
            let loaded = storage::load();
            let auto = cfg!(debug_assertions)
                && std::env::var("OPENAUDIBLE_AUTO_LOGIN").as_deref() == Ok("1");
            let password = auto
                .then(|| std::env::var("OPENAUDIBLE_PASSWORD").ok())
                .flatten();
            #[cfg(not(target_arch = "wasm32"))]
            let loaded_handle = handle.clone();
            handle.update_if(move |state, tx| {
                tx.instant();
                state.apply_storage(loaded.storage, loaded.settings);
                #[cfg(target_arch = "wasm32")]
                state.load_browser_downloads();
                #[cfg(not(target_arch = "wasm32"))]
                let store = state.downloads.store.clone();
                #[cfg(not(target_arch = "wasm32"))]
                background("downloads-load", async move {
                    store.load();
                    loaded_handle.update_if(|state, _| {
                        state.downloads_loaded();
                        true
                    });
                });
                state.schedule_initial_update_check(tx);
                state.server_sessions = loaded.sessions;
                if state.connection_seq != attempt {
                    if state.demo_mode && state.bookmarks.is_empty() {
                        state.bookmarks = state.storage.demo_bookmarks.clone();
                    }
                    return true;
                }
                state.flush_progress();
                state.flush_sessions();
                state.flush_bookmarks();
                if state.has_configured_sources() {
                    state.onboarding.open = false;
                    // Hydrate persisted local library entries immediately so the full library
                    // appears on frame 1 without waiting for any filesystem/SAF scan.
                    let local_ids: Vec<String> =
                        state.local_sources.iter().map(|s| s.id.clone()).collect();
                    let server_ids: Vec<String> = state
                        .server_sources
                        .iter()
                        .filter(|s| s.enabled)
                        .map(|s| s.id.clone())
                        .collect();
                    for id in &local_ids {
                        if let Some(persisted) = loaded.library_db.sources.get(id)
                            && !persisted.is_empty()
                        {
                            let scanned: Vec<crate::local::ScannedBook> = persisted
                                .iter()
                                .cloned()
                                .map(crate::library_db::PersistedBook::into_scanned)
                                .collect();
                            let count = scanned.len();
                            state.install_local_index(
                                id,
                                scanned,
                                crate::sources::SourceStatus::Ready { count },
                            );
                        }
                    }
                    for id in local_ids {
                        if !state.local_sources.iter().any(|s| s.id == id && s.enabled) {
                            continue;
                        }
                        state.scan_local_source_quiet(&id, tx);
                    }
                    for id in server_ids {
                        state.refresh_server_source(&id, tx);
                    }
                    state.sync_event_subscriptions(tx);
                } else if let Some(password) = password {
                    state.onboarding.open = true;
                    state.onboarding.step = super::OnboardingStep::AddServer;
                    state.onboarding.server_url = TextEdit::new(crate::api::dev_server());
                    state.onboarding.username = TextEdit::new(crate::api::dev_username());
                    state.onboarding.password = TextEdit::new(password).secure();
                    state.submit_server_source(tx);
                } else if auto {
                    state.onboarding.open = true;
                    state.onboarding.step = super::OnboardingStep::AddServer;
                    state.onboarding.error =
                        Some("Set OPENAUDIBLE_PASSWORD to use automatic sign-in.".into());
                }
                #[cfg(target_os = "android")]
                state.sync_android_auto();
                true
            });
        });
    }

    pub fn refresh_library(&mut self, tx: &mut Tx) {
        self.flush_progress();
        self.flush_sessions();
        self.flush_bookmarks();
        self.check_current_position();
        self.refresh_all_sources(tx);
    }

    pub(super) fn request_detail(&mut self, id: String, tx: &mut Tx) {
        self.detail_seq += 1;
        self.detail_loading = None;
        if self.detail_cache.contains_key(&id) {
            return;
        }
        let Some(book) = self.book(&id).cloned() else {
            return;
        };
        if book.has_cover && !self.has_loaded_cover(&id) {
            self.covers_missing.remove(&id);
            match book.source_kind {
                SourceKind::Local => self.fetch_local_covers(vec![id.clone()]),
                SourceKind::Server => {
                    if let Some(remote_id) = &book.remote_id {
                        self.fetch_server_covers(vec![(
                            id.clone(),
                            book.source_id.clone(),
                            remote_id.clone(),
                        )]);
                    }
                }
                SourceKind::Demo => {}
            }
        }
        if book.source_kind == SourceKind::Local {
            if let Some(scanned) = self.scanned_books.get(&id).cloned()
                && !scanned.metadata_complete
                && let Some(handle) = self.handle.clone()
            {
                let attempt = self.detail_seq;
                let source_id = book.source_id.clone();
                let source_name = book.source_name.clone();
                self.detail_loading = Some(id.clone());
                background("local-detail", async move {
                    let enriched = crate::local::probe_book_on_demand(&scanned);
                    handle.update_if(move |state, _| {
                        if state.detail_seq != attempt {
                            return false;
                        }
                        state.detail_loading = None;
                        if !state.local_sources.iter().any(|s| s.id == source_id) {
                            return false;
                        }
                        let updated = crate::sources::book_from_scanned(
                            &enriched,
                            &source_name,
                            state.local_progress.get(&enriched.id),
                        );
                        if updated.has_cover && !state.has_loaded_cover(&enriched.id) {
                            state.covers_missing.remove(&enriched.id);
                            state.fetch_local_covers(vec![enriched.id.clone()]);
                        }
                        if let Some(list) = state.source_books.get_mut(&source_id)
                            && let Some(slot) = list.iter_mut().find(|b| b.id == enriched.id)
                        {
                            *slot = updated.clone();
                        }
                        state.scanned_books.insert(enriched.id.clone(), enriched);
                        state.cache_detail(updated);
                        state.rebuild_merged_catalog();
                        state.save_library_db();
                        true
                    });
                });
            }
            return;
        }
        if book.source_kind != SourceKind::Server {
            return;
        }
        let Some(remote_id) = book.remote_id.clone() else {
            return;
        };
        let (Some(handle), Some(client)) = (self.handle.clone(), self.client_for(&book.source_id))
        else {
            return;
        };
        let source_id = book.source_id.clone();
        let source_name = book.source_name.clone();
        let episode_id = book.episode_id.clone();
        let attempt = self.detail_seq;
        self.detail_loading = Some(id.clone());
        if !background("detail", async move {
            let result = match &episode_id {
                Some(ep_id) => client.fetch_episode_detail(&remote_id, ep_id).await,
                None => client.fetch_item_detail(&remote_id).await,
            };
            handle.update_if(move |state, tx| {
                if state.detail_seq != attempt {
                    return false;
                }
                state.detail_loading = None;
                match result {
                    Ok(raw) => state.cache_detail(tag_server_book(raw, &source_id, &source_name)),
                    Err(error) => state.toast(error.to_string(), tx),
                }
                true
            });
        }) {
            self.detail_loading = None;
            self.toast(crate::t!("toast.could_not_load_details"), tx);
        }
    }

    fn cache_detail(&mut self, mut detail: Book) {
        if let Some(book) = self.books.iter().find(|book| book.id == detail.id) {
            detail.position = book.position;
            detail.finished = book.finished;
        }
        self.detail_order.retain(|id| *id != detail.id);
        while self.detail_order.len() >= MAX_DETAILS {
            if let Some(id) = self.detail_order.pop_front() {
                self.detail_cache.remove(&id);
            }
        }
        self.detail_order.push_back(detail.id.clone());
        self.detail_cache.insert(detail.id.clone(), detail);
    }

    pub fn play_book(&mut self, id: &str, at: Option<f64>, tx: &mut Tx) {
        self.remote_lists.remote_play_queue.clear();
        self.play_book_for_remote_list(id, at, tx);
    }

    pub(super) fn play_book_for_remote_list(&mut self, id: &str, at: Option<f64>, tx: &mut Tx) {
        self.cancel_play_request();
        if !self.check_before_play(id, at) {
            self.play_checked(id, at, tx);
        }
    }

    pub(super) fn cancel_play_request(&mut self) {
        self.play_seq += 1;
        self.play_loading = None;
        self.queue_start = None;
        self.remote_lists.remote_queue_start = None;
    }

    pub fn play_queued(&mut self, id: &str, automatic: bool, tx: &mut Tx) {
        self.remote_lists.remote_play_queue.clear();
        self.cancel_play_request();
        let deadline = automatic.then(|| self.player.clock_deadline()).flatten();
        self.queue_start = Some((id.to_owned(), deadline));
        if !self.check_before_play(id, None) {
            self.play_checked(id, None, tx);
        }
    }

    pub(super) fn queue_expired(&mut self, now: f64) -> bool {
        if self
            .queue_start
            .as_ref()
            .is_some_and(|(_, due)| due.is_some_and(|end| now >= end))
        {
            self.cancel_play_request();
            self.player
                .set_sleep_timer(crate::model::SleepTimer::Off, now);
            return true;
        }
        false
    }

    pub(super) fn commit_queue_start(&mut self, tx: &mut Tx) {
        let Some((id, _)) = &self.queue_start else {
            return;
        };
        if self.is_loaded(id) && self.player.audio_started() {
            self.queue.retain(|item| item != id);
            self.queue_start = None;
            self.save_preferences();
            self.toast(crate::t!("toast.playing_next"), tx);
        }
    }

    pub(super) fn play_checked(&mut self, id: &str, at: Option<f64>, tx: &mut Tx) {
        if self.book(id).is_some_and(|b| b.ebook_only) {
            self.toast(crate::t!("book.ebook_only"), tx);
            return;
        }
        if self.queue_expired(tx.clock()) || self.remote_queue_expired(tx.clock()) {
            return;
        }
        if self.play_loading.as_deref() == Some(id) {
            return;
        }
        request_playback_notification_permission();
        if self.is_loaded(id) && self.player.error.is_none() {
            self.play_seq += 1;
            self.play_loading = None;
            self.sync_and_account_listening(tx.clock());
            if let Some(at) = at {
                self.player.seek(at);
            }
            self.player.play(tx.clock());
            self.ensure_session_for_loaded(tx.clock());
            self.playback_changed(tx);
            return;
        }
        let Some(book) = self.book(id).cloned() else {
            return;
        };
        self.update_book_position();
        self.sync_progress(tx.clock(), true);
        self.sync_and_account_listening(tx.clock());
        match book.source_kind {
            SourceKind::Demo => {
                self.close_active_session(tx.clock());
                self.player.load_demo(book, tx.clock(), true);
                if let Some(at) = at {
                    self.player.seek(at);
                }
                self.playback_changed(tx);
            }
            SourceKind::Local => self.play_local(book, at, tx),
            SourceKind::Server => self.play_server(book, at, tx),
        }
    }

    /// Re-probes a file the player rejected. Only a file the probe also finds without audio is
    /// hidden; a player-side failure leaves the library untouched.
    pub(super) fn verify_failed_track(&mut self, track: LocalTrack) {
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let book_id = self.player.book().map(|book| book.id.clone());
        background("verify-track", async move {
            if crate::local::track_playable(&track) != Some(false) {
                return;
            }
            let file = crate::playable::FileIdentity::from_track(&track);
            handle.update_if(move |state, tx| {
                if state.player.book().map(|book| &book.id) != book_id.as_ref() {
                    let stamp = file.stamp();
                    state.unplayable_files.insert(file.key, stamp);
                    state.save_preferences();
                    if let Some(id) = &book_id {
                        state.refresh_local_catalog(id);
                    }
                    return true;
                }
                state.hide_unplayable_file(file, tx);
                true
            });
        });
    }

    fn hide_unplayable_file(&mut self, file: crate::playable::FileIdentity, tx: &mut Tx) {
        let book_id = self.player.book().map(|book| book.id.clone());
        let position = self.player.position();
        let scanned = book_id
            .as_ref()
            .and_then(|id| self.scanned_books.get(id).cloned());
        let mapped = scanned.as_ref().and_then(|scanned| {
            let before = crate::playable::project(scanned, &self.unplayable_files)?;
            self.unplayable_files.insert(file.key.clone(), file.stamp());
            let after = crate::playable::project(scanned, &self.unplayable_files)?;
            Some(crate::playable::map_position(
                &before.tracks,
                &after.tracks,
                position,
            ))
        });
        if mapped.is_none() {
            let stamp = file.stamp();
            self.unplayable_files.insert(file.key, stamp);
        }
        self.save_preferences();
        if let Some(id) = &book_id {
            self.refresh_local_catalog(id);
        }
        self.close_active_session(tx.clock());
        self.player.stop();
        if let Some(id) = book_id {
            if self.book(&id).is_some() {
                self.play_book(&id, mapped, tx);
                self.toast(crate::t!("toast.file_unplayable"), tx);
            } else {
                self.toast(crate::t!("toast.no_playable_files"), tx);
            }
        } else {
            self.toast(crate::t!("toast.file_unplayable"), tx);
        }
    }

    fn play_local(&mut self, book: Book, at: Option<f64>, tx: &mut Tx) {
        let Some(scanned) = self.scanned_books.get(&book.id).cloned() else {
            if self.play_server_copy(&book.id, at, tx) {
                return;
            }
            #[cfg(target_os = "android")]
            self.report_auto_play_failure(crate::t!("toast.local_files_missing"), false);
            self.toast(crate::t!("toast.local_files_missing"), tx);
            return;
        };
        let Some(prepared) = prepare_local(&book, &scanned, &self.unplayable_files, at) else {
            if self.play_server_copy(&book.id, at, tx) {
                return;
            }
            #[cfg(target_os = "android")]
            self.report_auto_play_failure(crate::t!("toast.no_playable_files"), false);
            self.toast(crate::t!("toast.no_playable_files"), tx);
            return;
        };
        let start_pos = prepared.position;
        let track_idx = prepared.track_idx;
        let tracks = prepared.tracks;
        let target_track = tracks[track_idx].clone();
        let book = prepared.book;

        let Some(handle) = self.handle.clone() else {
            match resolve_local_track_path(&target_track) {
                Ok(resolved) => {
                    if let Err(err) = self.player.play_local_book(
                        book.clone(),
                        tracks,
                        resolved,
                        track_idx,
                        Some(start_pos),
                        tx.clock(),
                    ) {
                        self.toast(err, tx);
                    } else {
                        let pos = self.player.position();
                        self.start_listening_session(&book, None, pos, tx.clock());
                        self.attach_cached_artwork(&book.id);
                        self.playback_changed(tx);
                    }
                }
                Err(err) => self.toast(err, tx),
            }
            return;
        };

        let id = book.id.clone();
        self.play_seq += 1;
        let attempt = self.play_seq;
        self.play_loading = Some(id.clone());
        let records = self.unplayable_files.clone();
        if !background("play-local", async move {
            let scanned = if scanned.metadata_complete {
                scanned
            } else {
                crate::local::probe_book_on_demand(&scanned)
            };
            let mut records = records;
            crate::playable::reconcile(&mut records, &scanned);
            let prepared = prepare_local(&book, &scanned, &records, at);
            let resolved = prepared
                .as_ref()
                .map(|prepared| resolve_local_track_path(&prepared.tracks[prepared.track_idx]));
            let cover = crate::local::read_cover_bytes(&scanned);
            handle.update_if(move |state, tx| {
                if state.play_seq != attempt || state.queue_expired(tx.clock()) {
                    return false;
                }
                state.play_loading = None;
                crate::playable::reconcile(&mut state.unplayable_files, &scanned);
                state.save_preferences();
                state
                    .scanned_books
                    .insert(scanned.id.clone(), scanned.clone());
                state.refresh_local_catalog(&scanned.id);
                let Some(prepared) = prepared else {
                    if state.play_server_copy(&id, at, tx) {
                        return true;
                    }
                    #[cfg(target_os = "android")]
                    state.report_auto_play_failure(crate::t!("toast.no_playable_files"), false);
                    state.toast(crate::t!("toast.no_playable_files"), tx);
                    return true;
                };
                match resolved {
                    Some(Ok(path)) => {
                        state.sync_and_account_listening(tx.clock());
                        let session_book = prepared.book.clone();
                        if let Err(err) = state.player.play_local_book(
                            prepared.book,
                            prepared.tracks,
                            path,
                            prepared.track_idx,
                            Some(prepared.position),
                            tx.clock(),
                        ) {
                            if !state.play_server_copy(&id, at, tx) {
                                #[cfg(target_os = "android")]
                                state.report_auto_play_failure(&err, false);
                                state.toast(err, tx);
                            }
                        } else {
                            let pos = state.player.position();
                            state.start_listening_session(&session_book, None, pos, tx.clock());
                            if let Some(bytes) = cover {
                                state.store_cover(id.clone(), bytes);
                            } else {
                                state.attach_cached_artwork(&id);
                            }
                            state.playback_changed(tx);
                        }
                    }
                    Some(Err(err)) => {
                        if !state.play_server_copy(&id, at, tx) {
                            #[cfg(target_os = "android")]
                            state.report_auto_play_failure(&err, false);
                            state.toast(err, tx);
                        }
                    }
                    None => {
                        #[cfg(target_os = "android")]
                        state.report_auto_play_failure(crate::t!("toast.no_playable_files"), false);
                        state.toast(crate::t!("toast.no_playable_files"), tx);
                    }
                }
                true
            });
        }) {
            self.play_loading = None;
            self.toast(crate::t!("toast.could_not_start_local"), tx);
        }
    }

    /// Plays the server copy of a local book whose files cannot be read, from where the local
    /// book stopped. Returns false when there is no copy or no signed-in server.
    fn play_server_copy(&mut self, local_id: &str, at: Option<f64>, tx: &mut Tx) -> bool {
        let Some(copy) = self.server_copies.get(local_id).cloned() else {
            return false;
        };
        if self.client_for(&copy.source_id).is_none() && !self.downloads.store.is_complete(&copy.id)
        {
            return false;
        }
        let at = at.or_else(|| {
            self.book(local_id)
                .filter(|book| !crate::model::reached_end(book.position, book.duration))
                .map(|book| book.position)
                .filter(|position| *position > 0.0)
        });
        self.play_server(copy, at, tx);
        true
    }

    fn refresh_local_catalog(&mut self, id: &str) {
        let Some(scanned) = self.scanned_books.get(id).cloned() else {
            return;
        };
        let source_id = scanned.source_id.clone();
        let source_name = self
            .local_sources
            .iter()
            .find(|source| source.id == source_id)
            .map(|source| source.name.clone())
            .unwrap_or_else(|| "Local Folder".into());
        let visible = crate::playable::project(&scanned, &self.unplayable_files)
            .map(|item| book_from_scanned(&item, &source_name, self.local_progress.get(id)));
        if let Some(list) = self.source_books.get_mut(&source_id) {
            if let Some(slot) = list.iter_mut().find(|book| book.id == id) {
                if let Some(visible) = visible.clone() {
                    *slot = visible;
                } else {
                    list.retain(|book| book.id != id);
                }
            } else if let Some(visible) = visible.clone() {
                list.push(visible);
            }
        }
        if let Some(visible) = visible {
            self.cache_detail(visible);
        }
        self.rebuild_merged_catalog();
    }

    fn play_server(&mut self, book: Book, at: Option<f64>, tx: &mut Tx) {
        if self.play_downloaded(book.clone(), at, tx) {
            return;
        }
        if !self.network_status.online() {
            self.toast(crate::t!("toast.not_downloaded_offline"), tx);
            return;
        }
        let Some(remote_id) = book.remote_id.clone() else {
            return;
        };
        let (Some(handle), Some(client)) = (self.handle.clone(), self.client_for(&book.source_id))
        else {
            self.toast(crate::t!("toast.sign_in_to_play"), tx);
            return;
        };
        let id = book.id.clone();
        let source_id = book.source_id.clone();
        let source_name = book.source_name.clone();
        self.play_seq += 1;
        let attempt = self.play_seq;
        self.play_loading = Some(id.clone());
        let device = self.device_info();
        if !background("play", async move {
            let result =
                prepare_play(&client, book, &remote_id, &source_id, &source_name, &device).await;
            handle.update_if(move |state, tx| {
                if state.play_seq != attempt || state.queue_expired(tx.clock()) {
                    if let Ok((_, play)) = result {
                        super::sessions::close_orphaned_session(client, play.id);
                    }
                    return false;
                }
                state.play_loading = None;
                match result {
                    Ok((book, play)) => {
                        let id = book.id.clone();
                        state.cache_detail(book);
                        let book = state.book(&id).expect("fetched book").clone();
                        #[cfg(not(target_arch = "wasm32"))]
                        state.reconcile_streaming_manifest(&book, &play.audio_tracks);
                        state.sync_and_account_listening(tx.clock());
                        let session_id = play.id.clone();
                        if let Err(error) = state.player.play_book(
                            book.clone(),
                            client.clone(),
                            play,
                            at,
                            tx.clock(),
                        ) {
                            super::sessions::close_orphaned_session(client, session_id);
                            #[cfg(target_os = "android")]
                            state.report_auto_play_failure(&error.to_string(), false);
                            state.toast(error.to_string(), tx);
                        } else {
                            state.start_listening_session(
                                &book,
                                Some(session_id),
                                state.player.position(),
                                tx.clock(),
                            );
                            state.attach_cached_artwork(&id);
                            state.playback_changed(tx);
                        }
                    }
                    Err(error) => {
                        if matches!(error, crate::api::Error::Http(401)) {
                            state.expire_server_session(&source_id);
                        }
                        let msg = error.to_string();
                        #[cfg(target_os = "android")]
                        state.report_auto_play_failure(
                            &msg,
                            matches!(error, crate::api::Error::Http(401 | 403)),
                        );
                        state.toast(msg, tx);
                    }
                }
                true
            });
        }) {
            self.play_loading = None;
            self.toast(crate::t!("toast.could_not_start_play"), tx);
        }
    }

    pub(super) fn attach_cached_artwork(&mut self, id: &str) {
        if let Some((_, _, bytes)) = self.covers.iter().find(|(key, _, _)| key == id) {
            self.player.set_artwork(id, bytes);
        }
    }

    pub fn sync_now(&mut self, tx: &mut Tx) {
        let guest_server = self.player.book().is_some_and(|b| {
            b.source_kind == SourceKind::Server
                && self.client_for(&b.source_id).is_some()
                && !self.source_allows_sync(&b.source_id)
        });
        if guest_server {
            self.toast(crate::t!("toast.guest_sync_unsupported"), tx);
            return;
        }
        self.update_book_position();
        self.progress.last = None;
        self.sync_progress(tx.clock(), true);
        self.sync_active_session(tx.clock(), true);
        self.flush_sessions();
        self.flush_bookmarks();
        self.sync_bookmarks_for_active_book();
        let has_server = self.player.book().is_some_and(|b| {
            b.source_kind == SourceKind::Server && self.client_for(&b.source_id).is_some()
        });
        self.toast(
            if has_server {
                crate::t!("toast.progress_synced")
            } else {
                crate::t!("toast.local_progress_saved")
            },
            tx,
        );
    }
}

fn request_playback_notification_permission() {
    #[cfg(target_os = "android")]
    {
        use hobel::android::permissions::{PermissionStatus, query, request};
        const POST_NOTIFICATIONS: &str = "android.permission.POST_NOTIFICATIONS";
        if query(POST_NOTIFICATIONS) == PermissionStatus::Undetermined {
            request(POST_NOTIFICATIONS, |_| {});
        }
    }
}

async fn prepare_play(
    client: &Client,
    book: Book,
    remote_id: &str,
    source_id: &str,
    source_name: &str,
    device: &crate::api::sessions::DeviceInfo,
) -> Result<(Book, PlaySession), Error> {
    if let Some(episode_id) = book.episode_id.as_deref() {
        let play = client
            .play_media_session(remote_id, Some(episode_id), device)
            .await?;
        return Ok((book, play));
    }
    let book = if book.chapters.is_empty() {
        let raw = client.fetch_item_detail(remote_id).await?;
        tag_server_book(raw, source_id, source_name)
    } else {
        book
    };
    let play = client.start_play_session_for(remote_id, device).await?;
    Ok((book, play))
}

struct PreparedLocal {
    book: Book,
    tracks: Vec<LocalTrack>,
    track_idx: usize,
    position: f64,
}

fn prepare_local(
    book: &Book,
    scanned: &ScannedBook,
    records: &HashMap<String, FileStamp>,
    at: Option<f64>,
) -> Option<PreparedLocal> {
    let projected = crate::playable::project(scanned, records)?;
    let position = at
        .unwrap_or(if crate::model::reached_end(book.position, book.duration) {
            0.0
        } else {
            book.position
        })
        .clamp(0.0, projected.duration.max(0.0));
    let track_idx = local_track_at(&projected.tracks, position);
    let finished = book.finished;
    let mut book = book_from_scanned(&projected, &book.source_name, None);
    book.position = position;
    book.finished = finished;
    Some(PreparedLocal {
        book,
        tracks: projected.tracks,
        track_idx,
        position,
    })
}
