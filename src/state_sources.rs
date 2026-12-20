use std::collections::HashMap;
use std::sync::Arc;

use hobel::Tx;

use super::State;
use super::storage::background;
use crate::api::PodcastShow;
use crate::api::{Account, Client, Error};
use crate::local::{LocalSourceConfig, ScanProgress, ScannedBook};
use crate::model::{AuthSession, Book, Library, UserContext, merge_key, same_book};
use crate::sources::{
    LibrarySource, LocalProgress, ServerAuthKind, ServerSourceConfig, SourceStatus,
    book_from_scanned, build_source_list, next_source_id, tag_server_book,
};

impl State {
    fn begin_source_request(&mut self, id: &str) -> u64 {
        self.source_sequence += 1;
        self.source_requests
            .insert(id.to_owned(), self.source_sequence);
        self.source_sequence
    }

    fn finish_source_request(&mut self, id: &str, request: u64) -> bool {
        if self.source_requests.get(id) != Some(&request) {
            return false;
        }
        self.source_requests.remove(id);
        if self.source_requests.is_empty() {
            self.refresh.complete();
        }
        true
    }

    pub(super) fn invalidate_source(&mut self, id: &str) {
        if let Some(&request) = self.source_requests.get(id) {
            self.finish_source_request(id, request);
        }
        self.remote_lists.invalidate_source(id);
        self.stop_source_events(id);
        self.detail_seq += 1;
        self.detail_loading = None;
        self.play_seq += 1;
        self.play_loading = None;
        self.close_source_active_session(id);
        if self.player.book().is_some_and(|b| b.source_id == id) {
            self.player.stop();
            self.sheet.close();
        }
        self.cancel_source_downloads(id, false);
        self.invalidate_shares_for_source(id);
        self.cancel_admin_for_source(id);
    }

    pub fn configured_sources(&self) -> Vec<LibrarySource> {
        build_source_list(
            &self.local_sources,
            &self.server_sources,
            &self.source_statuses,
        )
    }

    pub fn has_configured_sources(&self) -> bool {
        !self.local_sources.is_empty() || !self.server_sources.is_empty()
    }

    pub fn enabled_sources(&self) -> Vec<LibrarySource> {
        self.configured_sources()
            .into_iter()
            .filter(|src| src.enabled)
            .collect()
    }

    pub fn set_source_filter(&mut self, source_id: Option<String>) {
        self.source_filter = source_id;
    }

    pub fn client_for(&self, source_id: &str) -> Option<Client> {
        if !self
            .server_sources
            .iter()
            .any(|s| s.enabled && s.id == source_id)
        {
            return None;
        }
        self.server_sessions
            .get(source_id)
            .and_then(|session| Client::authorized(session).ok())
    }

    pub fn source_allows_download(&self, source_id: &str) -> bool {
        self.server_sources
            .iter()
            .find(|s| s.id == source_id)
            .and_then(|s| s.user_context.as_ref())
            .is_none_or(UserContext::can_download)
    }

    pub fn source_allows_sync(&self, source_id: &str) -> bool {
        self.server_sources
            .iter()
            .find(|s| s.id == source_id)
            .and_then(|s| s.user_context.as_ref())
            .is_none_or(UserContext::can_sync_progress)
    }

    pub(crate) fn expire_server_session(&mut self, source_id: &str) {
        self.invalidate_source(source_id);
        self.clear_source_events(source_id);
        self.clear_admin_for_source(source_id, false);
        self.clear_source_shares(source_id);
        if let Some(client) = self.client_for(source_id) {
            client.revoke_media();
        }
        self.server_sessions.remove(source_id);
        self.save_server_credential(source_id, None);
        self.source_statuses.insert(
            source_id.to_owned(),
            SourceStatus::Error(crate::t!("toast.sign_in_reconnect").into()),
        );
    }

    /// Add or update a local folder source from a scanned result.
    pub fn install_local_source(
        &mut self,
        config: LocalSourceConfig,
        books: Vec<ScannedBook>,
        handle: Option<hobel::FolderHandle>,
    ) {
        let id = config.id.clone();
        if let Some(existing) = self.local_sources.iter_mut().find(|s| s.id == id) {
            *existing = config;
        } else {
            self.local_sources.push(config);
        }
        if let Some(folder) = handle {
            self.folder_handles.insert(id.clone(), folder);
        }
        self.apply_local_scan(&id, books);
        self.demo_mode = false;
        self.save_preferences();
    }

    pub(crate) fn apply_local_scan(&mut self, source_id: &str, scanned: Vec<ScannedBook>) {
        let count = scanned.len();
        self.install_local_index(source_id, scanned, SourceStatus::Ready { count });
    }

