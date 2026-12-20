use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use hobel::Tx;
use serde::{Deserialize, Serialize};

use super::{State, storage::background};
use crate::{api::Error, model::Book, sources::SourceKind};

/// Failed checks retry this many times, with growing delays, before they wait for a wake event.
const MAX_ATTEMPTS: u32 = 4;
const BACKOFF_SECONDS: f64 = 5.0;

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct SavedPositions {
    #[serde(default)]
    hidden: HashSet<String>,
    pub(super) disabled: bool,
    pub(super) last_book: Option<String>,
    pub(super) books: HashMap<String, Entry>,
    #[serde(default)]
    ebook_books: HashMap<String, EbookEntry>,
}

#[derive(Clone, Serialize, Deserialize)]
struct EbookEntry {
    location: Option<String>,
    progress: f64,
    finished: Option<bool>,
    ebook_only: bool,
    pending: bool,
    #[serde(default)]
    seq: u64,
}

#[cfg(any(test, target_os = "android"))]
impl SavedPositions {
    pub(super) fn saved_point(&self, id: &str) -> Option<(f64, bool)> {
        self.books
            .get(id)
            .map(|entry| (entry.local.seconds, entry.local.finished))
    }
}

/// One server book's progress: the device cursor, what the server last agreed to, and an
/// explicit finished mark that waits for its own acknowledgement.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Entry {
    pub(super) title: String,
    pub(super) duration: f64,
    pub(super) local: Point,
    pub(super) baseline: Point,
    pub(super) pending: bool,
    pub(super) mark: Option<bool>,
    /// Where the pending mark was made; later replay never moves it.
    #[serde(default)]
    mark_position: f64,
    /// Bumped by every explicit mark, so an old acknowledgement cannot retire a newer one.
    #[serde(default)]
    mark_seq: u64,
    /// Parent library item id (for podcast episodes) and optional episode id.
    #[serde(default)]
    remote_id: Option<String>,
    #[serde(default)]
    episode_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Point {
    pub(super) seconds: f64,
    pub(super) finished: bool,
}

impl Point {
    pub(super) fn from_book(book: &Book) -> Self {
        Self {
            seconds: book.position,
            finished: book.finished,
        }
    }

    pub(super) fn matches(self, other: Self) -> bool {
        (self.seconds - other.seconds).abs() < 1.0 && self.finished == other.finished
    }

    pub(super) fn apply(self, book: &mut Book) {
        book.position = self.seconds.clamp(0.0, book.duration);
        book.finished = self.finished;
    }
}

impl Entry {
    pub(super) fn new(book: &Book) -> Self {
        let local = Point::from_book(book);
        Self {
            title: book.title.clone(),
            duration: book.duration,
            local,
            baseline: local,
            pending: false,
            mark: None,
            mark_position: 0.0,
            mark_seq: 0,
            remote_id: book.remote_id.clone(),
            episode_id: book.episode_id.clone(),
        }
    }

    /// The point the pending mark asks the server to hold.
    pub(super) fn intent(&self) -> Option<Point> {
        self.mark.map(|finished| Point {
            seconds: self.mark_position,
            finished,
        })
    }

    /// A finished book played again; the cursor moves but is never uploaded as progress.
    fn replay(&self) -> bool {
        self.local.finished && !crate::model::reached_end(self.local.seconds, self.duration)
    }

    pub(super) fn refresh_pending(&mut self) {
        self.pending =
            self.mark.is_some() || (!self.local.matches(self.baseline) && !self.replay());
    }

    fn conflict(&self, remote: Point) -> bool {
        !remote.matches(self.baseline)
            && !remote.matches(self.local)
            && !self.intent().is_some_and(|intent| remote.matches(intent))
    }

    /// What the next upload carries: the explicit mark at its own position, else the cursor.
    fn payload(&self) -> Sent {
        match self.intent() {
            Some(point) => Sent {
                point,
                mark: self.mark,
                seq: self.mark_seq,
            },
            None => Sent {
                point: self.local,
                mark: None,
                seq: self.mark_seq,
            },
        }
    }
}

/// An upload in flight, kept to match its acknowledgement.
#[derive(Clone, Copy)]
struct Sent {
    point: Point,
    mark: Option<bool>,
    seq: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FailureKind {
    Offline,
    Unauthorized,
    Transient,
    Invalid,
}

fn classify(error: &Error) -> FailureKind {
    match error {
        Error::Offline => FailureKind::Offline,
        Error::Http(401 | 403) => FailureKind::Unauthorized,
        Error::InvalidResponse | Error::InvalidAddress => FailureKind::Invalid,
        _ => FailureKind::Transient,
    }
}

#[derive(Default)]
pub(super) struct ProgressSync {
    pub(super) saved: SavedPositions,
    pub(super) last: Option<(String, i64, f64)>,
    checks: VecDeque<String>,
    /// Sources with a request in flight; each account is served one request at a time.
    pub(super) busy: HashSet<String>,
    /// Books waiting out a failure: until the time given, or for a wake event when `None`.
    failed: HashMap<String, Option<f64>>,
    attempts: HashMap<String, u32>,
    pub(super) last_sent: HashMap<String, Point>,
    pub(super) prompts: VecDeque<PositionPrompt>,
    play: Option<(String, Option<f64>)>,
    generation: u64,
}

#[derive(Debug, PartialEq, Eq)]
enum ProgressJob {
    Audio(String),
    Ebook(String),
}

pub(crate) struct PositionPrompt {
    pub(super) id: String,
    pub title: String,
    pub device: Option<String>,
    /// Where this device continues if the user stays: the pending chapter jump, the playing
    /// position or the saved one.
    pub local: f64,
    pub local_finished: bool,
    pub remote: f64,
    pub remote_finished: bool,
    resume: bool,
}

fn source_of(id: &str) -> Option<&str> {
    id.split_once(':').map(|(source, _)| source)
}

impl State {
    pub fn progress_sync_enabled(&self) -> bool {
        !self.progress.saved.disabled
    }

    /// Server positions of `source_id` that no server has acknowledged yet.
    pub(crate) fn unsent_positions(&self, source_id: &str) -> usize {
        let prefix = format!("{source_id}:");
        let counted: HashSet<&str> = self
            .progress
            .saved
            .books
            .iter()
            .filter(|(id, entry)| {
                id.starts_with(&prefix) && (entry.pending || entry.mark.is_some())
            })
            .map(|(id, _)| id.as_str())
            .chain(
                self.progress
                    .saved
                    .ebook_books
                    .iter()
                    .filter(|(id, e)| id.starts_with(&prefix) && e.pending)
                    .map(|(id, _)| id.as_str()),
            )
            .collect();
        counted.len() + self.unsent_sessions_for_source(source_id, &counted)
    }

    pub fn set_progress_sync(&mut self, enabled: bool, _tx: &mut Tx) {
        if enabled == self.progress_sync_enabled() {
            return;
        }
        self.progress.saved.disabled = !enabled;
        self.progress.generation += 1;
        self.progress.busy.clear();
        self.progress.last = None;
        self.progress.checks.clear();
        self.progress.failed.clear();
        self.progress.attempts.clear();
        self.progress.prompts.clear();
        self.progress.last_sent.clear();
        self.progress.play = None;
        for entry in self.progress.saved.books.values_mut() {
            entry.pending = false;
            entry.mark = None;
        }
        for entry in self.progress.saved.ebook_books.values_mut() {
            entry.pending = false;
        }
        if !enabled {
            self.disable_session_sync();
        }
        self.mark_prefs_dirty();
        self.flush_storage();
        if enabled {
            self.flush_sessions();
            self.check_current_position();
        }
        self.sync_event_subscriptions(_tx);
    }

