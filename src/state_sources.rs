use std::collections::HashMap;
use std::sync::Arc;

use hobel::Tx;
use hobel_kit::{PullToRefreshEvent, PullToRefreshPhase};

use super::State;
use super::storage::background;
use crate::api::PodcastShow;
use crate::api::{Account, Client, Error};
use crate::local::{LocalSourceConfig, ScanProgress, ScannedBook};
use crate::model::{AuthSession, Book, Library, UserContext, merge_key, same_book};
use crate::sources::{
    LibrarySource, ServerAuthKind, ServerSourceConfig, SourceStatus, book_from_scanned,
    build_source_list, next_source_id, tag_server_book,
};

use crate::sources::SourceKind;
/// High-level catalog availability issue across enabled library sources.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalogIssue {
    /// Configured sources exist, but all of them are currently paused.
    AllPaused,
    /// At least one enabled source is actively loading or scanning.
    Loading { names: Vec<String> },
    /// Device is offline while enabled server sources exist.
    Offline {
        available: usize,
        total: Option<usize>,
        local: usize,
        downloaded: usize,
        servers: Vec<String>,
    },
    /// At least one enabled server source has no active sign-in session.
    NeedsSignIn {
        source_id: Option<String>,
        names: Vec<String>,
    },
    /// At least one enabled source failed its last refresh or scan.
    Error { names: Vec<String>, detail: String },
}