    /// Replaces a local source's catalog with the quick-indexed (or completed) books and sets status.
    pub(crate) fn install_local_index(
        &mut self,
        source_id: &str,
        scanned: Vec<ScannedBook>,
        status: SourceStatus,
    ) {
        self.leave_demo();
        self.scanned_books
            .retain(|_, book| book.source_id != source_id);
        let source_name = self
            .local_sources
            .iter()
            .find(|s| s.id == source_id)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "Local Folder".into());

        let mut books = Vec::with_capacity(scanned.len());
        let mut stamps_changed = false;
        for item in scanned {
            stamps_changed |= crate::playable::reconcile(&mut self.unplayable_files, &item);
            let progress = self.local_progress.get(&item.id);
            if let Some(visible) = crate::playable::project(&item, &self.unplayable_files) {
                books.push(book_from_scanned(&visible, &source_name, progress));
            }
            self.scanned_books.insert(item.id.clone(), item);
        }
        if stamps_changed {
            self.save_preferences();
        }
        self.source_books.insert(source_id.to_owned(), books);
        self.source_statuses.insert(source_id.to_owned(), status);
        self.rebuild_merged_catalog();
        self.flush_sessions();
    }

    /// Merges a batch of deeply probed local books into an already-indexed source without
    /// flickering the rest of the library.
    pub(crate) fn apply_local_enrichment(
        &mut self,
        source_id: &str,
        batch: Vec<ScannedBook>,
        completed: usize,
        total: usize,
    ) {
        let source_name = self
            .local_sources
            .iter()
            .find(|s| s.id == source_id)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "Local Folder".into());

        let mut newly_covered = Vec::new();
        let mut updates = Vec::with_capacity(batch.len());
        let mut stamps_changed = false;
        let mut hidden = false;
        for item in batch {
            stamps_changed |= crate::playable::reconcile(&mut self.unplayable_files, &item);
            let id = item.id.clone();
            let progress = self.local_progress.get(&id);
            let Some(visible) = crate::playable::project(&item, &self.unplayable_files) else {
                hidden = true;
                if let Some(list) = self.source_books.get_mut(source_id) {
                    list.retain(|book| book.id != id);
                }
                self.scanned_books.insert(id, item);
                continue;
            };
            let updated = book_from_scanned(&visible, &source_name, progress);
            if updated.has_cover && !self.has_loaded_cover(&id) {
                self.covers_missing.remove(&id);
                newly_covered.push(id.clone());
            }
            updates.push((id, item, updated));
        }
        let mut updated_ids: Vec<(String, Book)> = Vec::with_capacity(updates.len());
        if let Some(source_books) = self.source_books.get_mut(source_id) {
            for (id, item, updated) in updates {
                if let Some(slot) = source_books.iter_mut().find(|b| b.id == id) {
                    *slot = updated.clone();
                } else {
                    source_books.push(updated.clone());
                }
                if let Some(detail) = self.detail_cache.get_mut(&id) {
                    *detail = updated.clone();
                }
                updated_ids.push((id.clone(), updated));
                self.scanned_books.insert(id, item);
            }
        }
        let status = if completed >= total {
            SourceStatus::Ready { count: total }
        } else {
            SourceStatus::Enriching { completed, total }
        };
        self.source_statuses.insert(source_id.to_owned(), status);

        if stamps_changed {
            self.save_preferences();
        }
        if completed >= total || hidden {
            // Final pass: perform one clean sorted catalog rebuild and persist the DB.
            self.rebuild_merged_catalog_inner(false);
            if completed >= total {
                self.save_library_db();
            }
        } else {
            // Mid-scan: patch existing entries in-place so book positions never jump or flash
            // covers while the user is browsing during enrichment.
            let mut need_rebuild = false;
            {
                let books = Arc::make_mut(&mut self.books);
                for (id, updated) in updated_ids {
                    if let Some(&idx) = self.book_index.get(&id)
                        && let Some(slot) = books.get_mut(idx)
                    {
                        *slot = updated;
                    } else {
                        need_rebuild = true;
                    }
                }
            }
            if need_rebuild {
                self.rebuild_merged_catalog_inner(false);
            }
            if completed.is_multiple_of(32) {
                self.save_library_db();
            }
        }

        if !newly_covered.is_empty() && self.covers.len() < super::covers::MAX_COVERS {
            let room = super::covers::MAX_COVERS
                .saturating_sub(self.covers.len() + self.covers_inflight.len());
            if room > 0 {
                newly_covered.truncate(room.min(8));
                self.fetch_local_covers(newly_covered);
            }
        }
    }

    /// Active scan banner descriptor `(source_name, status)` if any local source is indexing/enriching.
    pub fn active_scan_banner(&self) -> Option<(String, SourceStatus)> {
        for local in &self.local_sources {
            if !local.enabled {
                continue;
            }
            if let Some(status) = self.source_statuses.get(&local.id)
                && matches!(
                    status,
                    SourceStatus::Listing { .. } | SourceStatus::Enriching { .. }
                )
            {
                return Some((local.name.clone(), status.clone()));
            }
        }
        None
    }

    pub(crate) fn apply_server_catalog(&mut self, source_id: &str, catalog: ServerCatalog) {
        let ServerCatalog {
            account,
            library,
            books: raw_books,
            podcasts,
        } = catalog;
        if !self.server_sources.iter().any(|s| {
            s.id == source_id
                && s.enabled
                && s.username == account.session.username
                && s.server == account.session.server
                && s.library_id.as_ref().is_none_or(|id| id == &library.id)
        }) {
            return;
        }
        self.leave_demo();
        if let Some(cfg) = self.server_sources.iter_mut().find(|s| s.id == source_id) {
            cfg.library_id = Some(library.id.clone());
            cfg.library_name = Some(library.name.clone());
            cfg.media_type = library.media_type.clone();
            cfg.username = account.session.username.clone();
            cfg.server = account.session.server.clone();
            cfg.auth_kind = account.auth_kind;
            cfg.user_context = Some(account.context.clone());
        }
        let source_name = self
            .server_sources
            .iter()
            .find(|s| s.id == source_id)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| library.name.clone());

        self.server_sessions
            .insert(source_id.to_owned(), account.session.clone());
        self.save_server_credential(source_id, Some(account.session.clone()));
        self.set_server_permissions(source_id, account.permissions.clone());
        self.retain_library_lists(source_id, &library.id);
        self.podcasts
            .capabilities
            .insert(source_id.to_owned(), account.capabilities);
        self.podcasts
            .folders
            .insert(source_id.to_owned(), library.folders);
        if library.media_type == "podcast" {
            self.podcasts.shows.insert(source_id.to_owned(), podcasts);
        } else {
            self.podcasts.shows.remove(source_id);
        }

        let mut books = Vec::with_capacity(raw_books.len());
        for raw in raw_books {
            let mut book = tag_server_book(raw, source_id, &source_name);
            if self.progress_sync_enabled() {
                account.apply_progress(&mut book);
                self.reconcile_catalog_progress(&book);
            }
            self.restore_position(&mut book);
            books.push(book);
        }
        let count = books.len();
        self.source_books.insert(source_id.to_owned(), books);
        self.source_statuses
            .insert(source_id.to_owned(), SourceStatus::Ready { count });
        self.storage.live_bookmarks.retain(|saved| {
            if saved.server != account.session.server || saved.username != account.session.username
            {
                return true;
            }
            let mut mark = saved.bookmark.clone();
            if !self.source_books[source_id]
                .iter()
                .any(|b| b.remote_id.as_ref() == Some(&mark.library_item_id))
            {
                return true;
            }
            mark.library_item_id = format!("{source_id}:{}", mark.library_item_id);
            if !self.bookmarks.iter().any(|m| {
                m.library_item_id == mark.library_item_id
                    && m.time == mark.time
                    && m.note == mark.note
            }) {
                self.bookmarks.push(mark);
            }
            false
        });
        self.demo_mode = false;
        self.rebuild_merged_catalog();
        self.reconcile_server_bookmarks(source_id, &account.bookmarks);
        self.refresh_remote_lists_for(source_id, None);
        self.save_preferences();
    }

    /// Rebuilds the unified, deduplicated catalog across all enabled local and server sources.
    pub fn rebuild_merged_catalog(&mut self) {
        self.rebuild_merged_catalog_inner(true);
    }

    fn rebuild_merged_catalog_inner(&mut self, queue_covers: bool) {
        let mut merged = Vec::new();
        let mut seen = std::collections::HashSet::new();
        self.server_copies.clear();

        for local in &self.local_sources {
            if !local.enabled {
                continue;
            }
            if let Some(books) = self.source_books.get(&local.id) {
                for book in books {
                    if seen.insert(book.id.clone()) {
                        let mut book = book.clone();
                        if let Some(progress) = self.local_progress.get(&book.id) {
                            book.position = if book.duration > 0.0 {
                                progress.position.clamp(0.0, book.duration)
                            } else {
                                progress.position.max(0.0)
                            };
                            book.finished = progress.finished
                                || crate::model::reached_end(book.position, book.duration);
                            book.last_listened_at = progress.updated_at;
                        }
                        merged.push(book);
                    }
                }
            }
        }

        let mut local_by_key: HashMap<String, Vec<usize>> = HashMap::new();
        for (idx, book) in merged.iter().enumerate() {
            local_by_key
                .entry(merge_key(&book.title))
                .or_default()
                .push(idx);
        }
        for srv in &self.server_sources {
            if !srv.enabled {
                continue;
            }
            if let Some(books) = self.source_books.get(&srv.id) {
                for book in books {
                    if !seen.insert(book.id.clone()) {
                        continue;
                    }
                    let twin = local_by_key
                        .get(&merge_key(&book.title))
                        .and_then(|candidates| {
                            candidates.iter().copied().find(|&idx| {
                                !self.server_copies.contains_key(&merged[idx].id)
                                    && same_book(&merged[idx], book)
                            })
                        });
                    match twin {
                        Some(idx) => {
                            let local = &mut merged[idx];
                            local.finished |= book.finished;
                            local.last_listened_at =
                                local.last_listened_at.max(book.last_listened_at);
                            if !local.finished && local.position <= 0.0 {
                                local.position = book.position.min(local.duration);
                            }
                            self.server_copies.insert(local.id.clone(), book.clone());
                        }
                        None => merged.push(book.clone()),
                    }
                }
            }
        }

        merged.sort_by(|a, b| {
            b.added_at
                .cmp(&a.added_at)
                .then_with(|| a.title.cmp(&b.title))
        });

        self.books = Arc::new(merged);
        self.rebuild_book_index();

        if let Some(filter_id) = &self.source_filter {
            let still_enabled = self
                .enabled_sources()
                .iter()
                .any(|src| &src.id == filter_id);
            if !still_enabled {
                self.source_filter = None;
            }
        }

        self.detail_cache.retain(|id, detail| {
            if let Some(book) = self.books.iter().find(|book| book.id == *id) {
                detail.position = book.position;
                detail.finished = book.finished;
                true
            } else {
                false
            }
        });

        if queue_covers {
            self.queue_cover_loads();
        }
        #[cfg(target_os = "android")]
        self.sync_android_auto();
    }

    pub fn scan_local_source(&mut self, source_id: &str, tx: &mut Tx) {
        self.scan_local_source_mode(source_id, false, tx);
    }

    /// Runs an incremental background scan that keeps the hydrated DB visible without showing a
    /// noisy "Scanning..." banner unless new or modified books actually need probing.
    pub fn scan_local_source_quiet(&mut self, source_id: &str, tx: &mut Tx) {
        self.scan_local_source_mode(source_id, true, tx);
    }

    fn scan_local_source_mode(&mut self, source_id: &str, quiet: bool, tx: &mut Tx) {
        let Some(config) = self
            .local_sources
            .iter()
            .find(|s| s.id == source_id)
            .cloned()
        else {
            return;
        };
        if !config.enabled {
            self.source_statuses
                .insert(source_id.to_owned(), SourceStatus::Idle);
            self.rebuild_merged_catalog();
            return;
        }
        let existing_for_source: std::collections::HashMap<String, ScannedBook> = self
            .scanned_books
            .iter()
            .filter(|(_, b)| b.source_id == source_id)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let has_hydrated = !existing_for_source.is_empty();
        let Some(handle) = self.handle.clone() else {
            match crate::local::scan_directory(&config) {
                Ok(scanned) => {
                    self.apply_local_scan(source_id, scanned);
                    self.save_library_db();
                }
                Err(err) => {
                    self.source_statuses
                        .insert(source_id.to_owned(), SourceStatus::Error(err));
                }
            }
            return;
        };
        let folder_handle = self.folder_handles.get(source_id).cloned().or_else(|| {
            if config.path.starts_with("content://") {
                let reopened = hobel::FolderHandle::from_uri(&config.path)?;
                self.folder_handles
                    .insert(source_id.to_owned(), reopened.clone());
                Some(reopened)
            } else {
                None
            }
        });
        let sid = source_id.to_owned();
        let attempt = self.begin_source_request(source_id);
        if !(quiet && has_hydrated) {
            self.source_statuses.insert(
                sid.clone(),
                SourceStatus::Listing {
                    folders: 0,
                    files: 0,
                },
            );
        }
        if !background("scan-local", async move {
            let sid_cb = sid.clone();
            let handle_cb = handle.clone();
            let mut on_progress = move |progress: ScanProgress| {
                let sid_inner = sid_cb.clone();
                handle_cb.update_if(move |state, _| {
                    if state.source_requests.get(&sid_inner) != Some(&attempt) {
                        return false;
                    }
                    match progress {
                        ScanProgress::Listing { folders, files } => {
                            if quiet && has_hydrated {
                                return false;
                            }
                            state
                                .source_statuses
                                .insert(sid_inner, SourceStatus::Listing { folders, files });
                        }
                        ScanProgress::Indexed { books } => {
                            let total = books.len();
                            let completed = books.iter().filter(|b| b.metadata_complete).count();
                            let status = if completed >= total {
                                SourceStatus::Ready { count: total }
                            } else {
                                SourceStatus::Enriching { completed, total }
                            };
                            // Check if anything actually changed vs. hydrated DB before rebuilding.
                            let unchanged = has_hydrated
                                && state
                                    .source_books
                                    .get(&sid_inner)
                                    .is_some_and(|cur| cur.len() == books.len())
                                && books.iter().all(|b| {
                                    b.metadata_complete
                                        && state.scanned_books.get(&b.id).is_some_and(|old| {
                                            old.metadata_complete
                                                && old.fingerprint == b.fingerprint
                                                && old.fingerprint != 0
                                        })
                                });
                            if unchanged {
                                // Still refresh live FileHandles in scanned_books without
                                // touching UI catalog or covers.
                                for item in books {
                                    state.scanned_books.insert(item.id.clone(), item);
                                }
                                state.source_statuses.insert(sid_inner, status);
                                return false;
                            }
                            state.install_local_index(&sid_inner, books, status);
                            if completed >= total {
                                state.save_library_db();
                            }
                        }
                        ScanProgress::Enriched {
                            completed,
                            total,
                            batch,
                        } => {
                            state.apply_local_enrichment(&sid_inner, batch, completed, total);
                        }
                    }
                    true
                });
            };
            let result = match folder_handle {
                Some(folder) => crate::local::scan_folder_incremental(
                    &sid,
                    &folder,
                    config.grouping,
                    &existing_for_source,
                    &mut on_progress,
                ),
                None => crate::local::scan_directory_incremental(
                    &config,
                    &existing_for_source,
                    &mut on_progress,
                ),
            };
            handle.update_if(move |state, tx| {
                if !state.finish_source_request(&sid, attempt) {
                    return false;
                }
                match result {
                    Ok(books) => {
                        state
                            .source_statuses
                            .insert(sid.clone(), SourceStatus::Ready { count: books.len() });
                        state.save_library_db();
                    }
                    Err(err) => {
                        state
                            .source_statuses
                            .insert(sid.clone(), SourceStatus::Error(err.clone()));
                        state.toast(
                            crate::tf!("toast.could_not_scan", "name" => config.name, "err" => err),
                            tx,
                        );
                    }
                }
                true
            });
        }) {
            self.finish_source_request(source_id, attempt);
            self.source_statuses.insert(
                source_id.to_owned(),
                SourceStatus::Error(crate::t!("toast.scan_start_error").into()),
            );
            self.toast(crate::t!("toast.scan_start_error"), tx);
        }
    }

    pub fn refresh_server_source(&mut self, source_id: &str, tx: &mut Tx) {
        let Some(cfg) = self
            .server_sources
            .iter()
            .find(|s| s.id == source_id)
            .cloned()
        else {
            return;
        };
        if !cfg.enabled {
            self.source_statuses
                .insert(source_id.to_owned(), SourceStatus::Idle);
            self.rebuild_merged_catalog();
            return;
        }
        let Some(session) = self.server_sessions.get(source_id).cloned() else {
            self.source_statuses.insert(
                source_id.to_owned(),
                SourceStatus::Error(crate::t!("toast.sign_in_reconnect").into()),
            );
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let sid = source_id.to_owned();
        let attempt = self.begin_source_request(source_id);
        self.source_statuses
            .insert(sid.clone(), SourceStatus::Loading);
        let auth_kind = cfg.auth_kind;
        if !background("refresh-server", async move {
            let result = fetch_server_catalog(session, cfg.library_id.clone(), auth_kind).await;
            handle.update_if(move |state, tx| {
                if !state.finish_source_request(&sid, attempt) {
                    return false;
                }
                match result {
                    Ok(catalog) => {
                        state.apply_server_catalog(&sid, catalog);
                        state.update_book_position();
                        state.on_server_catalog_refreshed(&sid, tx);
                    }
                    Err(err) => {
                        if err == crate::api::status_error(401) {
                            state.expire_server_session(&sid);
                            state.toast(format!("{}: {err}", cfg.name), tx);
                        } else {
                            let msg = err.to_string();
                            state
                                .source_statuses
                                .insert(sid.clone(), SourceStatus::Error(msg.clone()));
                            state.toast(format!("{}: {msg}", cfg.name), tx);
                        }
                    }
                }
                true
            });
        }) {
            self.finish_source_request(source_id, attempt);
            self.source_statuses.insert(
                source_id.to_owned(),
                SourceStatus::Error(crate::t!("toast.sync_start_error").into()),
            );
            self.toast(crate::t!("toast.sync_start_error"), tx);
        }
    }

    pub fn refresh_all_sources(&mut self, tx: &mut Tx) {
        if self.demo_mode && !self.has_configured_sources() {
            self.refresh.complete();
            self.toast(crate::t!("toast.demo_up_to_date"), tx);
            return;
        }
        let local_ids: Vec<String> = self
            .local_sources
            .iter()
            .filter(|s| s.enabled)
            .map(|s| s.id.clone())
            .collect();
        let server_ids: Vec<String> = self
            .server_sources
            .iter()
            .filter(|s| s.enabled)
            .map(|s| s.id.clone())
            .collect();
        for id in local_ids {
            self.scan_local_source(&id, tx);
        }
        for id in server_ids {
            self.refresh_server_source(&id, tx);
        }
        if self.source_requests.is_empty() {
            self.refresh.complete();
        }
        self.toast(crate::t!("toast.refreshing_sources"), tx);
    }

    pub fn toggle_source_enabled(&mut self, source_id: &str, tx: &mut Tx) {
        self.invalidate_source(source_id);
        if let Some(local) = self.local_sources.iter_mut().find(|s| s.id == source_id) {
            local.enabled = !local.enabled;
            let enabled = local.enabled;
            let name = local.name.clone();
            self.save_preferences();
            if enabled {
                self.scan_local_source(source_id, tx);
                self.toast(crate::tf!("toast.enabled_source", "name" => name), tx);
            } else {
                self.rebuild_merged_catalog();
                self.toast(crate::tf!("toast.paused_source", "name" => name), tx);
            }
            return;
        }
        if let Some(srv) = self.server_sources.iter_mut().find(|s| s.id == source_id) {
            srv.enabled = !srv.enabled;
            let enabled = srv.enabled;
            let name = srv.name.clone();
            self.save_preferences();
            if enabled {
                self.refresh_server_source(source_id, tx);
                self.toast(crate::tf!("toast.enabled_source", "name" => name), tx);
            } else {
                self.rebuild_merged_catalog();
                self.toast(crate::tf!("toast.paused_source", "name" => name), tx);
            }
        }
    }

    pub fn remove_source(&mut self, source_id: &str, tx: &mut Tx) {
        self.invalidate_source(source_id);
        let mut removed_name = None;
        if let Some(pos) = self.local_sources.iter().position(|s| s.id == source_id) {
            removed_name = Some(self.local_sources.remove(pos).name);
            self.folder_handles.remove(source_id);
            self.scanned_books.retain(|_, b| b.source_id != source_id);
        } else if let Some(pos) = self.server_sources.iter().position(|s| s.id == source_id) {
            if let Some(session) = self.server_sessions.remove(source_id)
                && let Ok(client) = Client::authorized(&session)
            {
                client.revoke_media();
            }
            removed_name = Some(self.server_sources.remove(pos).name);
            self.forget_positions(source_id);
            self.forget_sessions(source_id);
            self.clear_source_events(source_id);
            self.clear_admin_for_source(source_id, true);
            self.forget_bookmarks(source_id);
        }
        let Some(name) = removed_name else { return };
        self.cancel_source_downloads(source_id, true);
        let prefix = format!("{source_id}:");
        let owned = |id: &str| {
            id.starts_with(&prefix)
                || self
                    .source_books
                    .get(source_id)
                    .is_some_and(|books| books.iter().any(|b| b.id == id))
        };
        self.bookmarks.retain(|m| !owned(&m.library_item_id));
        self.bookmark_sync
            .saved
            .records
            .retain(|clip_id, _| self.bookmarks.iter().any(|m| &m.id == clip_id));
        self.queue.retain(|id| !owned(id));
        self.favorites.retain(|id| !owned(id));
        self.local_progress.retain(|id, _| !owned(id));
        for list in &mut self.custom_lists {
            list.book_ids.retain(|id| !owned(id));
        }
        self.remove_source_remote_lists(source_id);
        self.credential_errors.remove(source_id);
        self.shortcuts_dirty = true;
        self.source_books.remove(source_id);
        self.remove_source_podcasts(source_id);
        self.source_statuses.remove(source_id);
        self.clear_source_shares(source_id);
        self.save_preferences();
        self.save_library_db();
        self.rebuild_merged_catalog();
        if !self.has_configured_sources() && !self.demo_mode {
            self.open_onboarding_welcome();
        }
        self.toast(crate::tf!("toast.removed_source", "name" => name), tx);
    }

    pub fn record_local_progress(&mut self, id: &str, position: f64, finished: bool) {
        let now_ms = crate::model::now_ms();
        self.local_progress.insert(
            id.to_owned(),
            LocalProgress {
                position,
                finished,
                updated_at: now_ms,
            },
        );
        self.save_preferences();
    }

    pub fn add_server_source_from_catalog(
        &mut self,
        name: String,
        account: Account,
        library: Library,
        books: Vec<Book>,
    ) -> String {
        self.add_server_source_from_fetched(
            name,
            ServerCatalog {
                account,
                library,
                books,
                podcasts: Vec::new(),
            },
        )
    }

    pub(crate) fn add_server_source_from_fetched(
        &mut self,
        name: String,
        catalog: ServerCatalog,
    ) -> String {
        let id = next_source_id("srv", self.server_sources.iter().map(|s| s.id.clone()));
        let cfg = ServerSourceConfig {
            id: id.clone(),
            name,
            server: catalog.account.session.server.clone(),
            username: catalog.account.session.username.clone(),
            library_id: Some(catalog.library.id.clone()),
            library_name: Some(catalog.library.name.clone()),
            media_type: catalog.library.media_type.clone(),
            enabled: true,
            auth_kind: catalog.account.auth_kind,
            user_context: Some(catalog.account.context.clone()),
        };
        self.server_sources.push(cfg);
        self.apply_server_catalog(&id, catalog);
        id
    }
}