    pub fn hidden_from_continue(&self, id: &str) -> bool {
        self.progress.saved.hidden.contains(id)
    }

    pub fn toggle_continue_visibility(&mut self, id: &str) {
        if !self.progress.saved.hidden.remove(id) {
            self.progress.saved.hidden.insert(id.to_owned());
        }
        self.active_dialog = None;
        self.save_preferences();
    }

    pub fn reset_progress(&mut self, id: &str, tx: &mut Tx) {
        if self.is_loaded(id) {
            self.player.pause();
        }
        self.mark_finished(vec![id.to_owned()], false, tx);
        self.toast(crate::t!("toast.reset"), tx);
    }

    pub(super) fn forget_positions(&mut self, source: &str) {
        let prefix = format!("{source}:");
        self.progress
            .saved
            .hidden
            .retain(|id| !id.starts_with(&prefix));
        self.progress
            .saved
            .books
            .retain(|id, _| !id.starts_with(&prefix));
        self.progress
            .saved
            .ebook_books
            .retain(|id, _| !id.starts_with(&prefix));
        self.progress.checks.retain(|id| !id.starts_with(&prefix));
        self.progress
            .failed
            .retain(|id, _| !id.starts_with(&prefix));
        self.progress
            .attempts
            .retain(|id, _| !id.starts_with(&prefix));
        self.progress
            .prompts
            .retain(|prompt| !prompt.id.starts_with(&prefix));
        self.progress
            .last_sent
            .retain(|id, _| !id.starts_with(&prefix));
        if self
            .progress
            .play
            .as_ref()
            .is_some_and(|(id, _)| id.starts_with(&prefix))
        {
            self.progress.play = None;
        }
        if self
            .progress
            .saved
            .last_book
            .as_ref()
            .is_some_and(|id| id.starts_with(&prefix))
        {
            self.progress.saved.last_book = None;
        }
        self.pump_progress();
    }

    pub(super) fn restore_position(&self, book: &mut Book) {
        if let Some(entry) = self.progress.saved.books.get(&book.id) {
            entry.local.apply(book);
        } else if !self.progress_sync_enabled() {
            book.position = 0.0;
            book.finished = false;
        }
        if let Some(eb) = self.progress.saved.ebook_books.get(&book.id)
            && (eb.pending || eb.progress > 0.0 || eb.location.is_some())
        {
            book.ebook_location.clone_from(&eb.location);
            book.ebook_progress = eb.progress.clamp(0.0, 1.0);
            if book.ebook_only
                && let Some(fin) = eb.finished
            {
                book.finished = fin;
            }
        } else if !self.progress_sync_enabled() {
            book.ebook_location = None;
            book.ebook_progress = 0.0;
            if book.ebook_only {
                book.finished = false;
            }
        }
    }

    pub(crate) fn has_pending_ebook_sync(&self, server_book_id: &str) -> bool {
        self.progress
            .saved
            .ebook_books
            .get(server_book_id)
            .is_some_and(|entry| entry.pending)
    }

    pub(crate) fn apply_ebook_book_fields(
        &mut self,
        id: &str,
        location: Option<String>,
        progress: f64,
        finished_override: Option<bool>,
        update_timestamp: bool,
    ) {
        let clamped = progress.clamp(0.0, 1.0);
        let now_ms = if update_timestamp {
            crate::model::now_ms()
        } else {
            0
        };
        let library = self.library_id(id).to_owned();
        let apply = |book: &mut Book| {
            book.ebook_location.clone_from(&location);
            book.ebook_progress = clamped;
            if now_ms > 0 {
                book.last_read_at = now_ms;
            }
            if book.ebook_only
                && let Some(fin) = finished_override
            {
                book.finished = fin;
            }
        };
        if let Some(slot) = source_of(id)
            .and_then(|source| self.source_books.get_mut(source))
            .and_then(|books| books.iter_mut().find(|book| book.id == id))
        {
            apply(slot);
        }
        if library != id
            && let Some(copy) = self.server_copies.get_mut(&library)
        {
            apply(copy);
            if let Some(slot) = self
                .source_books
                .get_mut(&copy.source_id)
                .and_then(|books| books.iter_mut().find(|book| book.id == copy.id))
            {
                apply(slot);
            }
        }
        for key in [id, library.as_str()] {
            if let Some(&idx) = self.book_index.get(key)
                && let Some(book) = Arc::make_mut(&mut self.books).get_mut(idx)
                && book.id == key
            {
                apply(book);
            } else if let Some(book) = Arc::make_mut(&mut self.books)
                .iter_mut()
                .find(|book| book.id == key)
            {
                apply(book);
            }
            if let Some(detail) = self.detail_cache.get_mut(key) {
                apply(detail);
            }
        }
    }

    pub fn record_ebook_progress(
        &mut self,
        id: &str,
        location: Option<String>,
        progress: f64,
        finished_override: Option<bool>,
    ) {
        let Some(mut book) = self.book(id).cloned() else {
            return;
        };
        let clamped = progress.clamp(0.0, 1.0);
        self.apply_ebook_book_fields(id, location.clone(), clamped, finished_override, true);
        if book.source_kind == SourceKind::Local {
            self.record_local_ebook_progress(id, location.clone(), clamped, finished_override);
            let Some(copy) = self.server_copies.get(id).cloned() else {
                return;
            };
            book = copy;
        }
        if book.source_kind == SourceKind::Server {
            let sync = self.progress_sync_enabled() && self.source_allows_sync(&book.source_id);
            let entry = self
                .progress
                .saved
                .ebook_books
                .entry(book.id.clone())
                .or_insert_with(|| EbookEntry {
                    location: None,
                    progress: 0.0,
                    finished: None,
                    ebook_only: book.ebook_only,
                    pending: false,
                    seq: 0,
                });
            entry.location = location;
            entry.progress = clamped;
            entry.ebook_only = book.ebook_only;
            if book.ebook_only
                && let Some(fin) = finished_override
            {
                entry.finished = Some(fin);
            }
            entry.pending = sync;
            entry.seq += 1;
            self.progress.failed.remove(&book.id);
            self.progress.attempts.remove(&book.id);
            self.save_preferences();
            self.pump_progress();
        }
    }

    /// Writes one authoritative point to every copy a screen can read: the source row a
    /// rebuild starts from, the visible book, its details and the local twin.
    pub(super) fn apply_point(&mut self, id: &str, point: Point) {
        self.apply_point_timestamp(id, point, 0);
    }

    pub(super) fn apply_point_timestamp(&mut self, id: &str, point: Point, updated_at: u64) {
        let library = self.library_id(id).to_owned();
        if let Some(slot) = source_of(id)
            .and_then(|source| self.source_books.get_mut(source))
            .and_then(|books| books.iter_mut().find(|book| book.id == id))
        {
            point.apply(slot);
            if updated_at > 0 {
                slot.last_listened_at = updated_at;
            }
        }
        if library != id {
            if let Some(copy) = self.server_copies.get_mut(&library) {
                point.apply(copy);
                if updated_at > 0 {
                    copy.last_listened_at = updated_at;
                }
            }
            self.record_local_progress(&library, point.seconds, point.finished);
        }
        for key in [id, library.as_str()] {
            if let Some(&idx) = self.book_index.get(key) {
                let book = &mut Arc::make_mut(&mut self.books)[idx];
                point.apply(book);
                if updated_at > 0 {
                    book.last_listened_at = updated_at;
                }
            }
            if let Some(detail) = self.detail_cache.get_mut(key) {
                point.apply(detail);
                if updated_at > 0 {
                    detail.last_listened_at = updated_at;
                }
            }
        }
    }

