use std::collections::{HashMap, HashSet};

use hobel::{TextEdit, Tx};
use serde::{Deserialize, Serialize};

use super::{State, storage::background};
use crate::api::{Error, ServerBookmark};
use crate::model::{Bookmark, fmt_hms};
use crate::sources::SourceKind;

/// Failed bookmark sync requests retry with exponential backoff up to this many attempts
/// before waiting for a reconnect, refresh, or manual sync wake.
const MAX_ATTEMPTS: u32 = 4;
const BACKOFF_SECONDS: f64 = 5.0;
const TIME_EPSILON: f64 = 1e-4;

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(super) struct SavedBookmarks {
    /// Explicit opt-in: false by default so clips remain local until enabled.
    pub enabled: bool,
    /// Per-clip sync metadata keyed by local `Bookmark::id`.
    pub records: HashMap<String, BookmarkSyncRecord>,
    /// Durable tombstones for previously synced clips deleted locally.
    pub deletes: Vec<PendingDelete>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(super) struct BookmarkSyncRecord {
    pub source_id: String,
    pub remote_item_id: String,
    /// The exact `time` stored by the server (may be second-rounded even when local is sub-second).
    #[serde(default)]
    pub remote_time: Option<f64>,
    /// Last title confirmed on the server.
    #[serde(default)]
    pub baseline_title: Option<String>,
    /// True when a local create or title rename is waiting to upload.
    #[serde(default)]
    pub pending: bool,
    /// True after server deletion detached a clip that held a private note; never re-uploaded.
    #[serde(default)]
    pub local_only: bool,
    /// Bumped on every title edit/detach so stale in-flight ACKs never retire newer intent.
    #[serde(default)]
    pub seq: u64,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(super) struct PendingDelete {
    pub source_id: String,
    pub remote_item_id: String,
    pub remote_time: f64,
    #[serde(default)]
    pub seq: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClipSyncBadge {
    Pending,
    LocalOnly,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FailureKind {
    Offline,
    Unauthorized,
    NotFound,
    BadRequest,
    Transient,
}

fn classify(error: &Error) -> FailureKind {
    if *error == crate::api::status_error(404) {
        return FailureKind::NotFound;
    }
    if *error == crate::api::status_error(400) {
        return FailureKind::BadRequest;
    }
    let message = error.to_string();
    if message.starts_with("Could not reach") {
        FailureKind::Offline
    } else if message.contains("rejected these credentials") {
        FailureKind::Unauthorized
    } else if message.starts_with("Unexpected Audiobookshelf response")
        || message.contains("too large")
        || message.starts_with("Could not read")
        || message.starts_with("Bookmark ")
    {
        FailureKind::BadRequest
    } else {
        FailureKind::Transient
    }
}

#[derive(Default)]
pub(super) struct BookmarkSync {
    pub(super) saved: SavedBookmarks,
    /// Sources currently executing a bookmark HTTP call (at most one in-flight per source).
    busy: HashSet<String>,
    /// Sources needing a `GET /api/me` fetch + reconciliation.
    pull_pending: HashSet<String>,
    /// Failed job keys waiting out backoff (`Some(due)`) or a wake event (`None`).
    failed: HashMap<String, Option<f64>>,
    attempts: HashMap<String, u32>,
    delete_seq: u64,
    generation: u64,
}

enum SyncJob {
    Delete(PendingDelete),
    Pull(String),
    Upsert {
        clip_id: String,
        record: BookmarkSyncRecord,
        time: f64,
        title: String,
    },
}

fn approx_time(a: f64, b: f64) -> bool {
    (a - b).abs() < TIME_EPSILON
}

fn matches_server_seconds(local_time: f64, server_time: f64) -> bool {
    (server_time - server_time.round()).abs() < TIME_EPSILON
        && ((local_time.floor() - server_time).abs() < TIME_EPSILON
            || (local_time.round() - server_time).abs() < TIME_EPSILON)
}

fn delete_job_key(del: &PendingDelete) -> String {
    format!(
        "del:{}:{}:{}",
        del.source_id,
        del.remote_item_id,
        del.remote_time.to_bits()
    )
}

fn pull_job_key(source_id: &str) -> String {
    format!("pull:{source_id}")
}

fn upload_title(mark: &Bookmark) -> String {
    let trimmed = mark.title.trim();
    if trimmed.is_empty() {
        crate::tf!("toast.clip_at", "time" => fmt_hms(mark.time))
    } else {
        trimmed.to_owned()
    }
}

impl State {
    pub fn bookmark_sync_enabled(&self) -> bool {
        self.bookmark_sync.saved.enabled
    }

    pub fn set_bookmark_sync(&mut self, enabled: bool, _tx: &mut Tx) {
        if enabled == self.bookmark_sync_enabled() {
            return;
        }
        self.bookmark_sync.saved.enabled = enabled;
        self.reset_bookmark_sync_runtime();
        if !enabled {
            for record in self.bookmark_sync.saved.records.values_mut() {
                record.pending = false;
            }
            self.bookmark_sync.saved.deletes.clear();
            self.save_preferences();
            return;
        }
        self.save_preferences();
        self.sync_all_bookmarks();
    }

    pub(super) fn apply_saved_bookmarks(&mut self, saved: SavedBookmarks) {
        self.bookmark_sync.saved = saved;
        self.bookmark_sync.delete_seq = self
            .bookmark_sync
            .saved
            .deletes
            .iter()
            .map(|d| d.seq)
            .max()
            .unwrap_or(0);
        if !self.demo_mode {
            let live_ids: HashSet<&str> = self.bookmarks.iter().map(|m| m.id.as_str()).collect();
            self.bookmark_sync
                .saved
                .records
                .retain(|clip_id, _| live_ids.contains(clip_id.as_str()));
        }
        self.reset_bookmark_sync_runtime();
    }

    pub(super) fn reset_bookmark_sync_runtime(&mut self) {
        self.bookmark_sync.generation += 1;
        self.bookmark_sync.busy.clear();
        self.bookmark_sync.pull_pending.clear();
        self.bookmark_sync.failed.clear();
        self.bookmark_sync.attempts.clear();
    }

    /// Resolves `(source_id, remote_item_id)` for a server book or a merged local+server twin.
    pub(crate) fn server_target_for_book(&self, book_id: &str) -> Option<(String, String)> {
        if self.demo_mode {
            return None;
        }
        let library_id = self.library_id(book_id);
        if let Some(copy) = self.server_copies.get(library_id) {
            return copy
                .remote_id
                .as_ref()
                .map(|remote| (copy.source_id.clone(), remote.clone()));
        }
        if let Some(book) = self.book(library_id).or_else(|| self.book(book_id))
            && book.source_kind == SourceKind::Server
        {
            return book
                .remote_id
                .as_ref()
                .map(|remote| (book.source_id.clone(), remote.clone()));
        }
        if let Some((source_id, remote_id)) = book_id.split_once(':')
            && self.server_sources.iter().any(|s| s.id == source_id)
            && !remote_id.is_empty()
        {
            return Some((source_id.to_owned(), remote_id.to_owned()));
        }
        None
    }

    pub fn clip_sync_badge(&self, clip_id: &str) -> Option<ClipSyncBadge> {
        if self.demo_mode {
            return None;
        }
        let record = self.bookmark_sync.saved.records.get(clip_id)?;
        if record.local_only {
            Some(ClipSyncBadge::LocalOnly)
        } else if self.bookmark_sync_enabled() && record.pending {
            Some(ClipSyncBadge::Pending)
        } else {
            None
        }
    }

    pub fn pending_bookmark_count_for_book(&self, book_id: &str) -> usize {
        if self.demo_mode || !self.bookmark_sync_enabled() {
            return 0;
        }
        let Some((source_id, remote_item_id)) = self.server_target_for_book(book_id) else {
            return 0;
        };
        let pending_upserts = self
            .bookmark_sync
            .saved
            .records
            .values()
            .filter(|rec| {
                rec.pending
                    && !rec.local_only
                    && rec.source_id == source_id
                    && rec.remote_item_id == remote_item_id
            })
            .count();
        let pending_deletes = self
            .bookmark_sync
            .saved
            .deletes
            .iter()
            .filter(|del| del.source_id == source_id && del.remote_item_id == remote_item_id)
            .count();
        pending_upserts + pending_deletes
    }

    pub fn bookmark_sync_busy_for_book(&self, book_id: &str) -> bool {
        self.server_target_for_book(book_id)
            .is_some_and(|(source_id, _)| {
                self.bookmark_sync.busy.contains(&source_id)
                    || self.bookmark_sync.pull_pending.contains(&source_id)
            })
    }

    pub fn sync_bookmarks_for_book(&mut self, book_id: &str) {
        if self.demo_mode || !self.bookmark_sync_enabled() {
            return;
        }
        if let Some((source_id, _)) = self.server_target_for_book(book_id) {
            self.sync_source_bookmarks(&source_id);
        }
    }

    pub(super) fn sync_bookmarks_for_active_book(&mut self) {
        let Some(id) = self.player.book().map(|b| b.id.clone()) else {
            return;
        };
        self.sync_bookmarks_for_book(&id);
    }

    pub(super) fn sync_all_bookmarks(&mut self) {
        if self.demo_mode || !self.bookmark_sync_enabled() {
            return;
        }
        let sources: Vec<String> = self
            .server_sources
            .iter()
            .filter(|s| s.enabled)
            .map(|s| s.id.clone())
            .collect();
        for source_id in sources {
            self.bookmark_sync.failed.remove(&pull_job_key(&source_id));
            self.bookmark_sync
                .attempts
                .remove(&pull_job_key(&source_id));
            self.bookmark_sync.pull_pending.insert(source_id);
        }
        self.flush_bookmarks();
    }

    fn sync_source_bookmarks(&mut self, source_id: &str) {
        if self.demo_mode
            || !self.bookmark_sync_enabled()
            || !self
                .server_sources
                .iter()
                .any(|s| s.id == source_id && s.enabled)
        {
            return;
        }
        let key = pull_job_key(source_id);
        self.bookmark_sync.failed.remove(&key);
        self.bookmark_sync.attempts.remove(&key);
        self.bookmark_sync.pull_pending.insert(source_id.to_owned());
        self.flush_bookmarks();
    }

    pub(super) fn on_clip_added(&mut self, clip_id: &str) {
        if self.demo_mode || !self.bookmark_sync_enabled() {
            return;
        }
        let Some(mark) = self.bookmarks.iter().find(|m| m.id == clip_id) else {
            return;
        };
        let Some((source_id, remote_item_id)) = self.server_target_for_book(&mark.library_item_id)
        else {
            return;
        };
        self.bookmark_sync.saved.records.insert(
            clip_id.to_owned(),
            BookmarkSyncRecord {
                source_id,
                remote_item_id,
                remote_time: None,
                baseline_title: None,
                pending: true,
                local_only: false,
                seq: 1,
            },
        );
    }

    pub(super) fn on_clip_updated(&mut self, clip_id: &str) {
        if self.demo_mode {
            return;
        }
        let Some(mark) = self.bookmarks.iter().find(|m| m.id == clip_id).cloned() else {
            return;
        };
        if !self.bookmark_sync_enabled() {
            // Edited while sync is disabled: drop the old remote baseline so re-enabling
            // sync later cannot silently overwrite the local edit with an older server title.
            self.bookmark_sync.saved.records.remove(clip_id);
            return;
        }
        if let Some(record) = self.bookmark_sync.saved.records.get_mut(clip_id) {
            if record.local_only {
                return;
            }
            let title_changed = record.remote_time.is_none()
                || record.baseline_title.as_deref() != Some(mark.title.as_str());
            if title_changed {
                record.pending = true;
                record.seq += 1;
                self.bookmark_sync.failed.remove(clip_id);
                self.bookmark_sync.attempts.remove(clip_id);
            }
        } else if !mark.id.starts_with("srv:")
            && let Some((source_id, remote_item_id)) =
                self.server_target_for_book(&mark.library_item_id)
        {
            self.bookmark_sync.saved.records.insert(
                clip_id.to_owned(),
                BookmarkSyncRecord {
                    source_id,
                    remote_item_id,
                    remote_time: None,
                    baseline_title: None,
                    pending: true,
                    local_only: false,
                    seq: 1,
                },
            );
        }
    }

    pub(super) fn on_clip_deleted(&mut self, removed: &Bookmark) {
        if self.demo_mode {
            return;
        }
        self.bookmark_sync.failed.remove(&removed.id);
        self.bookmark_sync.attempts.remove(&removed.id);
        let record = self.bookmark_sync.saved.records.remove(&removed.id);
        if !self.bookmark_sync_enabled() {
            return;
        }
        if let Some(rec) = record {
            if !rec.local_only
                && let Some(remote_time) = rec.remote_time
            {
                self.enqueue_delete(rec.source_id, rec.remote_item_id, remote_time);
            }
        } else if removed.id.starts_with("srv:")
            && let Some((source_id, remote_item_id)) =
                self.server_target_for_book(&removed.library_item_id)
        {
            self.enqueue_delete(source_id, remote_item_id, removed.time);
        }
    }

    fn enqueue_delete(&mut self, source_id: String, remote_item_id: String, remote_time: f64) {
        if self.bookmark_sync.saved.deletes.iter().any(|d| {
            d.source_id == source_id
                && d.remote_item_id == remote_item_id
                && approx_time(d.remote_time, remote_time)
        }) {
            return;
        }
        self.bookmark_sync.delete_seq += 1;
        let del = PendingDelete {
            source_id,
            remote_item_id,
            remote_time,
            seq: self.bookmark_sync.delete_seq,
        };
        let key = delete_job_key(&del);
        self.bookmark_sync.failed.remove(&key);
        self.bookmark_sync.attempts.remove(&key);
        self.bookmark_sync.saved.deletes.push(del);
    }

    /// Removes all sync tracking and pending mutations owned by `source_id`.
    pub(super) fn forget_bookmarks(&mut self, source_id: &str) {
        self.bookmark_sync.generation += 1;
        self.bookmark_sync.busy.remove(source_id);
        self.bookmark_sync.pull_pending.remove(source_id);
        let pull_key = pull_job_key(source_id);
        self.bookmark_sync.failed.remove(&pull_key);
        self.bookmark_sync.attempts.remove(&pull_key);

        let mut removed_ids = Vec::new();
        self.bookmark_sync.saved.records.retain(|clip_id, rec| {
            let drop = rec.source_id == source_id;
            if drop {
                removed_ids.push(clip_id.clone());
            }
            !drop
        });
        for id in removed_ids {
            self.bookmark_sync.failed.remove(&id);
            self.bookmark_sync.attempts.remove(&id);
        }
        let mut del_keys = Vec::new();
        self.bookmark_sync.saved.deletes.retain(|del| {
            let drop = del.source_id == source_id;
            if drop {
                del_keys.push(delete_job_key(del));
            }
            !drop
        });
        for key in del_keys {
            self.bookmark_sync.failed.remove(&key);
            self.bookmark_sync.attempts.remove(&key);
        }
    }

    /// Two-way reconciliation between `self.bookmarks` and `server_bookmarks` for `source_id`.
    /// When bookmark sync is disabled, this is a no-op so server deletions or edits never
    /// arrive and local clips never upload.
    pub(crate) fn reconcile_server_bookmarks(
        &mut self,
        source_id: &str,
        server_bookmarks: &[ServerBookmark],
    ) {
        if self.demo_mode || !self.bookmark_sync_enabled() {
            return;
        }
        let Some(source_books) = self.source_books.get(source_id) else {
            return;
        };
        let known_items: HashSet<&str> = source_books
            .iter()
            .filter_map(|b| b.remote_id.as_deref())
            .collect();
        if known_items.is_empty() {
            return;
        }

        let relevant: Vec<&ServerBookmark> = server_bookmarks
            .iter()
            .filter(|sb| known_items.contains(sb.library_item_id.as_str()))
            .collect();

        let mut changed = false;
        let mut claimed = vec![false; relevant.len()];
        let mut suppressed = vec![false; relevant.len()];

        // 1. Honor pending local deletes: suppress matching server marks so they never reappear,
        //    and retire tombstones for marks that are already absent on the server.
        let mut keep_deletes = Vec::with_capacity(self.bookmark_sync.saved.deletes.len());
        for del in std::mem::take(&mut self.bookmark_sync.saved.deletes) {
            if del.source_id != source_id {
                keep_deletes.push(del);
                continue;
            }
            if !known_items.contains(del.remote_item_id.as_str()) {
                keep_deletes.push(del);
                continue;
            }
            let found = relevant.iter().position(|sb| {
                sb.library_item_id == del.remote_item_id
                    && (approx_time(sb.time, del.remote_time)
                        || matches_server_seconds(del.remote_time, sb.time))
            });
            if let Some(idx) = found {
                suppressed[idx] = true;
                keep_deletes.push(del);
            } else {
                let key = delete_job_key(&del);
                self.bookmark_sync.failed.remove(&key);
                self.bookmark_sync.attempts.remove(&key);
                changed = true;
            }
        }
        self.bookmark_sync.saved.deletes = keep_deletes;

        // 2. Reconcile every existing local clip belonging to `source_id`.
        let mut remove_indices = Vec::new();
        for idx in 0..self.bookmarks.len() {
            let clip_id = self.bookmarks[idx].id.clone();
            let existing_rec = self.bookmark_sync.saved.records.get(&clip_id).cloned();
            let belongs_to_source = match &existing_rec {
                Some(rec) => rec.source_id == source_id,
                None => self
                    .server_target_for_book(&self.bookmarks[idx].library_item_id)
                    .is_some_and(|(sid, _)| sid == source_id),
            };
            if !belongs_to_source {
                continue;
            }
            let remote_item_id = match &existing_rec {
                Some(rec) => rec.remote_item_id.clone(),
                None => match self.server_target_for_book(&self.bookmarks[idx].library_item_id) {
                    Some((_, item_id)) => item_id,
                    None => continue,
                },
            };
            if !known_items.contains(remote_item_id.as_str()) {
                continue;
            }
            if existing_rec.as_ref().is_some_and(|r| r.local_only) {
                continue;
            }

            if let Some(existing) = &existing_rec
                && let Some(rt) = existing.remote_time
            {
                let mut rec = existing.clone();
                // Previously synced clip: match by `(remote_item_id, remote_time)`.
                let local_title = self.bookmarks[idx].title.clone();
                let matched_idx = relevant
                    .iter()
                    .enumerate()
                    .find(|&(i, sb)| {
                        !claimed[i]
                            && !suppressed[i]
                            && sb.library_item_id == remote_item_id
                            && approx_time(sb.time, rt)
                            && sb.title == local_title
                    })
                    .or_else(|| {
                        relevant.iter().enumerate().find(|&(i, sb)| {
                            !claimed[i]
                                && !suppressed[i]
                                && sb.library_item_id == remote_item_id
                                && approx_time(sb.time, rt)
                        })
                    })
                    .map(|(i, _)| i);

                if let Some(sb_idx) = matched_idx {
                    claimed[sb_idx] = true;
                    let sb = relevant[sb_idx];
                    if rec.pending {
                        if sb.title == self.bookmarks[idx].title {
                            rec.baseline_title = Some(sb.title.clone());
                            rec.pending = false;
                            changed = true;
                        }
                    } else if self.bookmarks[idx].title != sb.title {
                        // Server renamed the bookmark; preserve local precision and private note.
                        self.bookmarks[idx].title = sb.title.clone();
                        rec.baseline_title = Some(sb.title.clone());
                        changed = true;
                    } else if rec.baseline_title.as_deref() != Some(sb.title.as_str()) {
                        rec.baseline_title = Some(sb.title.clone());
                        changed = true;
                    }
                    self.bookmark_sync.saved.records.insert(clip_id, rec);
                } else {
                    // Deleted on the server by another client.
                    if self.bookmarks[idx].note.trim().is_empty() {
                        remove_indices.push(idx);
                        self.bookmark_sync.saved.records.remove(&clip_id);
                        self.bookmark_sync.failed.remove(&clip_id);
                        self.bookmark_sync.attempts.remove(&clip_id);
                    } else {
                        // Preserve private note locally as local-only without re-uploading.
                        rec.remote_time = None;
                        rec.baseline_title = None;
                        rec.pending = false;
                        rec.local_only = true;
                        rec.seq += 1;
                        self.bookmark_sync
                            .saved
                            .records
                            .insert(clip_id.clone(), rec);
                        self.bookmark_sync.failed.remove(&clip_id);
                        self.bookmark_sync.attempts.remove(&clip_id);
                    }
                    changed = true;
                }
                continue;
            }

            // Unlinked clip (`record` missing or `remote_time` is `None`).
            let local_time = self.bookmarks[idx].time;
            let local_title = self.bookmarks[idx].title.clone();
            let is_legacy_import = clip_id.starts_with("srv:") && existing_rec.is_none();

            let matched_idx = relevant
                .iter()
                .enumerate()
                .find(|&(i, sb)| {
                    !claimed[i]
                        && !suppressed[i]
                        && sb.library_item_id == remote_item_id
                        && approx_time(sb.time, local_time)
                        && sb.title == local_title
                })
                .or_else(|| {
                    relevant.iter().enumerate().find(|&(i, sb)| {
                        !claimed[i]
                            && !suppressed[i]
                            && sb.library_item_id == remote_item_id
                            && approx_time(sb.time, local_time)
                    })
                })
                .or_else(|| {
                    relevant.iter().enumerate().find(|&(i, sb)| {
                        !claimed[i]
                            && !suppressed[i]
                            && sb.library_item_id == remote_item_id
                            && matches_server_seconds(local_time, sb.time)
                            && (sb.title == local_title || is_legacy_import)
                    })
                })
                .map(|(i, _)| i);

            if let Some(sb_idx) = matched_idx {
                claimed[sb_idx] = true;
                let sb = relevant[sb_idx];
                let mut rec = existing_rec.unwrap_or(BookmarkSyncRecord {
                    source_id: source_id.to_owned(),
                    remote_item_id,
                    remote_time: None,
                    baseline_title: None,
                    pending: false,
                    local_only: false,
                    seq: 0,
                });
                rec.remote_time = Some(sb.time);
                rec.baseline_title = Some(sb.title.clone());
                if is_legacy_import {
                    self.bookmarks[idx].title = sb.title.clone();
                    rec.pending = false;
                } else if local_title == sb.title {
                    rec.pending = false;
                } else if !rec.pending {
                    // Pre-opt-in local clip at same time with different title: keep local title pending.
                    rec.pending = true;
                    rec.seq += 1;
                }
                self.bookmark_sync.saved.records.insert(clip_id, rec);
                changed = true;
            } else if is_legacy_import {
                // Legacy 0.1.15 server import no longer on the server.
                if self.bookmarks[idx].note.trim().is_empty() {
                    remove_indices.push(idx);
                    self.bookmark_sync.saved.records.remove(&clip_id);
                } else {
                    self.bookmark_sync.saved.records.insert(
                        clip_id,
                        BookmarkSyncRecord {
                            source_id: source_id.to_owned(),
                            remote_item_id,
                            remote_time: None,
                            baseline_title: None,
                            pending: false,
                            local_only: true,
                            seq: 1,
                        },
                    );
                }
                changed = true;
            } else if existing_rec.is_none() {
                // Local clip created offline/before opt-in on a server book -> queue upload.
                self.bookmark_sync.saved.records.insert(
                    clip_id,
                    BookmarkSyncRecord {
                        source_id: source_id.to_owned(),
                        remote_item_id,
                        remote_time: None,
                        baseline_title: None,
                        pending: true,
                        local_only: false,
                        seq: 1,
                    },
                );
                changed = true;
            }
        }

        // Remove server-deleted clips in reverse index order.
        for idx in remove_indices.into_iter().rev() {
            let removed = self.bookmarks.remove(idx);
            self.clear_removed_clip_ui(&removed.id);
        }

        // 3. Import new server bookmarks that were neither claimed nor suppressed.
        for (i, sb) in relevant.iter().enumerate() {
            if claimed[i] || suppressed[i] {
                continue;
            }
            let clip_id = self.alloc_id("clip");
            self.bookmarks.push(Bookmark {
                id: clip_id.clone(),
                library_item_id: format!("{source_id}:{}", sb.library_item_id),
                time: sb.time,
                title: sb.title.clone(),
                note: String::new(),
            });
            self.bookmark_sync.saved.records.insert(
                clip_id,
                BookmarkSyncRecord {
                    source_id: source_id.to_owned(),
                    remote_item_id: sb.library_item_id.clone(),
                    remote_time: Some(sb.time),
                    baseline_title: Some(sb.title.clone()),
                    pending: false,
                    local_only: false,
                    seq: 0,
                },
            );
            changed = true;
        }

        self.bookmark_sync.pull_pending.remove(source_id);
        if changed {
            self.save_preferences();
        }
        self.pump_bookmarks();
    }

    fn clear_removed_clip_ui(&mut self, clip_id: &str) {
        if self.clip_editing.as_deref() == Some(clip_id) {
            self.clip_editing = None;
            self.clips_composer_open = false;
            self.clip_title_input = TextEdit::new("");
            self.clip_note_input = TextEdit::new("");
        }
        if self.last_clip_id.as_deref() == Some(clip_id) {
            self.last_clip_id = None;
        }
    }

    pub(super) fn flush_bookmarks(&mut self) {
        self.bookmark_sync.failed.clear();
        self.bookmark_sync.attempts.clear();
        self.pump_bookmarks();
    }

    pub(super) fn poll_bookmarks(&mut self, now: f64) {
        if self.bookmark_sync.failed.is_empty() {
            return;
        }
        let before = self.bookmark_sync.failed.len();
        self.bookmark_sync
            .failed
            .retain(|_, retry| !retry.is_some_and(|due| due <= now));
        if self.bookmark_sync.failed.len() != before {
            self.pump_bookmarks();
        }
    }

    fn source_available(&self, source_id: &str) -> bool {
        !self.bookmark_sync.busy.contains(source_id)
            && self
                .server_sources
                .iter()
                .any(|s| s.id == source_id && s.enabled)
            && self.client_for(source_id).is_some()
    }

    fn next_bookmark_job(&self) -> Option<(String, SyncJob)> {
        // Priority 1: Pending deletes (always run before creates/updates so same-time
        // delete + re-create converges in the right order).
        if let Some(del) = self.bookmark_sync.saved.deletes.iter().find(|del| {
            self.source_available(&del.source_id)
                && !self.bookmark_sync.failed.contains_key(&delete_job_key(del))
        }) {
            return Some((del.source_id.clone(), SyncJob::Delete(del.clone())));
        }

        // Priority 2: Explicit pull requests (after opt-in or manual sync).
        if let Some(source_id) = self
            .bookmark_sync
            .pull_pending
            .iter()
            .filter(|sid| {
                self.source_available(sid)
                    && !self.bookmark_sync.failed.contains_key(&pull_job_key(sid))
            })
            .min()
            .cloned()
        {
            return Some((source_id.clone(), SyncJob::Pull(source_id)));
        }

        // Priority 3: Pending local creates and renames (deterministic order by clip id).
        let mut next: Option<(&String, &BookmarkSyncRecord)> = None;
        for (clip_id, record) in &self.bookmark_sync.saved.records {
            if !record.pending
                || record.local_only
                || !self.source_available(&record.source_id)
                || self.bookmark_sync.failed.contains_key(clip_id)
            {
                continue;
            }
            if next.is_none_or(|(best_id, _)| clip_id < best_id) {
                next = Some((clip_id, record));
            }
        }
        let (clip_id, record) = next?;
        let mark = self.bookmarks.iter().find(|m| &m.id == clip_id)?;
        Some((
            record.source_id.clone(),
            SyncJob::Upsert {
                clip_id: clip_id.clone(),
                record: record.clone(),
                time: mark.time,
                title: upload_title(mark),
            },
        ))
    }

    pub(super) fn pump_bookmarks(&mut self) {
        if self.demo_mode
            || !self.bookmark_sync_enabled()
            || !self.network_status.online()
            || self.handle.is_none()
        {
            return;
        }
        while let Some((source_id, job)) = self.next_bookmark_job() {
            self.start_bookmark_job(source_id, job);
        }
    }

    fn start_bookmark_job(&mut self, source_id: String, job: SyncJob) {
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let Some(client) = self.client_for(&source_id) else {
            return;
        };
        let generation = self.bookmark_sync.generation;
        self.bookmark_sync.busy.insert(source_id.clone());

        match job {
            SyncJob::Delete(del) => {
                let release = source_id.clone();
                let key = delete_job_key(&del);
                if !background("bookmark-delete", async move {
                    let result = client
                        .delete_bookmark(&del.remote_item_id, del.remote_time)
                        .await;
                    handle.update_if(move |state, tx| {
                        if generation != state.bookmark_sync.generation {
                            return false;
                        }
                        state.bookmark_sync.busy.remove(&source_id);
                        state.finish_delete_job(&del, result, tx);
                        state.pump_bookmarks();
                        true
                    });
                }) {
                    self.bookmark_sync.busy.remove(&release);
                    self.bookmark_sync.failed.insert(key, None);
                }
            }
            SyncJob::Pull(sid) => {
                let release = source_id.clone();
                let key = pull_job_key(&sid);
                if !background("bookmark-pull", async move {
                    let result = client.fetch_bookmarks().await;
                    handle.update_if(move |state, tx| {
                        if generation != state.bookmark_sync.generation {
                            return false;
                        }
                        state.bookmark_sync.busy.remove(&source_id);
                        state.finish_pull_job(&sid, result, tx);
                        state.pump_bookmarks();
                        true
                    });
                }) {
                    self.bookmark_sync.busy.remove(&release);
                    self.bookmark_sync.failed.insert(key, None);
                }
            }
            SyncJob::Upsert {
                clip_id,
                record,
                time,
                title,
            } => {
                let release = source_id.clone();
                let key = clip_id.clone();
                let was_create = record.remote_time.is_none();
                let send_time = record.remote_time.unwrap_or(time);
                let remote_item_id = record.remote_item_id.clone();
                let sent_seq = record.seq;
                if !background("bookmark-upsert", async move {
                    let result = if was_create {
                        client
                            .create_bookmark(&remote_item_id, send_time, &title)
                            .await
                    } else {
                        client
                            .update_bookmark(&remote_item_id, send_time, &title)
                            .await
                    };
                    handle.update_if(move |state, tx| {
                        if generation != state.bookmark_sync.generation {
                            return false;
                        }
                        state.bookmark_sync.busy.remove(&source_id);
                        state.finish_upsert_job(
                            &clip_id, &source_id, sent_seq, was_create, result, tx,
                        );
                        state.pump_bookmarks();
                        true
                    });
                }) {
                    self.bookmark_sync.busy.remove(&release);
                    self.bookmark_sync.failed.insert(key, None);
                }
            }
        }
    }

    fn finish_delete_job(&mut self, del: &PendingDelete, result: Result<(), Error>, tx: &mut Tx) {
        let key = delete_job_key(del);
        match result {
            Ok(()) => {
                self.retire_delete(del, &key);
            }
            Err(error) if classify(&error) == FailureKind::NotFound => {
                self.retire_delete(del, &key);
            }
            Err(error) => {
                self.bookmark_sync_failed(key, &error, tx);
            }
        }
    }

    fn retire_delete(&mut self, del: &PendingDelete, key: &str) {
        self.bookmark_sync.saved.deletes.retain(|d| {
            !(d.source_id == del.source_id
                && d.remote_item_id == del.remote_item_id
                && approx_time(d.remote_time, del.remote_time)
                && d.seq == del.seq)
        });
        self.bookmark_sync.failed.remove(key);
        self.bookmark_sync.attempts.remove(key);
        self.save_preferences();
    }

    fn finish_pull_job(
        &mut self,
        source_id: &str,
        result: Result<Vec<ServerBookmark>, Error>,
        tx: &mut Tx,
    ) {
        let key = pull_job_key(source_id);
        self.bookmark_sync.pull_pending.remove(source_id);
        match result {
            Ok(server_bookmarks) => {
                self.bookmark_sync.failed.remove(&key);
                self.bookmark_sync.attempts.remove(&key);
                self.reconcile_server_bookmarks(source_id, &server_bookmarks);
            }
            Err(error) => {
                self.bookmark_sync_failed(key, &error, tx);
            }
        }
    }

    fn finish_upsert_job(
        &mut self,
        clip_id: &str,
        source_id: &str,
        sent_seq: u64,
        was_create: bool,
        result: Result<ServerBookmark, Error>,
        tx: &mut Tx,
    ) {
        match result {
            Ok(server_mark) => {
                self.bookmark_sync.failed.remove(clip_id);
                self.bookmark_sync.attempts.remove(clip_id);
                if let Some(record) = self.bookmark_sync.saved.records.get_mut(clip_id) {
                    record.remote_time = Some(server_mark.time);
                    record.baseline_title = Some(server_mark.title);
                    if record.seq == sent_seq {
                        record.pending = false;
                    }
                    self.save_preferences();
                } else if was_create {
                    // Clip was deleted locally while POST was in flight: queue DELETE using the
                    // exact server timestamp returned by POST so it never reappears on refresh.
                    self.enqueue_delete(
                        source_id.to_owned(),
                        server_mark.library_item_id,
                        server_mark.time,
                    );
                    self.save_preferences();
                }
            }
            Err(error) if !was_create && classify(&error) == FailureKind::NotFound => {
                // PATCH returned 404: the bookmark was deleted on the server.
                // Never resurrect it via POST; preserve private note locally if non-empty.
                self.bookmark_sync.failed.remove(clip_id);
                self.bookmark_sync.attempts.remove(clip_id);
                if let Some(idx) = self.bookmarks.iter().position(|m| m.id == clip_id) {
                    if self.bookmarks[idx].note.trim().is_empty() {
                        let removed = self.bookmarks.remove(idx);
                        self.clear_removed_clip_ui(&removed.id);
                        self.bookmark_sync.saved.records.remove(clip_id);
                    } else if let Some(record) = self.bookmark_sync.saved.records.get_mut(clip_id) {
                        record.remote_time = None;
                        record.baseline_title = None;
                        record.pending = false;
                        record.local_only = true;
                        record.seq += 1;
                    }
                    self.save_preferences();
                } else {
                    self.bookmark_sync.saved.records.remove(clip_id);
                }
            }
            Err(error) => {
                self.bookmark_sync_failed(clip_id.to_owned(), &error, tx);
            }
        }
    }

    fn bookmark_sync_failed(&mut self, key: String, error: &Error, tx: &mut Tx) {
        let kind = classify(error);
        let attempts = {
            let count = self.bookmark_sync.attempts.entry(key.clone()).or_insert(0);
            *count += 1;
            *count
        };
        let retryable = matches!(kind, FailureKind::Offline | FailureKind::Transient);
        let retry = (retryable && attempts < MAX_ATTEMPTS).then(|| {
            let due = tx.clock() + BACKOFF_SECONDS * 3f64.powi(attempts as i32 - 1);
            tx.wake_at(due);
            due
        });
        self.bookmark_sync.failed.insert(key, retry);
        let message = match kind {
            FailureKind::Unauthorized if attempts == 1 => {
                Some(crate::t!("toast.sign_in_reconnect"))
            }
            FailureKind::Transient | FailureKind::BadRequest | FailureKind::NotFound
                if attempts == 1 =>
            {
                Some(crate::t!("toast.clips_sync_failed"))
            }
            _ => None,
        };
        if let Some(message) = message {
            self.toast(message, tx);
        }
    }
}

#[cfg(test)]
#[path = "state_bookmarks_tests.rs"]
mod tests;