pub(crate) struct ServerCatalog {
    pub account: Account,
    pub library: Library,
    pub books: Vec<Book>,
    pub podcasts: Vec<PodcastShow>,
}

pub(crate) fn library_supported(media_type: &str) -> bool {
    matches!(media_type, "book" | "podcast")
}

/// Signs in and lists the libraries the account can use.
pub(crate) async fn login_and_list_libraries(
    server: String,
    username: Option<String>,
    password: String,
) -> Result<(Account, Vec<Library>), Error> {
    let client = Client::new(&server)?;
    let account = match username {
        Some(username) => client.login(&username, &password).await?,
        None => client.login_with_key(password).await?,
    };
    let libraries = book_libraries(&Client::authorized(&account.session)?).await?;
    Ok((account, libraries))
}

pub(crate) async fn list_libraries_for_account(
    account: Account,
) -> Result<(Account, Vec<Library>), Error> {
    let libraries = book_libraries(&Client::authorized(&account.session)?).await?;
    Ok((account, libraries))
}

pub(crate) async fn list_libraries(session: AuthSession) -> Result<Vec<Library>, Error> {
    book_libraries(&Client::authorized(&session)?).await
}

pub(crate) async fn fetch_library_content(
    session: &AuthSession,
    library: &Library,
) -> Result<(Vec<Book>, Vec<PodcastShow>), Error> {
    let client = Client::authorized(session)?;
    if library.media_type == "podcast" {
        let (shows, books) = client.fetch_podcast_catalog(&library.id).await?;
        Ok((books, shows))
    } else {
        Ok((client.fetch_library_items(&library.id).await?, Vec::new()))
    }
}