    /// Keeps the source row of the playing book as fresh as the visible copies, so a rebuild
    /// triggered by another source or a rescan cannot restore an older position.
    pub(super) fn write_through_position(
        &mut self,
        book: &str,
        source: &str,
        position: f64,
        reached: bool,
    ) {
        if let Some(slot) = self
            .source_books
            .get_mut(source)
            .and_then(|books| books.iter_mut().find(|candidate| candidate.id == book))
        {
            slot.position = position;
            slot.finished |= reached;
        }
    }

    pub(super) fn sync_explicit_progress(&mut self, id: String, position: f64, finished: bool) {
        let Some(mut book) = self.book(&id).cloned() else {
            return;
        };
        if !finished && self.is_loaded(&id) {
            self.player.seek(position);
            self.progress.last = None;
        }
        if book.source_kind == SourceKind::Local {
            self.record_local_progress(&id, position, finished);
            let Some(copy) = self.server_copies.get(&id) else {
                return;
            };
            book = copy.clone();
        }
        if book.source_kind == SourceKind::Server {
            let point = Point {
                seconds: position.min(book.duration),
                finished,
            };
            self.apply_point(&book.id, point);
            self.store_point(&book, point, Some(finished));
        }
    }

    pub(super) fn sync_progress(&mut self, now: f64, force: bool) {
        let Some(book) = self.player.book() else {
            return;
        };
        if book.source_kind == SourceKind::Demo || book.source_id.starts_with("public-") {
            return;
        }
        let position = self.player.position();
        let local = (book.source_kind == SourceKind::Local
            && !self.server_copies.contains_key(&book.id))
            || !self.progress_sync_enabled();
        let interval = if local { 5.0 } else { 15.0 };
        if !force
            && self
                .progress
                .last
                .as_ref()
                .is_some_and(|(id, second, time)| {
                    id == &book.id && (*second == position.floor() as i64 || now - time < interval)
                })
        {
            return;
        }
        let book = book.clone();
        if now.is_finite() {
            self.progress.last = Some((book.id.clone(), position.floor() as i64, now));
        }
        self.update_book_position();
        let finished = self.is_finished(&book.id);
        if book.source_kind == SourceKind::Local {
            self.record_local_progress(&book.id, position, finished);
        }
        let server = self.server_copies.get(&book.id).cloned().unwrap_or(book);
        if server.source_kind == SourceKind::Server {
            let book = server;
            if self.progress.saved.last_book.as_ref() != Some(&book.id) {
                self.progress.saved.last_book = Some(book.id.clone());
                self.mark_last_book_dirty();
            }
            self.store_point(
                &book,
                Point {
                    seconds: position,
                    finished,
                },
                None,
            );
        }
    }

    fn store_point(&mut self, book: &Book, point: Point, mark: Option<bool>) {
        let enabled = self.progress_sync_enabled();
        let mut inserted = false;
        let entry = self
            .progress
            .saved
            .books
            .entry(book.id.clone())
            .or_insert_with(|| {
                inserted = true;
                Entry::new(book)
            });
        let mut changed =
            (inserted && (point.seconds > 0.0 || point.finished)) || entry.local != point;
        entry.local = point;
        if !self
            .progress
            .play
            .as_ref()
            .is_some_and(|(id, at)| id == &book.id && at.is_some())
            && let Some(prompt) = self.progress.prompts.iter_mut().find(|p| p.id == book.id)
        {
            prompt.local = point.seconds;
            prompt.local_finished = point.finished;
        }
        if enabled {
            if let Some(finished) = mark {
                entry.mark = Some(finished);
                entry.mark_position = point.seconds;
                entry.mark_seq += 1;
                changed = true;
            }
            let was_pending = entry.pending;
            entry.refresh_pending();
            changed |= entry.pending != was_pending;
        }
        if changed {
            self.mark_server_progress_dirty(&book.id);
            self.save_progress_snapshot();
        }
        self.pump_progress();
    }

    pub(super) fn check_current_position(&mut self) {
        let book = self.player.book().or_else(|| {
            self.progress
                .saved
                .last_book
                .as_ref()
                .and_then(|id| self.book(id))
        });
        if let Some(book) = book.cloned() {
            self.request_position(&book);
        }
    }

    pub(super) fn check_before_play(&mut self, id: &str, at: Option<f64>) -> bool {
        self.progress.play = None;
        let Some(book) = self.book(id).cloned() else {
            return false;
        };
        if !self.request_position(&book) {
            return false;
        }
        self.progress.play = Some((
            self.server_copies.get(&book.id).unwrap_or(&book).id.clone(),
            at,
        ));
        true
    }

    fn request_position(&mut self, book: &Book) -> bool {
        let book = self.server_copies.get(&book.id).unwrap_or(book);
        if book.source_kind != SourceKind::Server
            || !self.progress_sync_enabled()
            || !self.source_allows_sync(&book.source_id)
            || !self.network_status.online()
            || self.handle.is_none()
            || self.client_for(&book.source_id).is_none()
        {
            return false;
        }
        self.progress
            .saved
            .books
            .entry(book.id.clone())
            .or_insert_with(|| Entry::new(book));
        self.progress.checks.retain(|id| id != &book.id);
        self.progress.checks.push_front(book.id.clone());
        self.progress.failed.remove(&book.id);
        self.progress.attempts.remove(&book.id);
        self.pump_progress();
        true
    }

    /// Retries everything that failed; called when something may have changed: connectivity,
    /// a refresh, a re-enabled source.
    pub(super) fn flush_progress(&mut self) {
        self.progress.failed.clear();
        self.progress.attempts.clear();
        self.flush_sessions();
        self.pump_progress();
    }

    /// Releases failures whose backoff has run out.
    pub(super) fn poll_progress(&mut self, now: f64) {
        if self.progress.failed.is_empty() {
            return;
        }
        let before = self.progress.failed.len();
        self.progress
            .failed
            .retain(|_, retry| !retry.is_some_and(|due| due <= now));
        if self.progress.failed.len() != before {
            self.pump_progress();
        }
    }

    /// The next book to talk to: queued checks first, then unsent positions. A book waits
    /// while its account has a request in flight, while its conflict prompt is open or while
    /// it sits out a failure.
    fn next_progress_job(&mut self) -> Option<ProgressJob> {
        let progress = &self.progress;
        let sessions_busy = &self.sessions.busy;
        let blocked = |id: &str| {
            source_of(id).is_none_or(|source| {
                !self.source_allows_sync(source)
                    || progress.busy.contains(source)
                    || sessions_busy.contains(source)
            }) || progress.prompts.iter().any(|prompt| prompt.id == id)
                || progress.failed.contains_key(id)
        };
        if let Some(index) = progress.checks.iter().position(|id| !blocked(id)) {
            return self.progress.checks.remove(index).map(ProgressJob::Audio);
        }
        progress
            .saved
            .books
            .iter()
            .find(|(id, entry)| {
                entry.pending && !blocked(id) && !self.session_owns_progress_upload(id)
            })
            .map(|(id, _)| ProgressJob::Audio(id.clone()))
            .or_else(|| {
                progress
                    .saved
                    .ebook_books
                    .iter()
                    .find(|(id, e)| e.pending && !blocked(id))
                    .map(|(id, _)| ProgressJob::Ebook(id.clone()))
            })
    }