/// Summary of the current merged catalog and offline availability.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogStatus {
    pub loaded_count: usize,
    pub offline_available: usize,
    pub expected_online: Option<usize>,
    pub issue: Option<CatalogIssue>,
}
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
        self.teardown_receiver_for_source(id, 0.0);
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

    /// Whether `book` can be played without a network connection.
    pub fn is_playable_offline(&self, book: &Book) -> bool {
        match book.source_kind {
            SourceKind::Local | SourceKind::Demo => true,
            SourceKind::Server => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    self.downloads.store.is_complete(&book.id)
                }
                #[cfg(target_arch = "wasm32")]
                {
                    self.download_status(&book.id)
                        == super::download_manager::DownloadStatus::Downloaded
                }
            }
        }
    }

    /// Summarizes catalog counts, offline availability, and any active loading/auth/error issue.
    pub fn catalog_status(&self) -> CatalogStatus {
        let loaded_count = self.books.len();
        if !self.has_configured_sources() {
            return CatalogStatus {
                loaded_count,
                offline_available: loaded_count,
                expected_online: None,
                issue: None,
            };
        }

        let mut local_count = 0usize;
        let mut downloaded_count = 0usize;
        for book in &*self.books {
            match book.source_kind {
                SourceKind::Local | SourceKind::Demo => local_count += 1,
                SourceKind::Server if self.is_playable_offline(book) => downloaded_count += 1,
                SourceKind::Server => {}
            }
        }
        let offline_available = local_count + downloaded_count;
        let offline = !self.network_status.online();

        let sum_server: usize = self
            .server_sources
            .iter()
            .filter(|s| s.enabled)
            .filter_map(|s| self.server_catalog_counts.get(&s.id))
            .sum();
        let expected_online = self
            .last_online_catalog_count
            .filter(|&c| c > loaded_count || (offline && offline_available < loaded_count))
            .or_else(|| (sum_server > loaded_count).then_some(sum_server))
            .or_else(|| (offline && offline_available < loaded_count).then_some(loaded_count));

        let enabled = self.enabled_sources();
        if enabled.is_empty() {
            return CatalogStatus {
                loaded_count,
                offline_available,
                expected_online,
                issue: Some(CatalogIssue::AllPaused),
            };
        }

        let loading_names: Vec<String> = enabled
            .iter()
            .filter(|src| {
                let active =
                    src.status.is_active_scan() || self.source_requests.contains_key(&src.id);
                if self.books.is_empty() {
                    active
                } else {
                    (src.kind == SourceKind::Server && active)
                        || (src.kind == SourceKind::Local && src.status == SourceStatus::Loading)
                }
            })
            .map(|src| src.name.clone())
            .collect();
        if !loading_names.is_empty() {
            return CatalogStatus {
                loaded_count,
                offline_available,
                expected_online,
                issue: Some(CatalogIssue::Loading {
                    names: loading_names,
                }),
            };
        }

        let server_names: Vec<String> = enabled
            .iter()
            .filter(|src| src.kind == SourceKind::Server)
            .map(|src| src.name.clone())
            .collect();
        if offline && !server_names.is_empty() {
            return CatalogStatus {
                loaded_count,
                offline_available,
                expected_online,
                issue: Some(CatalogIssue::Offline {
                    available: offline_available,
                    total: expected_online,
                    local: local_count,
                    downloaded: downloaded_count,
                    servers: server_names,
                }),
            };
        }

        let mut auth_ids = Vec::new();
        let mut auth_names = Vec::new();
        for src in &enabled {
            if src.kind == SourceKind::Server && !self.server_sessions.contains_key(&src.id) {
                auth_ids.push(src.id.clone());
                auth_names.push(src.name.clone());
            }
        }
        if !auth_names.is_empty() {
            let source_id = (auth_ids.len() == 1).then(|| auth_ids.remove(0));
            return CatalogStatus {
                loaded_count,
                offline_available,
                expected_online,
                issue: Some(CatalogIssue::NeedsSignIn {
                    source_id,
                    names: auth_names,
                }),
            };
        }

        let mut err_names = Vec::new();
        let mut first_err = None;
        for src in &enabled {
            if let SourceStatus::Error(msg) = &src.status {
                err_names.push(src.name.clone());
                if first_err.is_none() {
                    first_err = Some(msg.clone());
                }
            }
        }
        if let Some(detail) = first_err {
            return CatalogStatus {
                loaded_count,
                offline_available,
                expected_online,
                issue: Some(CatalogIssue::Error {
                    names: err_names,
                    detail,
                }),
            };
        }

        CatalogStatus {
            loaded_count,
            offline_available,
            expected_online,
            issue: None,
        }
    }

    /// Number of in-flight source refresh/scan requests.
    pub fn active_refresh_count(&self) -> usize {
        self.source_requests.len()
    }

    pub(crate) fn ensure_refresh_indicator(&mut self) {
        if self.refresh.phase() != PullToRefreshPhase::Refreshing {
            self.refresh.step(PullToRefreshEvent::Refresh);
        }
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
        let _ = self.install_local_index_with_report(source_id, scanned, status);
    }

    pub(super) fn install_local_index_with_report(
        &mut self,
        source_id: &str,
        scanned: Vec<ScannedBook>,
        status: SourceStatus,
    ) -> LocalScanReport {
        self.leave_demo();
        let mut previous: HashMap<String, CoverSig> = HashMap::new();
        let mut seed_timelines = Vec::new();
        for book in self.scanned_books.values() {
            if book.source_id != source_id {
                continue;
            }
            previous.insert(book.id.clone(), CoverSig::from_scanned(book));
            if !self.local_timelines.contains_key(&book.id)
                && let Some(visible) = crate::playable::project(book, &self.unplayable_files)
            {
                let spans = crate::playable::timeline_spans(&visible.tracks);
                if crate::playable::timeline_usable(&spans) {
                    seed_timelines.push((book.id.clone(), spans));
                }
            }
        }
        for (id, spans) in seed_timelines {
            self.local_timelines.insert(id, spans);
        }
        self.scanned_books
            .retain(|_, book| book.source_id != source_id);
        let source_name = self
            .local_sources
            .iter()
            .find(|s| s.id == source_id)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "Local Folder".into());

        let mut books = Vec::with_capacity(scanned.len());
        let mut prefs_changed = false;
        let mut report = LocalScanReport::default();
        for item in scanned {
            let id = item.id.clone();
            let had_unplayable = item.tracks.iter().any(|t| t.playable == Some(false));
            prefs_changed |= crate::playable::reconcile(&mut self.unplayable_files, &item);
            self.sync_local_cover_state(previous.get(&id), &item);
            if let Some(visible) = crate::playable::project(&item, &self.unplayable_files) {
                let summary =
                    self.reconcile_local_timeline(&id, &item.tracks, Some(&visible.tracks), true);
                prefs_changed |= summary.changed_prefs;
                report.record(&item.title, had_unplayable, false, summary);
                let progress = self.local_progress.get(&id);
                books.push(book_from_scanned(&visible, &source_name, progress));
            } else {
                report.all_unplayable = true;
            }
            self.scanned_books.insert(id, item);
        }
        if prefs_changed {
            self.save_preferences();
        }
        self.source_books.insert(source_id.to_owned(), books);
        self.source_statuses.insert(source_id.to_owned(), status);
        self.rebuild_merged_catalog();
        self.flush_sessions();
        report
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
        let _ = self.apply_local_enrichment_with_report(source_id, batch, completed, total);
    }

    pub(super) fn apply_local_enrichment_with_report(
        &mut self,
        source_id: &str,
        batch: Vec<ScannedBook>,
        completed: usize,
        total: usize,
    ) -> LocalScanReport {
        let source_name = self
            .local_sources
            .iter()
            .find(|s| s.id == source_id)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "Local Folder".into());

        let mut stale_covers = Vec::new();
        let mut newly_covered = Vec::new();
        let mut updates = Vec::with_capacity(batch.len());
        let mut prefs_changed = false;
        let mut hidden = false;
        let mut report = LocalScanReport::default();
        for item in batch {
            let id = item.id.clone();
            let old_sig = self.scanned_books.get(&id).map(CoverSig::from_scanned);
            if !self.local_timelines.contains_key(&id)
                && let Some(old_book) = self.scanned_books.get(&id)
                && let Some(old_vis) = crate::playable::project(old_book, &self.unplayable_files)
            {
                let spans = crate::playable::timeline_spans(&old_vis.tracks);
                if crate::playable::timeline_usable(&spans) {
                    self.local_timelines.insert(id.clone(), spans);
                    prefs_changed = true;
                }
            }
            let had_unplayable = item.tracks.iter().any(|t| t.playable == Some(false));
            prefs_changed |= crate::playable::reconcile(&mut self.unplayable_files, &item);
            self.sync_local_cover_state(old_sig.as_ref(), &item);
            let Some(visible) = crate::playable::project(&item, &self.unplayable_files) else {
                hidden = true;
                report.all_unplayable = true;
                if let Some(list) = self.source_books.get_mut(source_id) {
                    list.retain(|book| book.id != id);
                }
                self.scanned_books.insert(id, item);
                continue;
            };
            let summary =
                self.reconcile_local_timeline(&id, &item.tracks, Some(&visible.tracks), true);
            prefs_changed |= summary.changed_prefs;
            report.record(&item.title, had_unplayable, false, summary);
            let progress = self.local_progress.get(&id);
            let updated = book_from_scanned(&visible, &source_name, progress);
            if updated.has_cover {
                if self.covers_stale.contains(&id) {
                    self.covers_missing.remove(&id);
                    stale_covers.push(id.clone());
                } else if !self.has_loaded_cover(&id) {
                    self.covers_missing.remove(&id);
                    newly_covered.push(id.clone());
                }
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

        if prefs_changed {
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

        if !stale_covers.is_empty() || !newly_covered.is_empty() {
            let mut to_fetch = stale_covers;
            to_fetch.truncate(8);
            let room = super::covers::MAX_COVERS
                .saturating_sub(self.covers.len() + self.covers_inflight.len());
            let fresh_cap = room.min(8usize.saturating_sub(to_fetch.len()));
            if fresh_cap > 0 {
                newly_covered.truncate(fresh_cap);
                to_fetch.extend(newly_covered);
            }
            if !to_fetch.is_empty() {
                self.fetch_local_covers(to_fetch);
            }
        }
        self.update_last_online_catalog_count();
        report
    }

    pub(crate) fn update_last_online_catalog_count(&mut self) {
        if self.demo_mode || !self.has_configured_sources() || !self.network_status.online() {
            return;
        }
        let enabled = self.enabled_sources();
        if enabled.is_empty() {
            return;
        }
        let all_ready = enabled.iter().all(|src| {
            matches!(src.status, SourceStatus::Ready { .. })
                && !self.source_requests.contains_key(&src.id)
                && !self.stale_server_sources.contains(&src.id)
        });
        if all_ready {
            self.last_online_catalog_count = Some(self.books.len());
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
        for book in &books {
            if book.has_cover {
                self.cover_epoch += 1;
                self.cover_epochs.insert(book.id.clone(), self.cover_epoch);
                self.covers_missing.remove(&book.id);
                self.covers_retry_after.remove(&book.id);
                self.covers_stale.insert(book.id.clone());
            } else {
                self.remove_cover(&book.id);
            }
            if book.duration > 0.0 {
                for mark in &mut self.bookmarks {
                    if mark.library_item_id == book.id && mark.time > book.duration {
                        annotate_shortened_server_mark(mark, mark.time);
                        mark.time = book.duration;
                    }
                }
                if self.player.book().is_some_and(|active| {
                    active.id == book.id && self.player.position() > book.duration
                }) {
                    self.player.seek(book.duration);
                }
            }
        }
        let count = books.len();
        self.source_books.insert(source_id.to_owned(), books);
        self.stale_server_sources.remove(source_id);
        self.server_catalog_counts
            .insert(source_id.to_owned(), count);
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
        self.clear_missing_server_covers(Some(source_id));
        self.rebuild_merged_catalog();
        self.sync_active_player_metadata(Some(source_id));
        self.attach_active_artwork();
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
                            book.finished = if book.ebook_only {
                                progress.finished
                            } else {
                                progress.finished
                                    || crate::model::reached_end(book.position, book.duration)
                            };
                            book.last_listened_at = progress.updated_at;
                            book.ebook_location.clone_from(&progress.ebook_location);
                            book.ebook_progress = progress.ebook_progress.clamp(0.0, 1.0);
                            book.last_read_at = progress.last_read_at;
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
                            if local.ebook_file.is_none() && book.ebook_file.is_some() {
                                local.ebook_format.clone_from(&book.ebook_format);
                                local.ebook_file.clone_from(&book.ebook_file);
                            }
                            if book.last_read_at > local.last_read_at
                                || (local.ebook_location.is_none()
                                    && local.ebook_progress <= 0.0
                                    && (book.ebook_location.is_some() || book.ebook_progress > 0.0))
                            {
                                local.ebook_location.clone_from(&book.ebook_location);
                                local.ebook_progress = book.ebook_progress;
                                local.last_read_at = book.last_read_at;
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
                detail.ebook_location.clone_from(&book.ebook_location);
                detail.ebook_progress = book.ebook_progress;
                detail.last_read_at = book.last_read_at;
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
            if self
                .source_statuses
                .get(source_id)
                .is_some_and(SourceStatus::is_active_scan)
            {
                self.source_statuses
                    .insert(source_id.to_owned(), SourceStatus::Idle);
            }
            return;
        }
        let existing_for_source: std::collections::HashMap<String, ScannedBook> = self
            .scanned_books
            .iter()
            .filter(|(_, b)| b.source_id == source_id)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let has_hydrated = !existing_for_source.is_empty();
        let Some(handle) = self.ui_dispatcher() else {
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
        let catalog_changed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        if !background("scan-local", async move {
            let sid_cb = sid.clone();
            let handle_cb = handle.clone();
            let changed_cb = catalog_changed.clone();
            let mut on_progress = move |progress: ScanProgress| {
                let sid_inner = sid_cb.clone();
                let changed_inner = changed_cb.clone();
                handle_cb.clone().update_if(move |state, tx| {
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
                            changed_inner.store(true, std::sync::atomic::Ordering::Release);
                            let report =
                                state.install_local_index_with_report(&sid_inner, books, status);
                            report.emit_toast(state, tx);
                            if completed >= total {
                                state.save_library_db();
                            }
                        }
                        ScanProgress::Enriched {
                            completed,
                            total,
                            batch,
                        } => {
                            changed_inner.store(true, std::sync::atomic::Ordering::Release);
                            let report = state.apply_local_enrichment_with_report(
                                &sid_inner, batch, completed, total,
                            );
                            report.emit_toast(state, tx);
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
                        if catalog_changed.load(std::sync::atomic::Ordering::Acquire) {
                            state.save_library_db();
                        }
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
            if self
                .source_statuses
                .get(source_id)
                .is_some_and(SourceStatus::is_active_scan)
            {
                self.source_statuses
                    .insert(source_id.to_owned(), SourceStatus::Idle);
            }
            return;
        }
        let Some(session) = self.server_sessions.get(source_id).cloned() else {
            self.stale_server_sources.remove(source_id);
            self.source_statuses.insert(
                source_id.to_owned(),
                SourceStatus::Error(crate::t!("toast.sign_in_reconnect").into()),
            );
            return;
        };
        if !self.network_status.online() {
            self.stale_server_sources.insert(source_id.to_owned());
            if self
                .source_statuses
                .get(source_id)
                .is_some_and(SourceStatus::is_active_scan)
            {
                self.source_statuses
                    .insert(source_id.to_owned(), SourceStatus::Idle);
            }
            return;
        }
        let Some(handle) = self.ui_dispatcher() else {
            self.stale_server_sources.insert(source_id.to_owned());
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
                        state.stale_server_sources.insert(sid.clone());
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
            self.stale_server_sources.insert(source_id.to_owned());
            self.source_statuses.insert(
                source_id.to_owned(),
                SourceStatus::Error(crate::t!("toast.sync_start_error").into()),
            );
            self.toast(crate::t!("toast.sync_start_error"), tx);
        }
    }

    /// Refreshes enabled server sources that became stale while offline without duplicating
    /// requests already in flight.
    pub fn refresh_stale_server_sources(&mut self, tx: &mut Tx) {
        let ids: Vec<String> = self
            .server_sources
            .iter()
            .filter(|s| {
                s.enabled
                    && self.stale_server_sources.contains(&s.id)
                    && !self.source_requests.contains_key(&s.id)
            })
            .map(|s| s.id.clone())
            .collect();
        for id in ids {
            self.refresh_server_source(&id, tx);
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
        if local_ids.is_empty() && server_ids.is_empty() {
            self.refresh.complete();
            self.toast(crate::t!("toast.all_sources_paused"), tx);
            return;
        }
        let has_local = !local_ids.is_empty();
        let has_server = !server_ids.is_empty();
        for id in local_ids {
            self.scan_local_source(&id, tx);
        }
        for id in server_ids {
            self.refresh_server_source(&id, tx);
        }
        if self.source_requests.is_empty() {
            self.refresh.complete();
            if !self.network_status.online() && !has_local && has_server {
                self.toast(crate::t!("toast.offline_refresh"), tx);
            }
        } else {
            self.ensure_refresh_indicator();
            self.toast(crate::t!("toast.refreshing_sources"), tx);
        }
    }

    pub fn toggle_source_enabled(&mut self, source_id: &str, tx: &mut Tx) {
        self.last_online_catalog_count = None;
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
        let mut removed_local = false;
        if let Some(pos) = self.local_sources.iter().position(|s| s.id == source_id) {
            removed_name = Some(self.local_sources.remove(pos).name);
            removed_local = true;
            self.folder_handles.remove(source_id);
            self.scanned_books.retain(|_, b| b.source_id != source_id);
        } else if let Some(pos) = self.server_sources.iter().position(|s| s.id == source_id) {
            if let Some(session) = self.server_sessions.remove(source_id)
                && let Ok(client) = Client::authorized(&session)
            {
                client.revoke_media();
            }
            removed_name = Some(self.server_sources.remove(pos).name);
            self.save_server_credential(source_id, None);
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
        self.local_timelines.retain(|id, _| !owned(id));
        self.covers_stale.retain(|id| !owned(id));
        self.covers_missing.retain(|id| !owned(id));
        self.covers_retry_after.retain(|id, _| !owned(id));
        for list in &mut self.custom_lists {
            list.book_ids.retain(|id| !owned(id));
        }
        #[cfg(not(target_arch = "wasm32"))]
        crate::reader::cache::remove_source_ebooks(source_id);
        self.remove_source_remote_lists(source_id);
        self.credential_errors.remove(source_id);
        self.shortcuts_dirty = true;
        self.source_books.remove(source_id);
        self.remove_source_podcasts(source_id);
        self.source_statuses.remove(source_id);
        self.stale_server_sources.remove(source_id);
        self.server_catalog_counts.remove(source_id);
        self.last_online_catalog_count = None;
        self.clear_source_shares(source_id);
        self.clear_dirty_progress_for_source(source_id);
        self.save_preferences();
        if removed_local {
            self.save_library_db();
        }
        self.rebuild_merged_catalog();
        if !self.has_configured_sources() && !self.demo_mode {
            self.open_onboarding_welcome();
        }
        self.toast(crate::tf!("toast.removed_source", "name" => name), tx);
    }

    pub fn record_local_progress(&mut self, id: &str, position: f64, finished: bool) {
        if !self.local_timelines.contains_key(id)
            && let Some(scanned) = self.scanned_books.get(id)
            && let Some(visible) = crate::playable::project(scanned, &self.unplayable_files)
        {
            let spans = crate::playable::timeline_spans(&visible.tracks);
            if crate::playable::timeline_usable(&spans) {
                self.local_timelines.insert(id.to_owned(), spans);
            }
        }
        if let Some(existing) = self.local_progress.get(id)
            && (existing.position - position).abs() < 1e-6
            && existing.finished == finished
        {
            return;
        }
        let now_ms = crate::model::now_ms();
        let entry = self.local_progress.entry(id.to_owned()).or_default();
        entry.position = position;
        entry.finished = finished;
        entry.updated_at = now_ms;
        self.mark_local_progress_dirty(id);
        self.save_progress_snapshot();
    }

    pub fn record_local_ebook_progress(
        &mut self,
        id: &str,
        location: Option<String>,
        progress: f64,
        finished_override: Option<bool>,
    ) {
        let now_ms = crate::model::now_ms();
        let entry = self.local_progress.entry(id.to_owned()).or_default();
        entry.ebook_location = location;
        entry.ebook_progress = progress.clamp(0.0, 1.0);
        entry.last_read_at = now_ms;
        if let Some(fin) = finished_override {
            entry.finished = fin;
        }
        self.mark_local_progress_dirty(id);
        self.save_progress_snapshot();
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

#[derive(Clone, PartialEq, Eq)]
pub(super) struct CoverSig {
    cover_path: Option<String>,
    cover_uri: Option<String>,
    has_embedded_cover: bool,
    fingerprint: u64,
}

impl CoverSig {
    pub(super) fn from_scanned(book: &ScannedBook) -> Self {
        Self {
            cover_path: book.cover_path.clone(),
            cover_uri: book.cover_uri(),
            has_embedded_cover: book.has_embedded_cover,
            fingerprint: book.fingerprint,
        }
    }
}

#[derive(Default)]
pub(super) struct RemapSummary {
    pub changed_prefs: bool,
    pub affected_playhead: bool,
    pub affected_clips: usize,
    pub missing_tracks: Vec<String>,
}

#[derive(Default)]
pub(super) struct LocalScanReport {
    pub all_unplayable: bool,
    pub any_unplayable: bool,
    pub affected_playhead: bool,
    pub affected_clips: usize,
    pub missing_tracks: Vec<String>,
    pub first_book_title: Option<String>,
}

impl LocalScanReport {
    pub(super) fn record(
        &mut self,
        title: &str,
        had_unplayable: bool,
        _all_unplayable: bool,
        summary: RemapSummary,
    ) {
        self.any_unplayable |= had_unplayable;
        self.affected_playhead |= summary.affected_playhead;
        self.affected_clips += summary.affected_clips;
        if !summary.missing_tracks.is_empty() && self.first_book_title.is_none() {
            self.first_book_title = Some(title.to_owned());
        }
        self.missing_tracks.extend(summary.missing_tracks);
    }

    pub(super) fn emit_toast(&self, state: &mut State, tx: &mut Tx) {
        if self.all_unplayable {
            state.toast(crate::t!("toast.no_playable_files"), tx);
        } else if self.any_unplayable {
            state.toast(crate::t!("toast.file_unplayable"), tx);
        } else if !self.missing_tracks.is_empty() {
            let title = self.first_book_title.as_deref().unwrap_or("audiobook");
            if self.affected_playhead || self.affected_clips > 0 {
                state.toast(
                    format!(
                        "Missing audio in \"{title}\" — moved saved positions to surviving tracks"
                    ),
                    tx,
                );
            } else {
                state.toast(format!("Some audio files are missing in \"{title}\""), tx);
            }
        }
    }
}

impl State {
    pub(super) fn sync_local_cover_state(&mut self, old: Option<&CoverSig>, new: &ScannedBook) {
        let has_cover = new.cover_path.is_some() || new.has_embedded_cover;
        if !has_cover {
            self.remove_cover(&new.id);
            return;
        }
        let changed = old.is_some_and(|prev| prev != &CoverSig::from_scanned(new));
        if changed {
            self.invalidate_cover(&new.id, true);
        }
    }

    pub(super) fn reconcile_local_timeline(
        &mut self,
        book_id: &str,
        raw_tracks: &[crate::local::LocalTrack],
        visible_tracks: Option<&[crate::local::LocalTrack]>,
        stop_stale_player: bool,
    ) -> RemapSummary {
        let mut summary = RemapSummary::default();
        let Some(visible_tracks) = visible_tracks else {
            return summary;
        };
        let to_spans = crate::playable::timeline_spans(visible_tracks);
        if !crate::playable::timeline_usable(&to_spans) {
            return summary;
        }
        let from_spans = if let Some(saved) = self.local_timelines.get(book_id)
            && crate::playable::timeline_usable(saved)
        {
            Some(saved.clone())
        } else if raw_tracks.len() > visible_tracks.len() {
            let raw_spans = crate::playable::timeline_spans(raw_tracks);
            crate::playable::timeline_usable(&raw_spans).then_some(raw_spans)
        } else {
            None
        };
        let Some(from_spans) = from_spans else {
            self.local_timelines.insert(book_id.to_owned(), to_spans);
            summary.changed_prefs = true;
            return summary;
        };
        if crate::playable::timelines_match(&from_spans, &to_spans) {
            return summary;
        }
        for span in &from_spans {
            if !to_spans.iter().any(|kept| kept.key == span.key) {
                summary
                    .missing_tracks
                    .push(crate::playable::track_display_label(&span.title, &span.key));
            }
        }
        let playing_this = self
            .player
            .book()
            .is_some_and(|b| b.id == book_id && b.source_kind == crate::sources::SourceKind::Local);
        if playing_this && self.player.is_playing() {
            let live_pos = self.player.position();
            let entry = self.local_progress.entry(book_id.to_owned()).or_default();
            entry.position = live_pos;
            entry.updated_at = crate::model::now_ms();
        }
        if let Some(progress) = self.local_progress.get_mut(book_id) {
            let outcome =
                crate::playable::map_timeline_point(&from_spans, &to_spans, progress.position);
            if let crate::playable::RemapOutcome::MissingTrack { .. } = &outcome {
                summary.affected_playhead = true;
            }
            progress.position = outcome.position();
        }
        let twin_id = self.server_copies.get(book_id).map(|copy| copy.id.clone());
        for mark in &mut self.bookmarks {
            if mark.library_item_id != book_id
                && twin_id.as_deref() != Some(mark.library_item_id.as_str())
            {
                continue;
            }
            let outcome = crate::playable::map_timeline_point(&from_spans, &to_spans, mark.time);
            match outcome {
                crate::playable::RemapOutcome::Mapped { position } => {
                    mark.time = position;
                }
                crate::playable::RemapOutcome::MissingTrack {
                    position,
                    track_label,
                    previous_time,
                } => {
                    mark.time = position;
                    summary.affected_clips += 1;
                    annotate_missing_track_note(mark, &track_label, previous_time);
                }
            }
        }
        if playing_this && stop_stale_player {
            self.player.stop();
        }
        self.local_timelines.insert(book_id.to_owned(), to_spans);
        summary.changed_prefs = true;
        summary
    }
}

fn annotate_missing_track_note(
    mark: &mut crate::model::Bookmark,
    track_label: &str,
    previous_time: f64,
) {
    let notice = format!(
        "Track \"{}\" is unavailable (was at {})",
        track_label,
        crate::model::fmt_hms(previous_time)
    );
    if mark.note.contains(&notice) {
        return;
    }
    if mark.note.trim().is_empty() {
        mark.note = notice;
    } else {
        mark.note = format!("{}\n{notice}", mark.note.trim_end());
    }
}

fn annotate_shortened_server_mark(mark: &mut crate::model::Bookmark, previous_time: f64) {
    let notice = format!(
        "Original position ({}) is past the updated audio length",
        crate::model::fmt_hms(previous_time)
    );
    if mark.note.contains(&notice) {
        return;
    }
    if mark.note.trim().is_empty() {
        mark.note = notice;
    } else {
        mark.note = format!("{}\n{notice}", mark.note.trim_end());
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
                ..Default::default()
            },
        );
        state.rebuild_merged_catalog();
        assert!(state.book("local-a").unwrap().finished);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod remap_tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use hobel::Tx;

    use crate::api::Account;
    use crate::library_db::{LibraryDb, PersistedBook};
    use crate::local::{
        GroupingMode, LocalSourceConfig, ScanProgress, scan_directory, scan_directory_incremental,
    };
    use crate::model::{AuthSession, Bookmark, Library, demo_books};
    use crate::playable::{FileIdentity, file_key};
    use crate::sources::{ServerSourceConfig, SourceKind, SourceStatus};
    use crate::state::State;
    use crate::state::storage::Storage;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static SEQ: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "oa-remap-test-{tag}-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn write(&self, rel: &str, bytes: &[u8]) {
            let full = self.0.join(rel);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, bytes).unwrap();
        }

        fn remove(&self, rel: &str) {
            let _ = std::fs::remove_file(self.0.join(rel));
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn wav_bytes(seconds: f64) -> Vec<u8> {
        let sample_rate: u32 = 8_000;
        let samples = (f64::from(sample_rate) * seconds).round() as u32;
        let data_bytes = samples * 2;
        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16_u32.to_le_bytes());
        out.extend_from_slice(&1_u16.to_le_bytes());
        out.extend_from_slice(&1_u16.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        out.extend_from_slice(&2_u16.to_le_bytes());
        out.extend_from_slice(&16_u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        out.resize(44 + data_bytes as usize, 0);
        out
    }

    fn run_incremental_scan(state: &mut State, cfg: &LocalSourceConfig) -> super::LocalScanReport {
        let existing: std::collections::HashMap<_, _> = state
            .scanned_books
            .iter()
            .filter(|(_, b)| b.source_id == cfg.id)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let mut last_report = super::LocalScanReport::default();
        let _ = scan_directory_incremental(cfg, &existing, |progress| match progress {
            ScanProgress::Listing { .. } => {}
            ScanProgress::Indexed { books } => {
                let total = books.len();
                let completed = books.iter().filter(|b| b.metadata_complete).count();
                let status = if completed >= total {
                    SourceStatus::Ready { count: total }
                } else {
                    SourceStatus::Enriching { completed, total }
                };
                last_report = state.install_local_index_with_report(&cfg.id, books, status);
            }
            ScanProgress::Enriched {
                completed,
                total,
                batch,
            } => {
                last_report =
                    state.apply_local_enrichment_with_report(&cfg.id, batch, completed, total);
            }
        })
        .unwrap();
        last_report
    }

    #[test]
    fn removed_middle_track_remaps_playhead_and_clips_once_across_rescans_and_restart() {
        let lib = TempDir::new("drop-middle");
        lib.write("Saga/01.wav", &wav_bytes(4.0));
        lib.write("Saga/02.wav", &wav_bytes(3.0));
        lib.write("Saga/03.wav", &wav_bytes(5.0));
        let cfg = LocalSourceConfig {
            id: "local-1".into(),
            name: "Local".into(),
            path: lib.0.to_string_lossy().into_owned(),
            grouping: GroupingMode::Auto,
            enabled: true,
        };

        let initial = scan_directory(&cfg).unwrap();
        let book_id = initial[0].id.clone();
        let mut state = State::default();
        state.install_local_source(cfg.clone(), initial, None);
        assert!((state.book(&book_id).unwrap().duration - 12.0).abs() < 0.01);

        // Playhead in track 3 (9.5s = 2.5s into 03.wav), plus marks before, inside, after track 2.
        state.record_local_progress(&book_id, 9.5, false);
        state.bookmarks = vec![
            Bookmark {
                id: "clip-1".into(),
                library_item_id: book_id.clone(),
                time: 2.0,
                title: "Before".into(),
                note: "keep start".into(),
            },
            Bookmark {
                id: "clip-2".into(),
                library_item_id: book_id.clone(),
                time: 5.5,
                title: "Inside bad".into(),
                note: "middle note".into(),
            },
            Bookmark {
                id: "clip-3".into(),
                library_item_id: book_id.clone(),
                time: 10.0,
                title: "After".into(),
                note: "keep end".into(),
            },
        ];
        state.rebuild_merged_catalog();
        assert!((state.book(&book_id).unwrap().position - 9.5).abs() < 0.01);

        // Remove middle track 02.wav and rescan incrementally.
        lib.remove("Saga/02.wav");
        let report1 = run_incremental_scan(&mut state, &cfg);
        assert_eq!(report1.affected_clips, 1);
        assert!(!report1.missing_tracks.is_empty());
        assert!((state.book(&book_id).unwrap().duration - 9.0).abs() < 0.01);
        assert!((state.local_progress[&book_id].position - 6.5).abs() < 0.01);
        assert!((state.book(&book_id).unwrap().position - 6.5).abs() < 0.01);
        assert!((state.bookmarks[0].time - 2.0).abs() < 0.01);
        assert!((state.bookmarks[1].time - 4.0).abs() < 0.01);
        assert!((state.bookmarks[2].time - 7.0).abs() < 0.01);
        assert!(state.bookmarks[1].note.starts_with("middle note\n"));
        assert!(state.bookmarks[1].note.contains("unavailable"));
        assert!(state.bookmarks[1].note.contains("00:05"));
        let expected_note = state.bookmarks[1].note.clone();

        // Rescan twice more: positions and notes must never shift twice.
        let report2 = run_incremental_scan(&mut state, &cfg);
        assert_eq!(report2.affected_clips, 0);
        let rescan_full = scan_directory(&cfg).unwrap();
        state.apply_local_scan(&cfg.id, rescan_full);
        assert!((state.local_progress[&book_id].position - 6.5).abs() < 0.01);
        assert!((state.bookmarks[0].time - 2.0).abs() < 0.01);
        assert!((state.bookmarks[1].time - 4.0).abs() < 0.01);
        assert!((state.bookmarks[2].time - 7.0).abs() < 0.01);
        assert_eq!(state.bookmarks[1].note, expected_note);

        // Simulate full restart from persisted Settings + LibraryDb and rescan again.
        state.storage.local_bookmarks = state.bookmarks.clone();
        let saved_settings = state.snapshot_settings();
        let db = LibraryDb {
            version: 1,
            sources: [(
                cfg.id.clone(),
                state
                    .scanned_books
                    .values()
                    .map(PersistedBook::from_scanned)
                    .collect(),
            )]
            .into_iter()
            .collect(),
        };
        let mut restarted = State::default();
        restarted.apply_storage(Storage::default(), saved_settings);
        let hydrated: Vec<_> = db.sources[&cfg.id]
            .iter()
            .cloned()
            .map(PersistedBook::into_scanned)
            .collect();
        restarted.install_local_index(&cfg.id, hydrated, SourceStatus::Ready { count: 1 });
        run_incremental_scan(&mut restarted, &cfg);

        assert!((restarted.local_progress[&book_id].position - 6.5).abs() < 0.01);
        assert!((restarted.book(&book_id).unwrap().position - 6.5).abs() < 0.01);
        assert!((restarted.bookmarks[0].time - 2.0).abs() < 0.01);
        assert!((restarted.bookmarks[1].time - 4.0).abs() < 0.01);
        assert!((restarted.bookmarks[2].time - 7.0).abs() < 0.01);
        assert_eq!(restarted.bookmarks[1].note, expected_note);
    }

    #[test]
    fn unplayable_file_hiding_remaps_once_and_recovers_when_repaired() {
        let lib = TempDir::new("hide-unplayable");
        lib.write("Book/01.wav", &wav_bytes(4.0));
        lib.write("Book/02.wav", &wav_bytes(3.0));
        lib.write("Book/03.wav", &wav_bytes(5.0));
        let cfg = LocalSourceConfig {
            id: "local-1".into(),
            name: "Local".into(),
            path: lib.0.to_string_lossy().into_owned(),
            grouping: GroupingMode::Auto,
            enabled: true,
        };
        let initial = scan_directory(&cfg).unwrap();
        let book_id = initial[0].id.clone();
        let bad_track = initial[0].tracks[1].clone();
        let mut state = State::default();
        state.install_local_source(cfg.clone(), initial, None);
        state.record_local_progress(&book_id, 9.5, false);
        state.bookmarks = vec![
            Bookmark {
                id: "c1".into(),
                library_item_id: book_id.clone(),
                time: 1.5,
                title: "A".into(),
                note: String::new(),
            },
            Bookmark {
                id: "c2".into(),
                library_item_id: book_id.clone(),
                time: 5.0,
                title: "B".into(),
                note: String::new(),
            },
            Bookmark {
                id: "c3".into(),
                library_item_id: book_id.clone(),
                time: 9.5,
                title: "C".into(),
                note: String::new(),
            },
        ];
        state.rebuild_merged_catalog();

        let loaded = state.book(&book_id).unwrap().clone();
        state.player.load_demo(loaded, 0.0, false);
        state.player.seek(9.5);
        let mut tx = Tx::default();
        let file = FileIdentity::from_track(&bad_track);
        state.hide_unplayable_file(file, &mut tx);
        assert_eq!(
            state.toast_msg.as_ref().map(|(_, m)| m.as_str()),
            Some(crate::t!("toast.file_unplayable"))
        );
        assert!((state.local_progress[&book_id].position - 6.5).abs() < 0.01);
        assert!((state.bookmarks[0].time - 1.5).abs() < 0.01);
        assert!((state.bookmarks[1].time - 4.0).abs() < 0.01);
        assert!((state.bookmarks[2].time - 6.5).abs() < 0.01);
        assert!(state.bookmarks[1].note.contains("unavailable"));

        // Rescan while still unplayable: no double shift.
        let again = scan_directory(&cfg).unwrap();
        state.apply_local_scan(&cfg.id, again);
        assert!((state.local_progress[&book_id].position - 6.5).abs() < 0.01);
        assert!((state.bookmarks[2].time - 6.5).abs() < 0.01);

        // Replace bad track with a valid 4.0s file: reconciles and remaps back onto track 3.
        lib.write("Book/02.wav", &wav_bytes(4.0));
        let repaired = scan_directory(&cfg).unwrap();
        state.apply_local_scan(&cfg.id, repaired);
        assert!(
            !state
                .unplayable_files
                .contains_key(&file_key(&bad_track.path, bad_track.uri.as_deref()))
        );
        assert!((state.local_progress[&book_id].position - 10.5).abs() < 0.01);
        assert!((state.bookmarks[0].time - 1.5).abs() < 0.01);
        assert!((state.bookmarks[2].time - 10.5).abs() < 0.01);
    }

    #[test]
    fn server_timeline_shrink_clamps_marks_without_deleting_notes() {
        let mut state = State::default();
        state.server_sources.push(ServerSourceConfig {
            media_type: "book".into(),
            auth_kind: crate::sources::ServerAuthKind::Password,
            user_context: None,
            id: "srv-1".into(),
            name: "ABS".into(),
            server: "http://abs.example".into(),
            username: "alice".into(),
            library_id: Some("lib-1".into()),
            library_name: Some("Books".into()),
            enabled: true,
        });
        let account = Account::for_test(
            AuthSession {
                refresh_token: None,
                server: "http://abs.example".into(),
                username: "alice".into(),
                token: "tok".into(),
                is_admin: false,
            },
            Vec::new(),
        );
        let library = Library {
            folders: vec![],
            id: "lib-1".into(),
            name: "Books".into(),
            media_type: "book".into(),
        };
        let mut book = demo_books().remove(0);
        book.id = "b1".into();
        book.remote_id = Some("b1".into());
        book.source_kind = SourceKind::Server;
        book.duration = 12.0;
        state.bookmarks.push(Bookmark {
            id: "clip-srv".into(),
            library_item_id: "srv-1:b1".into(),
            time: 18.0,
            title: "Late mark".into(),
            note: "keep me".into(),
        });

        state.apply_server_catalog(
            "srv-1",
            crate::state::sources::ServerCatalog {
                account,
                library,
                books: vec![book],
                podcasts: vec![],
            },
        );
        assert_eq!(state.bookmarks.len(), 1);
        assert_eq!(state.bookmarks[0].time, 12.0);
        assert!(state.bookmarks[0].note.contains("keep me"));
        assert!(state.bookmarks[0].note.contains("00:18"));
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "state_sources_tests.rs"]
mod tests;