/// Loads the catalog of the library a source remembers. A library the server no longer offers
/// is an error the user resolves by choosing another one, never replaced silently.
pub(crate) async fn fetch_server_catalog(
    session: AuthSession,
    library_id: Option<String>,
    auth_kind: ServerAuthKind,
) -> Result<ServerCatalog, Error> {
    let mut client = Client::authorized(&session)?;
    let mut account = match client.authorize_with_kind(auth_kind).await {
        Ok(account) => account,
        Err(err) if err == crate::api::status_error(401) => {
            if let Some(refresh) = session.refresh_token.as_deref() {
                let refreshed = client.refresh_session(refresh, auth_kind).await?;
                client = Client::authorized(&refreshed.session)?;
                refreshed
            } else {
                return Err(err);
            }
        }
        Err(err) => return Err(err),
    };
    if !account
        .session
        .username
        .eq_ignore_ascii_case(&session.username)
    {
        return Err(Error::Http(401));
    }
    if account.session.refresh_token.is_none() && auth_kind != ServerAuthKind::ApiKey {
        account.session.refresh_token = session.refresh_token;
    }
    let mut libraries = book_libraries(&client).await?;
    libraries.retain(|l| library_supported(&l.media_type));
    let library = match library_id {
        Some(wanted) => libraries
            .iter()
            .position(|library| library.id == wanted)
            .map(|index| libraries.swap_remove(index))
            .ok_or_else(|| Error::from(crate::t!("settings.library_missing").to_owned()))?,
        None if libraries.len() == 1 => libraries.remove(0),
        None => {
            return Err(Error::from(crate::t!("settings.library_choose").to_owned()));
        }
    };
    let (books, podcasts) = fetch_library_content(&account.session, &library).await?;
    Ok(ServerCatalog {
        account,
        library,
        books,
        podcasts,
    })
}