    pub(super) fn pump_progress(&mut self) {
        if !self.progress_sync_enabled()
            || !self.network_status.online()
            || self.ui_dispatcher().is_none()
        {
            return;
        }
        while let Some(job) = self.next_progress_job() {
            match job {
                ProgressJob::Audio(id) => self.start_progress_job(id),
                ProgressJob::Ebook(id) => self.start_ebook_progress_job(id),
            }
        }
    }

    fn start_ebook_progress_job(&mut self, id: String) {
        let Some(handle) = self.ui_dispatcher() else {
            return;
        };
        let Some((source, remote_id)) = id.split_once(':') else {
            self.progress.failed.insert(id, None);
            return;
        };
        let (source, remote_id) = (source.to_owned(), remote_id.to_owned());
        let Some(client) = self.client_for(&source).filter(|_| {
            self.server_sources
                .iter()
                .any(|s| s.id == source && s.enabled)
        }) else {
            self.progress.failed.insert(id, None);
            return;
        };
        let Some(snapshot) = self.progress.saved.ebook_books.get(&id).cloned() else {
            return;
        };
        let generation = self.progress.generation;
        self.progress.busy.insert(source.clone());
        let release = source.clone();
        let job_id = id.clone();
        let sent_seq = snapshot.seq;
        let finished = if snapshot.ebook_only {
            snapshot.finished
        } else {
            None
        };
        if !background("ebook-progress", async move {
            let result = client
                .sync_ebook_progress(
                    &remote_id,
                    snapshot.location.as_deref(),
                    snapshot.progress,
                    finished,
                )
                .await;
            handle.update_if(move |state, tx| {
                if generation != state.progress.generation {
                    return false;
                }
                state.progress.busy.remove(&source);
                if let Some(current) = state.progress.saved.ebook_books.get_mut(&job_id) {
                    match result {
                        Ok(()) => {
                            if current.seq == sent_seq {
                                current.pending = false;
                            }
                            state.progress.attempts.remove(&job_id);
                            state.save_preferences();
                        }
                        Err(error) => {
                            state.progress_failed(&job_id, &error, true, tx);
                        }
                    }
                }
                state.pump_progress();
                state.pump_sessions();
                true
            });
        }) {
            self.progress.busy.remove(&release);
            self.progress.failed.insert(id, None);
        }
    }
    fn start_progress_job(&mut self, id: String) {
        let Some(handle) = self.ui_dispatcher() else {
            return;
        };
        let Some((source, rest)) = id.split_once(':') else {
            self.progress.failed.insert(id, None);
            return;
        };
        let source = source.to_owned();
        let Some(client) = self.client_for(&source).filter(|_| {
            self.server_sources
                .iter()
                .any(|s| s.id == source && s.enabled)
        }) else {
            self.progress.failed.insert(id, None);
            return;
        };
        let Some(snapshot) = self.progress.saved.books.get(&id).cloned() else {
            return;
        };
        let (remote_id, episode_id) = entry_target(&snapshot, rest);
        let generation = self.progress.generation;
        self.progress.busy.insert(source.clone());
        let release = source.clone();
        let job_id = id.clone();
        if !background("compare-progress", async move {
            let mut device = None;
            let res = match &episode_id {
                Some(ep_id) => client.read_episode_position(&remote_id, ep_id).await,
                None => client.read_position(&remote_id).await,
            };
            let result = match res {
                Ok((seconds, finished, updated)) => {
                    let remote = Point {
                        seconds: seconds.clamp(0.0, snapshot.duration),
                        finished: finished || crate::model::reached_end(seconds, snapshot.duration),
                    };
                    if snapshot.conflict(remote) && updated != 0 {
                        device = match &episode_id {
                            Some(ep_id) => {
                                client
                                    .episode_listening_device(&remote_id, ep_id, seconds, updated)
                                    .await
                            }
                            None => client.listening_device(&remote_id, seconds, updated).await,
                        };
                    }
                    Ok((remote, device))
                }
                Err(error) => Err(error),
            };
            handle.update_if(move |state, tx| {
                if generation != state.progress.generation {
                    return false;
                }
                state.progress.busy.remove(&source);
                state.checked(job_id, result, tx);
                state.pump_progress();
                state.pump_sessions();
                true
            });
        }) {
            self.progress.busy.remove(&release);
            self.progress.failed.insert(id, None);
        }
    }

    /// A server's answer to a position check.
    fn checked(&mut self, id: String, result: Result<(Point, Option<String>), Error>, tx: &mut Tx) {
        if !self.progress.saved.books.contains_key(&id) {
            return;
        }
        match result {
            Ok((remote, device)) => {
                self.progress.attempts.remove(&id);
                self.compare_position(id, remote, device, tx);
            }
            Err(error) => {
                self.progress_failed(&id, &error, false, tx);
                self.finish_check(&id, tx);
            }
        }
    }

    /// Books a failed check or upload for a bounded retry and says what the user needs to
    /// know: playback going on unchecked, a sign-in that expired, an upload that is stuck.
    fn progress_failed(&mut self, id: &str, error: &Error, upload: bool, tx: &mut Tx) {
        let kind = classify(error);
        let attempts = {
            let count = self.progress.attempts.entry(id.to_owned()).or_insert(0);
            *count += 1;
            *count
        };
        let retry = (kind != FailureKind::Unauthorized && attempts < MAX_ATTEMPTS).then(|| {
            let due = tx.clock() + BACKOFF_SECONDS * 3f64.powi(attempts as i32 - 1);
            tx.wake_at(due);
            due
        });
        self.progress.failed.insert(id.to_owned(), retry);
        if kind == FailureKind::Unauthorized
            && *error == crate::api::status_error(401)
            && let Some(source) = source_of(id)
        {
            self.expire_server_session(source);
        }
        let unchecked = !upload
            && self
                .progress
                .play
                .as_ref()
                .is_some_and(|(target, _)| target == id);
        let message = match kind {
            FailureKind::Unauthorized if unchecked || (upload && attempts == 1) => {
                Some(crate::t!("toast.sign_in_reconnect"))
            }
            FailureKind::Transient | FailureKind::Invalid if unchecked => {
                Some(crate::t!("toast.progress_check_failed"))
            }
            FailureKind::Transient | FailureKind::Invalid if upload && attempts == 1 => {
                Some(crate::t!("toast.progress_save_failed"))
            }
            _ => None,
        };
        if let Some(message) = message {
            self.toast(message, tx);
        }
    }

    pub(super) fn compare_position(
        &mut self,
        id: String,
        remote: Point,
        device: Option<String>,
        tx: &mut Tx,
    ) {
        let entry = &self.progress.saved.books[&id];
        if entry.conflict(remote) {
            let loaded = self.is_loaded(&id);
            let target = self
                .progress
                .play
                .as_ref()
                .filter(|(target, _)| target == &id)
                .and_then(|(_, at)| *at);
            let local = target.unwrap_or(if loaded {
                self.player.position()
            } else {
                entry.local.seconds
            });
            let resume = loaded && self.player.is_playing();
            let prompt = PositionPrompt {
                id: id.clone(),
                title: entry.title.clone(),
                device,
                local,
                local_finished: entry.local.finished,
                remote: remote.seconds,
                remote_finished: remote.finished,
                resume,
            };
            if resume {
                self.player.pause();
            }
            self.progress.prompts.retain(|queued| queued.id != id);
            self.progress.prompts.push_back(prompt);
            return;
        }
        let entry = self
            .progress
            .saved
            .books
            .get_mut(&id)
            .expect("checked entry exists");
        let applied = entry.intent().is_some_and(|intent| remote.matches(intent));
        let send = if entry.mark.is_some() {
            !applied
        } else {
            entry.pending && !remote.matches(entry.local)
        };
        if send {
            // A live session owns writes, but resume must still read the other device's position.
            if !self.session_owns_progress_upload(&id) {
                self.send_position(id.clone());
            }
        } else {
            entry.baseline = remote;
            if applied {
                entry.mark = None;
            }
            entry.refresh_pending();
            self.save_preferences();
        }
        self.finish_check(&id, tx);
    }

