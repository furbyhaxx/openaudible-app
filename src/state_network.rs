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
    pub fn on_ready(&mut self, handle: AppHandle<Self>, tx: &mut Tx) {
        self.handle = Some(handle.clone());
        #[cfg(target_os = "android")]
        super::android_auto::attach_app(handle.clone());
        tx.set_system_bars_appearance(crate::theme::bar_appearance(self.theme_mode));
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
                wake.update_if(move |state, tx| state.apply_network_status(status, tx));
            }));
        }
        if !self.network_status.online() {
            for srv in &self.server_sources {
                if srv.enabled {
                    self.stale_server_sources.insert(srv.id.clone());
                }
            }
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
                tx.set_system_bars_appearance(crate::theme::bar_appearance(state.theme_mode));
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

    /// Applies a connectivity change, marking enabled server sources stale when offline and
    /// refreshing them once when connectivity returns.
    pub fn apply_network_status(
        &mut self,
        status: hobel::connectivity::NetworkStatus,
        tx: &mut Tx,
    ) -> bool {
        if self.network_status == status {
            return false;
        }
        let was_online = self.network_status.online();
        let reconnect = !was_online && status.online();
        self.network_status = status;
        #[cfg(not(target_arch = "wasm32"))]
        self.enforce_download_policy();
        if status.online() {
            if reconnect {
                let enabled_servers: Vec<String> = self
                    .server_sources
                    .iter()
                    .filter(|s| s.enabled)
                    .map(|s| s.id.clone())
                    .collect();
                for id in enabled_servers {
                    self.stale_server_sources.insert(id);
                }
                self.refresh_stale_server_sources(tx);
                self.clear_missing_server_covers(None);
                self.attach_active_artwork();
            }
            self.clear_cover_failures();
            self.queue_cover_loads();
            self.flush_progress();
            self.flush_sessions();
            self.flush_bookmarks();
            self.check_current_position();
            self.sync_event_subscriptions(tx);
        } else {
            for srv in &self.server_sources {
                if srv.enabled {
                    self.stale_server_sources.insert(srv.id.clone());
                }
            }
            self.stop_all_events();
        }
        #[cfg(target_os = "android")]
        self.sync_android_auto();
        true
    }

    pub(super) fn request_detail(&mut self, id: String, tx: &mut Tx) {
        self.detail_seq += 1;
        self.detail_loading = None;
        self.ensure_book_cover(&id);
        if self.detail_cache.contains_key(&id) {
            return;
        }
        let Some(book) = self.book(&id).cloned() else {
            return;
        };
        if book.source_kind == SourceKind::Local {
            if let Some(scanned) = self.scanned_books.get(&id).cloned()
                && !scanned.metadata_complete
                && let Some(handle) = self.handle.clone()
            {
                let attempt = self.detail_seq;
                let source_id = book.source_id.clone();
                self.detail_loading = Some(id.clone());
                background("local-detail", async move {
                    let enriched = crate::local::probe_book_on_demand(&scanned);
                    handle.update_if(move |state, tx| {
                        if state.detail_seq != attempt {
                            return false;
                        }
                        state.detail_loading = None;
                        if !state.local_sources.iter().any(|s| s.id == source_id) {
                            return false;
                        }
                        let old_sig = state
                            .scanned_books
                            .get(&enriched.id)
                            .map(super::sources::CoverSig::from_scanned);
                        let had_unplayable =
                            enriched.tracks.iter().any(|t| t.playable == Some(false));
                        let prefs_changed =
                            crate::playable::reconcile(&mut state.unplayable_files, &enriched);
                        state.sync_local_cover_state(old_sig.as_ref(), &enriched);
                        let title = enriched.title.clone();
                        let id = enriched.id.clone();
                        state.scanned_books.insert(id.clone(), enriched);
                        let summary = state.refresh_local_catalog_with_summary(&id);
                        if prefs_changed {
                            state.save_preferences();
                        }
                        state.ensure_book_cover(&id);
                        state.save_library_db();
                        let mut report = super::sources::LocalScanReport::default();
                        report.all_unplayable = state.book(&id).is_none();
                        report.record(&title, had_unplayable, report.all_unplayable, summary);
                        report.emit_toast(state, tx);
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
        self.sync_active_player_metadata(None);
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
        self.player.cancel_pending_play_focus();
        if let Some(cancel) = self.play_cancel.take() {
            cancel.store(true, std::sync::atomic::Ordering::Release);
        }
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
        if self.is_loaded(id) && self.player.error.is_none() && !self.player.is_standby() {
            self.play_seq += 1;
            self.play_loading = None;
            self.sync_and_account_listening(tx.clock());
            if let Some(at) = at {
                self.player.seek(at);
            }
            if self.player.error.is_none() {
                self.player.play(tx.clock());
            }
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
        if self.receiver.active.is_some()
            && !self.is_loaded(id)
            && self.handoff_book_to_active_receiver(book.clone(), at, tx)
        {
            return;
        }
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

    pub(super) fn handle_failed_local(
        &mut self,
        failed: crate::player::FailedLocal,
        tx: &mut Tx,
    ) -> bool {
        let Some(book) = self.player.book().cloned() else {
            return false;
        };
        if crate::playable::is_device_error(&failed.reason) {
            return false;
        }
        match book.source_kind {
            SourceKind::Server => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    if crate::playable::is_unplayable_reason(&failed.reason)
                        || !local_file_intact(&failed.track)
                    {
                        self.invalidate_downloaded_track(
                            &book.id,
                            failed.track_index,
                            &failed.reason,
                        );
                        if self.network_status.online()
                            && self.client_for(&book.source_id).is_some()
                        {
                            self.play_book(&book.id, Some(failed.position), tx);
                            return true;
                        }
                        self.update_book_position();
                        return false;
                    }
                }
                self.verify_failed_track(failed.track, failed.position);
                false
            }
            SourceKind::Local => {
                if crate::playable::is_unplayable_reason(&failed.reason) {
                    self.verify_failed_track(failed.track, failed.position);
                    return false;
                }
                self.play_server_copy(&book.id, Some(failed.position), tx)
            }
            SourceKind::Demo => false,
        }
    }

    /// Re-probes a file the player rejected. Only a file the probe also finds without audio is
    /// hidden or invalidated; a player-side failure leaves the library untouched.
    pub(super) fn verify_failed_track(&mut self, track: LocalTrack, position: f64) {
        let book_id = self.player.book().map(|book| book.id.clone());
        let book_kind = self.player.book().map(|book| book.source_kind);
        let Some(handle) = self.ui_dispatcher() else {
            #[cfg(not(target_arch = "wasm32"))]
            if track.file_handle().path().is_some() {
                let playable = crate::local::track_playable(&track);
                if playable == Some(false) && book_kind == Some(SourceKind::Local) {
                    let file = crate::playable::FileIdentity::from_track(&track);
                    let stamp = file.stamp();
                    self.unplayable_files.insert(file.key, stamp);
                    self.save_preferences();
                    if let Some(id) = &book_id {
                        self.refresh_local_catalog(id);
                    }
                }
            }
            return;
        };
        background("verify-track", async move {
            let playable = crate::local::track_playable(&track);
            if playable == Some(true) {
                return;
            }
            let file = crate::playable::FileIdentity::from_track(&track);
            handle.update_if(move |state, tx| {
                if playable == Some(false) {
                    if book_kind == Some(SourceKind::Server) {
                        #[cfg(not(target_arch = "wasm32"))]
                        if state.player.book().map(|book| &book.id) == book_id.as_ref()
                            && let Some((id, track_idx)) = state
                                .player
                                .active_track()
                                .map(|(id, idx)| (id.to_owned(), idx))
                        {
                            let reason = state
                                .player
                                .error
                                .clone()
                                .unwrap_or_else(|| "Unplayable downloaded audio".into());
                            state.invalidate_downloaded_track(&id, track_idx, &reason);
                            if let Some(book) = state.player.book().cloned()
                                && state.network_status.online()
                                && state.client_for(&book.source_id).is_some()
                            {
                                state.play_book(&id, Some(position), tx);
                            }
                        }
                        return true;
                    }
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
                    return true;
                }
                if playable.is_none()
                    && book_kind == Some(SourceKind::Local)
                    && let Some(id) = &book_id
                    && state.player.book().is_some_and(|book| &book.id == id)
                {
                    return state.play_server_copy(id, Some(position), tx);
                }
                false
            });
        });
    }

    pub(super) fn hide_unplayable_file(
        &mut self,
        file: crate::playable::FileIdentity,
        tx: &mut Tx,
    ) {
        let book_id = self.player.book().map(|book| book.id.clone());
        let position = self.player.position();
        let server_copy_id = book_id
            .as_ref()
            .and_then(|id| self.server_copies.get(id))
            .map(|copy| copy.id.clone());
        let scanned = book_id
            .as_ref()
            .and_then(|id| self.scanned_books.get(id).cloned());
        let mapped = scanned.as_ref().and_then(|scanned| {
            let before = crate::playable::project(scanned, &self.unplayable_files)?;
            if !self.local_timelines.contains_key(&scanned.id) {
                let spans = crate::playable::timeline_spans(&before.tracks);
                if crate::playable::timeline_usable(&spans) {
                    self.local_timelines.insert(scanned.id.clone(), spans);
                }
            }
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
        if let Some(id) = &book_id
            && (self.local_progress.contains_key(id) || position > 0.0)
        {
            let finished = self.is_finished(id);
            let entry = self.local_progress.entry(id.clone()).or_default();
            entry.position = position;
            entry.finished |= finished;
            entry.updated_at = crate::model::now_ms();
        }
        self.close_active_session(tx.clock());
        self.player.stop();
        if let Some(id) = &book_id {
            self.refresh_local_catalog(id);
        }
        self.save_preferences();
        if let Some(id) = book_id {
            if self.book(&id).is_some() {
                self.play_book(&id, mapped, tx);
                self.toast(crate::t!("toast.file_unplayable"), tx);
            } else if let Some(copy_id) = server_copy_id
                && self.book(&copy_id).is_some()
            {
                self.play_book(&copy_id, Some(position), tx);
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
        let old_timeline = self.local_timelines.get(&book.id).cloned();
        let Some(prepared) = prepare_local(
            &book,
            &scanned,
            &self.unplayable_files,
            old_timeline.as_deref(),
            at,
        ) else {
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

        let Some(handle) = self.ui_dispatcher() else {
            match resolve_local_track_path(&target_track) {
                Ok(resolved) => {
                    if let Err(err) = self.player.play_local_book(
                        book.clone(),
                        tracks,
                        resolved,
                        track_idx,
                        Some(start_pos),
                        tx.clock(),
                    ) && !self.play_server_copy(&book.id, at, tx)
                    {
                        if self.is_loaded(&book.id) {
                            self.player.set_error_paused(err.clone(), at);
                        }
                        self.toast(err, tx);
                    } else if self.is_loaded(&book.id) {
                        let pos = self.player.position();
                        self.start_listening_session(&book, None, pos, tx.clock());
                        self.attach_cached_artwork(&book.id);
                        self.playback_changed(tx);
                    }
                }
                Err(err) => {
                    if !self.play_server_copy(&book.id, at, tx) {
                        if self.is_loaded(&book.id) {
                            self.player.set_error_paused(err.clone(), at);
                        }
                        self.toast(err, tx);
                    }
                }
            }
            return;
        };

        let id = book.id.clone();
        self.play_seq += 1;
        let attempt = self.play_seq;
        self.play_loading = Some(id.clone());
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.play_cancel = Some(cancel.clone());
        let focus_epoch = self.player.begin_play_focus();
        let records = self.unplayable_files.clone();
        let old_timeline = self.local_timelines.get(&id).cloned();
        if !background("play-local", async move {
            let scanned = if scanned.metadata_complete {
                scanned
            } else {
                crate::local::probe_book_on_demand(&scanned)
            };
            let mut records = records;
            crate::playable::reconcile(&mut records, &scanned);
            let prepared = prepare_local(&book, &scanned, &records, old_timeline.as_deref(), at);
            #[cfg(not(target_arch = "wasm32"))]
            let resolved = prepared.as_ref().map(|prepared| {
                crate::player::resolve_local_track_path_cancellable(
                    &prepared.tracks[prepared.track_idx],
                    Some(&cancel),
                )
            });
            #[cfg(target_arch = "wasm32")]
            let resolved = {
                let _ = cancel;
                prepared
                    .as_ref()
                    .map(|prepared| resolve_local_track_path(&prepared.tracks[prepared.track_idx]))
            };
            let cover = crate::local::read_cover_bytes(&scanned);
            handle.update_if(move |state, tx| {
                if state.play_seq != attempt || state.queue_expired(tx.clock()) {
                    return false;
                }
                state.play_loading = None;
                state.play_cancel = None;
                let old_sig = state
                    .scanned_books
                    .get(&scanned.id)
                    .map(super::sources::CoverSig::from_scanned);
                crate::playable::reconcile(&mut state.unplayable_files, &scanned);
                state.sync_local_cover_state(old_sig.as_ref(), &scanned);
                state
                    .scanned_books
                    .insert(scanned.id.clone(), scanned.clone());
                state.refresh_local_catalog(&scanned.id);
                state.save_preferences();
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
                        let allow_play = !state.player.focus_blocked_since(focus_epoch);
                        if let Err(err) = state.player.play_local_book_with_auto(
                            prepared.book,
                            prepared.tracks,
                            path,
                            prepared.track_idx,
                            Some(prepared.position),
                            tx.clock(),
                            allow_play,
                        ) {
                            if !state.play_server_copy(&id, at, tx) {
                                if state.is_loaded(&id) {
                                    state.player.set_error_paused(err.clone(), at);
                                }
                                #[cfg(target_os = "android")]
                                state.report_auto_play_failure(&err, false);
                                state.toast(err, tx);
                            }
                        } else {
                            if allow_play {
                                let pos = state.player.position();
                                state.start_listening_session(&session_book, None, pos, tx.clock());
                            }
                            if let Some(bytes) = cover {
                                state.store_cover(id.clone(), bytes);
                            } else {
                                state.attach_cached_artwork(&id);
                            }
                            state.playback_changed(tx);
                        }
                    }
                    Some(Err(err)) if err == "cancelled" => return false,
                    Some(Err(err)) => {
                        if !state.play_server_copy(&id, at, tx) {
                            if state.is_loaded(&id) {
                                state.player.set_error_paused(err.clone(), at);
                            }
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
            self.play_cancel = None;
            self.toast(crate::t!("toast.could_not_start_local"), tx);
        }
    }

    /// Plays the server copy of a local book whose files cannot be read, from where the local
    /// book stopped. Returns false when there is no copy or no signed-in server.
    fn play_server_copy(&mut self, local_id: &str, at: Option<f64>, tx: &mut Tx) -> bool {
        let Some(copy) = self.server_copies.get(local_id).cloned() else {
            return false;
        };
        let can_stream = self.network_status.online() && self.client_for(&copy.source_id).is_some();
        if !can_stream && !self.downloads.store.is_complete(&copy.id) {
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

    pub(super) fn refresh_local_catalog(&mut self, id: &str) {
        let _ = self.refresh_local_catalog_with_summary(id);
    }

    fn refresh_local_catalog_with_summary(&mut self, id: &str) -> super::sources::RemapSummary {
        let Some(scanned) = self.scanned_books.get(id).cloned() else {
            return super::sources::RemapSummary::default();
        };
        let source_id = scanned.source_id.clone();
        let source_name = self
            .local_sources
            .iter()
            .find(|source| source.id == source_id)
            .map(|source| source.name.clone())
            .unwrap_or_else(|| "Local Folder".into());
        let projected = crate::playable::project(&scanned, &self.unplayable_files);
        let summary = self.reconcile_local_timeline(
            id,
            &scanned.tracks,
            projected.as_ref().map(|item| item.tracks.as_slice()),
            true,
        );
        if summary.changed_prefs {
            self.save_preferences();
        }
        let visible = projected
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
        summary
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
        let (Some(handle), Some(client)) = (self.ui_dispatcher(), self.client_for(&book.source_id))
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
        let focus_epoch = self.player.begin_play_focus();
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
                        let allow_play = !state.player.focus_blocked_since(focus_epoch);
                        if let Err(error) = state.player.play_book_with_auto(
                            book.clone(),
                            client.clone(),
                            play,
                            at,
                            tx.clock(),
                            allow_play,
                        ) {
                            super::sessions::close_orphaned_session(client, session_id);
                            #[cfg(target_os = "android")]
                            state.report_auto_play_failure(&error.to_string(), false);
                            state.toast(error.to_string(), tx);
                        } else {
                            if allow_play {
                                state.start_listening_session(
                                    &book,
                                    Some(session_id),
                                    state.player.position(),
                                    tx.clock(),
                                );
                            } else {
                                super::sessions::close_orphaned_session(client, session_id);
                            }
                            state.attach_cached_artwork(&id);
                            state.playback_changed(tx);
                        }
                    }
                    Err(error) => {
                        if matches!(error, crate::api::Error::Http(401)) {
                            state.expire_server_session(&source_id);
                        }
                        let msg = error.to_string();
                        if state.is_loaded(&id) && state.player.error.is_some() {
                            state.player.error = Some(msg.clone());
                        }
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
        self.attach_active_artwork();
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
    old_timeline: Option<&[crate::playable::TrackSpan]>,
    at: Option<f64>,
) -> Option<PreparedLocal> {
    let projected = crate::playable::project(scanned, records)?;
    let base_pos = match at {
        Some(explicit) => explicit,
        None if crate::model::reached_end(book.position, book.duration) => 0.0,
        None => {
            let to_spans = crate::playable::timeline_spans(&projected.tracks);
            match old_timeline {
                Some(from_spans)
                    if crate::playable::timeline_usable(from_spans)
                        && crate::playable::timeline_usable(&to_spans)
                        && !crate::playable::timelines_match(from_spans, &to_spans) =>
                {
                    crate::playable::map_timeline_point(from_spans, &to_spans, book.position)
                        .position()
                }
                _ => book.position,
            }
        }
    };
    let position = base_pos.clamp(0.0, projected.duration.max(0.0));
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

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn local_file_intact(track: &LocalTrack) -> bool {
    let Ok(meta) = std::fs::metadata(&track.path) else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 {
        return false;
    }
    if let Some(expected) = track.file_size
        && expected > 0
        && meta.len() != expected
    {
        return false;
    }
    std::fs::File::open(&track.path).is_ok()
}