async fn book_libraries(client: &Client) -> Result<Vec<Library>, Error> {
    let libraries = client.fetch_libraries().await?;
    if !libraries.iter().any(|l| library_supported(&l.media_type)) {
        return Err(crate::api::no_libraries());
    }
    Ok(libraries)
}

#[cfg(test)]
mod merge_tests {
    use crate::local::{GroupingMode, LocalSourceConfig};
    use crate::model::{Book, demo_books};
    use crate::sources::{LocalProgress, ServerAuthKind, ServerSourceConfig, SourceKind};
    use crate::state::State;

    fn book(id: &str, source: &str, kind: SourceKind, title: &str, duration: f64) -> Book {
        let mut book = demo_books().remove(0);
        book.id = id.into();
        book.source_id = source.into();
        book.source_kind = kind;
        book.title = title.into();
        book.author = "Marc-Uwe Kling".into();
        book.language = String::new();
        book.duration = duration;
        book.position = 0.0;
        book.finished = false;
        book
    }

    fn library() -> State {
        let mut state = State::default();
        state.local_sources.push(LocalSourceConfig {
            id: "local-1".into(),
            name: "Kids".into(),
            path: "/sdcard/Audiobooks".into(),
            grouping: GroupingMode::Auto,
            enabled: true,
        });
        state.server_sources.push(ServerSourceConfig {
            id: "srv-1".into(),
            name: "ABS".into(),
            server: "http://abs".into(),
            username: "kid".into(),
            library_id: None,
            media_type: "book".into(),
            library_name: None,
            enabled: true,
            auth_kind: ServerAuthKind::Password,
            user_context: None,
        });
        state.source_books.insert(
            "local-1".into(),
            vec![book(
                "local-a",
                "local-1",
                SourceKind::Local,
                "Das Klugscheißerchen",
                1741.93,
            )],
        );
        let mut heard = book(
            "srv-1:a",
            "srv-1",
            SourceKind::Server,
            "Das Klugscheisserchen",
            1741.93,
        );
        heard.finished = true;
        heard.position = 1741.93;
        state.source_books.insert(
            "srv-1".into(),
            vec![
                heard,
                book(
                    "srv-1:b",
                    "srv-1",
                    SourceKind::Server,
                    "Das Klugscheißerchen",
                    1200.0,
                ),
            ],
        );
        state
    }