    fn send_position(&mut self, id: String) {
        let Some((source, rest)) = id.split_once(':') else {
            return;
        };
        let source = source.to_owned();
        let (Some(handle), Some(client)) = (self.ui_dispatcher(), self.client_for(&source)) else {
            return;
        };
        let entry = self.progress.saved.books[&id].clone();
        let (remote_id, episode_id) = entry_target(&entry, rest);
        let sent = entry.payload();
        let generation = self.progress.generation;
        self.progress.busy.insert(source.clone());
        self.progress.last_sent.insert(id.clone(), sent.point);
        let release = source.clone();
        let job_id = id.clone();
        if !background("progress", async move {
            let result = match &episode_id {
                Some(ep_id) => {
                    client
                        .sync_episode_progress(
                            &remote_id,
                            ep_id,
                            sent.point.seconds,
                            entry.duration,
                            sent.mark,
                        )
                        .await
                }
                None => {
                    client
                        .sync_progress(&remote_id, sent.point.seconds, entry.duration, sent.mark)
                        .await
                }
            };
            handle.update_if(move |state, tx| {
                if generation != state.progress.generation {
                    return false;
                }
                state.progress.busy.remove(&source);
                state.sent(job_id, sent, result, tx);
                state.pump_progress();
                state.pump_sessions();
                true
            });
        }) {
            self.progress.busy.remove(&release);
            self.progress.failed.insert(id, None);
        }
    }

    /// A server's answer to an upload. Only the acknowledged intent is retired.
    fn sent(&mut self, id: String, sent: Sent, result: Result<(), Error>, tx: &mut Tx) {
        let Some(current) = self.progress.saved.books.get_mut(&id) else {
            return;
        };
        match result {
            Ok(()) => {
                current.baseline = sent.point;
                if sent.mark.is_some() && current.mark_seq == sent.seq {
                    current.mark = None;
                }
                current.refresh_pending();
                self.progress.attempts.remove(&id);
                self.progress.last_sent.remove(&id);
                self.save_preferences();
            }
            Err(error) => self.progress_failed(&id, &error, true, tx),
        }
    }

    fn finish_check(&mut self, id: &str, tx: &mut Tx) {
        if self
            .progress
            .play
            .as_ref()
            .is_some_and(|(target, _)| target == id)
            && let Some((id, at)) = self.progress.play.take()
        {
            if self.is_loaded(&id) && at.is_none() && self.player.error.is_none() {
                self.resume_checked(tx);
            } else {
                let visible = self.library_id(&id).to_owned();
                self.play_checked(&visible, at, tx);
            }
        }
    }

    /// The conflict to ask about, once the library is on screen to show it.
    pub(crate) fn position_prompt(&self) -> Option<&PositionPrompt> {
        self.is_library_ready()
            .then(|| self.progress.prompts.front())
            .flatten()
    }

    pub(crate) fn dismiss_position(&mut self) {
        if !self.is_library_ready() {
            return;
        }
        if let Some(prompt) = self.progress.prompts.pop_front() {
            if self
                .progress
                .play
                .as_ref()
                .is_some_and(|(target, _)| target == &prompt.id)
            {
                self.progress.play = None;
            }
            self.progress.failed.insert(prompt.id, None);
        }
        self.pump_progress();
    }

    pub(crate) fn resolve_position(&mut self, use_remote: bool, tx: &mut Tx) {
        if !self.is_library_ready() {
            return;
        }
        let Some(prompt) = self.progress.prompts.pop_front() else {
            return;
        };
        let id = prompt.id.clone();
        let Some(entry) = self.progress.saved.books.get_mut(&id) else {
            return;
        };
        let remote = Point {
            seconds: prompt.remote,
            finished: prompt.remote_finished,
        };
        entry.baseline = remote;
        if use_remote {
            entry.local = remote;
            entry.mark = None;
        } else {
            entry.local = Point {
                seconds: prompt.local,
                finished: prompt.local_finished,
            };
            if prompt.local_finished != remote.finished {
                entry.mark = Some(prompt.local_finished);
                entry.mark_position = if prompt.local_finished {
                    entry.duration
                } else {
                    prompt.local
                };
                entry.mark_seq += 1;
            }
        }
        entry.pending = !use_remote && (entry.mark.is_some() || !entry.local.matches(remote));
        let point = entry.local;
        self.resolve_session_position(&id, point.seconds);
        self.save_preferences();
        if use_remote && self.is_loaded(&id) {
            self.player.seek(point.seconds);
        }
        self.apply_point(&id, point);
        if let Some((target, at)) = &mut self.progress.play
            && target == &id
            && use_remote
        {
            *at = Some(point.seconds);
        }
        if prompt.resume && self.is_loaded(&id) && self.progress.play.is_none() {
            self.resume_checked(tx);
        }
        self.finish_check(&id, tx);
        self.pump_progress();
        self.pump_sessions();
    }

    pub(super) fn progress_blocks_session_override(&self, id: &str) -> bool {
        self.progress
            .saved
            .books
            .get(id)
            .is_some_and(|entry| entry.mark.is_some() || entry.local.finished)
    }

    pub(super) fn replay_safe_server_time(&self, id: &str, duration: f64) -> f64 {
        if let Some(entry) = self.progress.saved.books.get(id) {
            if entry.mark == Some(true) {
                return entry.mark_position.clamp(0.0, duration.max(0.0));
            }
            if entry.baseline.finished {
                return entry.baseline.seconds.clamp(0.0, duration.max(0.0));
            }
        }
        duration.max(0.0)
    }