    #[test]
    fn a_book_in_both_sources_shows_once_as_the_local_copy_with_merged_progress() {
        let mut state = library();
        state.rebuild_merged_catalog();
        let ids: Vec<&str> = state.books.iter().map(|b| b.id.as_str()).collect();
        assert_eq!(ids.len(), 2, "{ids:?}");
        assert!(
            ids.contains(&"local-a") && ids.contains(&"srv-1:b"),
            "{ids:?}"
        );
        let local = state.book("local-a").unwrap();
        assert!(local.finished, "finished on the server counts locally");
        assert_eq!(state.server_copies["local-a"].id, "srv-1:a");
        assert_eq!(state.book("srv-1:a").unwrap().id, "local-a");
        assert_eq!(
            state.books_by_ids(&["srv-1:a".into()]),
            state.books_by_ids(&["local-a".into()])
        );

        state.source_filter = Some("srv-1".into());
        let shown: Vec<&str> = state
            .filtered_sorted_books()
            .into_iter()
            .map(|i| state.books[i].id.as_str())
            .collect();
        assert!(
            shown.contains(&"local-a"),
            "the server filter still lists the merged book"
        );

        state.source_filter = None;
        let mut app = hobel::test::TestApp::phone(state, crate::spec().view);
        app.runtime_mut()
            .update(|s, tx| s.mark_finished(vec!["local-a".into()], false, tx));
        app.runtime_mut().update(|s, _| s.rebuild_merged_catalog());
        let state = app.state();
        assert!(
            !state.book("local-a").unwrap().finished,
            "unmarking also clears the server copy"
        );
        assert!(!state.server_copies["local-a"].finished);
    }

    #[test]
    fn progress_saved_in_the_closing_credits_counts_as_finished() {
        let mut state = library();
        state.source_books.remove("srv-1");
        state.local_progress.insert(
            "local-a".into(),
            LocalProgress {
                position: 1741.93 - 60.0,
                finished: false,
                updated_at: 0,
            },
        );
        state.rebuild_merged_catalog();
        assert!(state.book("local-a").unwrap().finished);
    }
}