    pub(super) fn acknowledge_session_progress(&mut self, id: &str, seconds: f64) {
        let Some(entry) = self.progress.saved.books.get_mut(id) else {
            return;
        };
        if entry.mark.is_some() || entry.replay() {
            return;
        }
        entry.baseline.seconds = seconds.clamp(0.0, entry.duration.max(0.0));
        entry.refresh_pending();
        self.save_preferences();
    }
}

fn entry_target(entry: &Entry, rest: &str) -> (String, Option<String>) {
    match (&entry.remote_id, &entry.episode_id) {
        (Some(remote), episode) => (remote.clone(), episode.clone()),
        _ => match rest.split_once(':') {
            Some((remote, episode)) => (remote.to_owned(), Some(episode.to_owned())),
            None => (rest.to_owned(), None),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hobel::test::{By, TestApp};

    fn setup() -> (State, Book) {
        let mut state = State::default();
        state.use_demo();
        let mut book = crate::model::demo_books().remove(0);
        book.id = "srv-1:item".into();
        book.source_id = "srv-1".into();
        book.source_kind = SourceKind::Server;
        book.finished = false;
        book.position = 30.0;
        state.books = Arc::new(vec![book.clone()]);
        state.rebuild_book_index();
        state.player.load_demo(book.clone(), 0.0, false);
        (state, book)
    }

    #[test]
    fn close_keeps_latest_unsent_position_and_original_baseline() {
        let (mut state, mut book) = setup();
        state.player.seek(41.0);
        state.sync_progress(1.0, true);
        state.player.seek(49.0);
        state.on_close();
        let saved = serde_json::to_vec(&state.progress.saved).unwrap();
        let mut restarted = State::default();
        restarted.progress.saved = serde_json::from_slice(&saved).unwrap();
        restarted.restore_position(&mut book);
        assert_eq!(book.position, 49.0);
        let entry = &restarted.progress.saved.books[&book.id];
        assert!(entry.pending);
        assert!(!entry.conflict(Point {
            seconds: 30.0,
            finished: false
        }));
        assert!(!entry.conflict(Point {
            seconds: 49.0,
            finished: false
        }));
        assert!(entry.conflict(Point {
            seconds: 20.0,
            finished: false
        }));
    }

    #[test]
    fn local_only_cancels_uploads_and_ignores_server_refresh() {
        let (mut state, mut book) = setup();
        state.player.seek(70.0);
        state.sync_progress(1.0, true);
        let mut app = TestApp::phone(state, crate::spec().view);
        app.runtime_mut().update(|s, tx| {
            s.set_progress_sync(false, tx);
            s.player.seek(95.0);
            s.on_visibility(false);
        });
        let state = app.state();
        book.position = 300.0;
        book.finished = true;
        state.restore_position(&mut book);
        assert_eq!(book.position, 95.0);
        assert!(!book.finished);
        assert!(!state.progress.saved.books[&book.id].pending);
    }

    #[test]
    fn resume_waits_for_choice_even_when_other_device_is_behind() {
        for remote in [true, false] {
            let (mut state, book) = setup();
            state.player.seek(90.0);
            state.sync_progress(1.0, true);
            let mut app = TestApp::phone(state, crate::spec().view);
            app.runtime_mut().update(move |s, tx| {
                s.compare_position(
                    book.id.clone(),
                    Point {
                        seconds: 20.0,
                        finished: false,
                    },
                    Some("Tablet".into()),
                    tx,
                );
            });
            assert_eq!(app.state().player.position(), 90.0);
            app.advance(0.4);
            app.click(By::key(if remote {
                "position-use-remote"
            } else {
                "position-use-local"
            }));
            assert!(app.state().position_prompt().is_none());
            assert_eq!(
                app.state().player.position(),
                if remote { 20.0 } else { 90.0 }
            );
            assert_eq!(
                app.state().progress.saved.books["srv-1:item"].pending,
                !remote
            );
        }
    }

    fn server_library() -> (State, Book) {
        let (mut state, book) = setup();
        state
            .server_sources
            .push(crate::sources::ServerSourceConfig {
                id: "srv-1".into(),
                name: "ABS".into(),
                server: "http://abs".into(),
                username: "kid".into(),
                library_id: None,
                library_name: None,
                media_type: "book".into(),
                enabled: true,
                auth_kind: crate::sources::ServerAuthKind::Password,
                user_context: None,
            });
        state
            .source_books
            .insert("srv-1".into(), vec![book.clone()]);
        state.rebuild_merged_catalog();
        (state, book)
    }

    #[test]
    fn hiding_survives_restart_and_reset_obeys_sync_choice() {
        for enabled in [false, true] {
            let (mut state, book) = server_library();
            state.player.seek(20.0);
            state.sync_progress(1.0, true);
            state.update_book_position();
            assert_eq!(state.continue_listening(), vec![0]);
            state.toggle_continue_visibility(&book.id);
            state.progress.saved =
                serde_json::from_slice(&serde_json::to_vec(&state.progress.saved).unwrap())
                    .unwrap();
            assert!(state.continue_listening().is_empty());
            assert_eq!(state.book(&book.id).unwrap().position, 20.0);
            state.toggle_continue_visibility(&book.id);
            assert_eq!(state.continue_listening(), vec![0]);
            let mut app = TestApp::phone(state, crate::spec().view);
            let id = book.id.clone();
            app.runtime_mut().update(move |s, tx| {
                s.set_progress_sync(enabled, tx);
                s.reset_progress(&id, tx);
                s.rebuild_merged_catalog();
            });
            let entry = &app.state().progress.saved.books[&book.id];
            assert_eq!(entry.local.seconds, 0.0);
            assert_eq!(entry.mark, enabled.then_some(false));
            assert!(app.state().continue_listening().is_empty());
        }
    }

    fn prompt_for(id: &str) -> PositionPrompt {
        PositionPrompt {
            id: id.into(),
            title: "Book".into(),
            device: None,
            local: 10.0,
            local_finished: false,
            remote: 50.0,
            remote_finished: false,
            resume: false,
        }
    }

    #[test]
    fn unfinishing_the_loaded_book_survives_ticks_and_rebuilds() {
        let (mut state, book) = server_library();
        state.player.seek(book.duration - 10.0);
        state.sync_progress(1.0, true);
        assert!(state.is_finished(&book.id));
        let mut app = TestApp::phone(state, crate::spec().view);
        let id = book.id.clone();
        app.runtime_mut()
            .update(move |s, tx| s.mark_finished(vec![id], false, tx));
        app.runtime_mut().update(|s, tx| {
            s.rebuild_merged_catalog();
            s.playback_changed(tx);
            s.rebuild_merged_catalog();
        });
        let state = app.state();
        assert_eq!(state.player.position(), 0.0);
        assert!(!state.is_finished(&book.id));
        assert_eq!(state.book(&book.id).unwrap().position, 0.0);
        let slot = &state.source_books["srv-1"][0];
        assert!(!slot.finished && slot.position == 0.0);
        let entry = &state.progress.saved.books[&book.id];
        assert!(entry.local.matches(Point {
            seconds: 0.0,
            finished: false
        }));
        assert_eq!(entry.mark, Some(false));
    }

    #[test]
    fn finishing_a_server_book_survives_a_rebuild_from_another_source() {
        let (mut state, book) = server_library();
        state.player.stop();
        let mut app = TestApp::phone(state, crate::spec().view);
        let id = book.id.clone();
        app.runtime_mut()
            .update(move |s, tx| s.mark_finished(vec![id], true, tx));
        app.runtime_mut().update(|s, _| s.rebuild_merged_catalog());
        let shown = app.state().book(&book.id).unwrap();
        assert!(shown.finished);
        assert_eq!(shown.position, book.duration);
    }

    #[test]
    fn playback_moves_the_source_row_a_rebuild_starts_from() {
        let (mut state, book) = server_library();
        state.player.seek(500.0);
        state.sync_progress(1.0, true);
        state.rebuild_merged_catalog();
        assert_eq!(state.book(&book.id).unwrap().position, 500.0);
    }

    fn twin_library() -> (State, Book) {
        let mut state = State::default();
        let mut local = crate::model::demo_books().remove(0);
        local.id = "local-a".into();
        local.source_id = "local-1".into();
        local.source_kind = SourceKind::Local;
        local.finished = false;
        local.position = 0.0;
        let mut copy = local.clone();
        copy.id = "srv-1:a".into();
        copy.source_id = "srv-1".into();
        copy.source_kind = SourceKind::Server;
        state.local_sources.push(crate::local::LocalSourceConfig {
            id: "local-1".into(),
            name: "Local".into(),
            path: "/books".into(),
            grouping: crate::local::GroupingMode::Auto,
            enabled: true,
        });
        state
            .server_sources
            .push(crate::sources::ServerSourceConfig {
                id: "srv-1".into(),
                name: "ABS".into(),
                server: "http://abs".into(),
                username: "kid".into(),
                library_id: None,
                library_name: None,
                media_type: "book".into(),
                enabled: true,
                auth_kind: crate::sources::ServerAuthKind::Password,
                user_context: None,
            });
        state.source_books.insert("local-1".into(), vec![local]);
        state
            .source_books
            .insert("srv-1".into(), vec![copy.clone()]);
        state.local_progress.insert(
            "local-a".into(),
            crate::sources::LocalProgress {
                position: 600.0,
                finished: false,
                updated_at: 0,
                ..Default::default()
            },
        );
        state.onboarding.open = false;
        state.rebuild_merged_catalog();
        state
            .progress
            .saved
            .books
            .insert(copy.id.clone(), Entry::new(&copy));
        (state, copy)
    }

    #[test]
    fn continuing_applies_to_the_local_twin_and_survives_a_rebuild() {
        let (state, copy) = twin_library();
        assert_eq!(state.book("local-a").unwrap().position, 600.0);
        let mut app = TestApp::phone(state, crate::spec().view);
        let id = copy.id.clone();
        app.runtime_mut().update(move |s, tx| {
            s.compare_position(
                id,
                Point {
                    seconds: 900.0,
                    finished: false,
                },
                None,
                tx,
            );
            s.resolve_position(true, tx);
            s.rebuild_merged_catalog();
        });
        let state = app.state();
        assert_eq!(state.book("local-a").unwrap().position, 900.0);
        assert_eq!(state.local_progress["local-a"].position, 900.0);
        assert_eq!(state.server_copies["local-a"].position, 900.0);
    }

    #[test]
    fn system_seek_updates_stay_while_a_remote_position_waits() {
        let (mut state, book) = setup();
        state.sync_progress(1.0, true);
        let mut app = TestApp::phone(state, crate::spec().view);
        app.runtime_mut().update(move |s, tx| {
            s.compare_position(
                book.id.clone(),
                Point {
                    seconds: 55.0,
                    finished: true,
                },
                None,
                tx,
            );
            s.player.seek(0.0);
            s.sync_progress(2.0, true);
            assert_eq!(s.position_prompt().unwrap().local, 0.0);
            s.resolve_position(false, tx);
            assert_eq!(s.progress.saved.books[&book.id].local.seconds, 0.0);
            assert_eq!(s.player.position(), 0.0);
        });
    }

    #[test]
    fn stay_promises_the_chapter_it_plays_and_continue_the_saved_time() {
        for remote in [true, false] {
            let (mut state, book) = setup();
            state.progress.play = Some((book.id.clone(), Some(120.0)));
            state
                .progress
                .saved
                .books
                .insert(book.id.clone(), Entry::new(&book));
            let mut app = TestApp::phone(state, crate::spec().view);
            app.runtime_mut().update(|s, tx| {
                s.compare_position(
                    "srv-1:item".into(),
                    Point {
                        seconds: 20.0,
                        finished: false,
                    },
                    None,
                    tx,
                );
            });
            assert_eq!(app.state().position_prompt().unwrap().local, 120.0);
            app.runtime_mut()
                .update(move |s, tx| s.resolve_position(remote, tx));
            let state = app.state();
            assert_eq!(state.player.position(), if remote { 20.0 } else { 120.0 });
            assert!(state.position_prompt().is_none() && state.progress.play.is_none());
        }
    }

    #[test]
    fn equal_seconds_with_opposite_marks_are_explained_and_sent_explicitly() {
        for (local_finished, remote_finished) in [(false, true), (true, false)] {
            let (mut state, book) = setup();
            let entry = state
                .progress
                .saved
                .books
                .entry(book.id.clone())
                .or_insert_with(|| Entry::new(&book));
            entry.local = Point {
                seconds: 30.0,
                finished: local_finished,
            };
            entry.baseline = entry.local;
            let mut app = TestApp::phone(state, crate::spec().view);
            let id = book.id.clone();
            app.runtime_mut().update(move |s, tx| {
                s.compare_position(
                    id,
                    Point {
                        seconds: 30.0,
                        finished: remote_finished,
                    },
                    None,
                    tx,
                );
            });
            let prompt = app.state().position_prompt().unwrap();
            assert_eq!(prompt.local, prompt.remote);
            assert_eq!(
                (prompt.local_finished, prompt.remote_finished),
                (local_finished, remote_finished)
            );
            app.runtime_mut()
                .update(|s, tx| s.resolve_position(false, tx));
            let entry = &app.state().progress.saved.books[&book.id];
            assert_eq!(entry.mark, Some(local_finished));
            assert!(entry.pending);
            let sent = entry.payload();
            assert_eq!(sent.mark, Some(local_finished));
            if local_finished {
                assert_eq!(sent.point.seconds, book.duration);
            }
        }
    }

    #[test]
    fn replay_after_an_offline_finish_keeps_the_completion_and_the_cursor_apart() {
        let (mut state, book) = setup();
        let done = Point {
            seconds: book.duration,
            finished: true,
        };
        state.store_point(&book, done, Some(true));
        state.store_point(
            &book,
            Point {
                seconds: 30.0,
                finished: true,
            },
            None,
        );
        let entry = &state.progress.saved.books[&book.id];
        assert!(entry.local.matches(Point {
            seconds: 30.0,
            finished: true
        }));
        assert!(entry.pending);
        let sent = entry.payload();
        assert_eq!((sent.point.seconds, sent.mark), (book.duration, Some(true)));
        let mut app = TestApp::phone(state, crate::spec().view);
        let id = book.id.clone();
        app.runtime_mut()
            .update(move |s, tx| s.sent(id, sent, Ok(()), tx));
        let entry = &app.state().progress.saved.books[&book.id];
        assert!(
            entry.mark.is_none() && !entry.pending,
            "a replay is never uploaded as progress"
        );
        assert!(entry.local.matches(Point {
            seconds: 30.0,
            finished: true
        }));
    }

    #[test]
    fn an_old_acknowledgement_cannot_retire_a_newer_mark() {
        let (mut state, book) = setup();
        state.store_point(
            &book,
            Point {
                seconds: book.duration,
                finished: true,
            },
            Some(true),
        );
        let first = state.progress.saved.books[&book.id].payload();
        state.store_point(
            &book,
            Point {
                seconds: 0.0,
                finished: false,
            },
            Some(false),
        );
        let second = state.progress.saved.books[&book.id].payload();
        let mut app = TestApp::phone(state, crate::spec().view);
        let id = book.id.clone();
        app.runtime_mut().update(move |s, tx| {
            s.sent(id.clone(), first, Ok(()), tx);
            assert_eq!(s.progress.saved.books[&id].mark, Some(false));
            assert!(s.progress.saved.books[&id].pending);
            s.sent(id, second, Ok(()), tx);
        });
        let entry = &app.state().progress.saved.books[&book.id];
        assert!(entry.mark.is_none() && !entry.pending);
        assert!(entry.baseline.matches(Point {
            seconds: 0.0,
            finished: false
        }));
        let mut state = State::default();
        state.progress.saved = app.state().progress.saved.clone();
        let mut again = book.clone();
        again.position = 0.0;
        state.restore_position(&mut again);
        assert!(!again.finished);
    }

    #[test]
    fn failures_are_classified_from_the_real_errors() {
        use crate::api::status_error;
        let cases = [
            (Error::Offline, FailureKind::Offline),
            (status_error(401), FailureKind::Unauthorized),
            (status_error(403), FailureKind::Unauthorized),
            (status_error(503), FailureKind::Transient),
            (Error::InvalidResponse, FailureKind::Invalid),
        ];
        for (error, kind) in cases {
            assert_eq!(classify(&error), kind, "{error}");
        }
    }

    #[test]
    fn failed_checks_back_off_boundedly_and_say_when_playback_goes_unchecked() {
        let (mut state, book) = setup();
        state
            .progress
            .saved
            .books
            .insert(book.id.clone(), Entry::new(&book));
        let mut app = TestApp::phone(state, crate::spec().view);
        let id = book.id.clone();
        let mut previous = 0.0;
        for attempt in 1..=MAX_ATTEMPTS {
            let id = id.clone();
            app.runtime_mut().update(move |s, tx| {
                s.progress.play = Some((id.clone(), None));
                s.checked(id, Err(crate::api::status_error(503)), tx);
            });
            let state = app.state();
            assert!(
                state.progress.play.is_none(),
                "playback goes on without the check"
            );
            assert!(state.toast_msg.is_some(), "and says it was not checked");
            let due = state.progress.failed[&book.id];
            if attempt < MAX_ATTEMPTS {
                let due = due.expect("transient failures retry");
                assert!(due > previous);
                previous = due;
                app.runtime_mut()
                    .update(move |s, _| s.poll_progress(due - 0.5));
                assert!(app.state().progress.failed.contains_key(&book.id));
                app.runtime_mut().update(move |s, _| s.poll_progress(due));
                assert!(!app.state().progress.failed.contains_key(&book.id));
            } else {
                assert!(due.is_none(), "the bound ends in waiting for a wake event");
            }
        }
        app.runtime_mut().update(|s, _| s.flush_progress());
        assert!(app.state().progress.failed.is_empty() && app.state().progress.attempts.is_empty());
    }

    #[test]
    fn unauthorized_and_offline_failures_do_not_spin_or_nag() {
        let (mut state, book) = setup();
        state
            .progress
            .saved
            .books
            .insert(book.id.clone(), Entry::new(&book));
        let mut app = TestApp::phone(state, crate::spec().view);
        let id = book.id.clone();
        app.runtime_mut().update(move |s, tx| {
            s.progress.play = Some((id.clone(), None));
            s.checked(id, Err(crate::api::status_error(401)), tx);
        });
        assert_eq!(app.state().progress.failed[&book.id], None);
        assert_eq!(
            app.state().toast_msg.as_ref().map(|(_, m)| m.as_str()),
            Some(crate::t!("toast.sign_in_reconnect"))
        );
        let (mut state, book) = setup();
        state
            .progress
            .saved
            .books
            .insert(book.id.clone(), Entry::new(&book));
        let mut app = TestApp::phone(state, crate::spec().view);
        let id = book.id.clone();
        app.runtime_mut().update(move |s, tx| {
            s.progress.play = Some((id.clone(), None));
            let offline = Error::Offline;
            s.checked(id, Err(offline), tx);
        });
        assert!(app.state().progress.failed[&book.id].is_some());
        assert!(app.state().toast_msg.is_none());
    }

    #[test]
    fn a_conflict_does_not_block_other_books_or_accounts() {
        let (mut state, book) = setup();
        state
            .progress
            .saved
            .books
            .insert(book.id.clone(), Entry::new(&book));
        for id in ["srv-1:other", "srv-2:book"] {
            let mut entry = Entry::new(&book);
            entry.pending = true;
            state.progress.saved.books.insert(id.into(), entry);
        }
        let mut app = TestApp::phone(state, crate::spec().view);
        let id = book.id.clone();
        app.runtime_mut().update(move |s, tx| {
            s.compare_position(
                id,
                Point {
                    seconds: 70.0,
                    finished: false,
                },
                None,
                tx,
            );
        });
        let state = app.state();
        assert!(state.position_prompt().is_some() && state.progress.busy.is_empty());
        let mut state = State::default();
        state.progress.saved = app.state().progress.saved.clone();
        state.progress.busy.insert("srv-1".into());
        assert_eq!(
            state.next_progress_job(),
            Some(ProgressJob::Audio("srv-2:book".into()))
        );
        state.progress.prompts.push_back(prompt_for("srv-2:book"));
        assert_eq!(state.next_progress_job(), None);
        state.progress.busy.clear();
        assert_eq!(
            state.next_progress_job(),
            Some(ProgressJob::Audio("srv-1:other".into()))
        );
    }

    #[test]
    fn dismissing_a_prompt_cancels_only_its_own_play_request() {
        let (mut state, _) = setup();
        state.progress.prompts.push_back(prompt_for("srv-1:a"));
        state.progress.play = Some(("srv-1:b".into(), Some(5.0)));
        state.dismiss_position();
        assert_eq!(state.progress.play, Some(("srv-1:b".into(), Some(5.0))));
        state.progress.prompts.push_back(prompt_for("srv-1:b"));
        state.dismiss_position();
        assert!(state.progress.play.is_none());
    }

    #[test]
    fn a_conflict_waits_while_onboarding_hides_it() {
        let (mut state, _) = setup();
        state.progress.prompts.push_back(prompt_for("srv-1:item"));
        state.onboarding.open = true;
        assert!(state.position_prompt().is_none());
        state.dismiss_position();
        assert_eq!(
            state.progress.prompts.len(),
            1,
            "a hidden prompt cannot be dismissed"
        );
        state.onboarding.open = false;
        assert!(state.position_prompt().is_some());
    }

    #[test]
    fn unsent_positions_count_marks_and_pending_uploads_of_one_source() {
        let (mut state, book) = setup();
        state.store_point(
            &book,
            Point {
                seconds: 0.0,
                finished: false,
            },
            Some(false),
        );
        let mut other = Entry::new(&book);
        other.pending = true;
        state.progress.saved.books.insert("srv-2:x".into(), other);
        assert_eq!(state.unsent_positions("srv-1"), 1);
        assert_eq!(state.unsent_positions("srv-2"), 1);
        assert_eq!(state.unsent_positions("srv-3"), 0);
    }

    #[test]
    fn ebook_progress_stays_independent_from_companion_audio_position() {
        let (mut state, mut companion) = setup();
        companion.position = 420.0;
        companion.duration = 1000.0;
        companion.finished = false;
        companion.ebook_only = false;
        companion.ebook_format = Some("epub".into());
        state.books = Arc::new(vec![companion.clone()]);
        state.rebuild_book_index();
        state.store_point(
            &companion,
            Point {
                seconds: 420.0,
                finished: false,
            },
            None,
        );

        state.record_ebook_progress(
            &companion.id,
            Some("epubcfi(/6/4!/4/2/1:0)".into()),
            1.0,
            Some(true),
        );
        let updated = state.book(&companion.id).unwrap();
        assert_eq!(updated.position, 420.0);
        assert!(!updated.finished);
        assert_eq!(
            updated.ebook_location.as_deref(),
            Some("epubcfi(/6/4!/4/2/1:0)")
        );
        assert_eq!(updated.ebook_progress, 1.0);
        assert!(state.has_pending_ebook_sync(&companion.id));
        assert_eq!(
            state.progress.saved.books[&companion.id].local.seconds,
            420.0
        );
    }
}
