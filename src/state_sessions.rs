//! True Audiobookshelf listening-session tracking, periodic delta sync, closure,
//! failure backoff and offline session reconciliation.

use std::collections::{HashMap, HashSet, VecDeque};

use hobel::Tx;
use serde::{Deserialize, Serialize};

use super::State;
use super::storage::background;
use crate::api::Error;
use crate::api::sessions::{
    DeviceInfo, LocalSessionPayload, PLAY_METHOD_DIRECT_PLAY, PLAY_METHOD_LOCAL, SessionSyncPayload,
};
use crate::model::{Book, now_ms};
use crate::sources::SourceKind;

const SESSION_SYNC_INTERVAL_SECS: f64 = 15.0;
const MAX_ATTEMPTS: u32 = 4;
const BACKOFF_SECONDS: f64 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum SessionMode {
    Live,
    Offline,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct TrackedSession {
    pub id: String,
    pub source_id: String,
    pub book_id: String,
    pub remote_id: String,
    pub episode_id: Option<String>,
    pub mode: SessionMode,
    pub duration: f64,
    pub start_time: f64,
    pub current_time: f64,
    pub synced_time: f64,
    pub synced_elapsed: f64,
    pub total_elapsed: f64,
    pub sync_enabled: bool,
    pub closing: bool,
    pub replay: bool,
    pub started_at_ms: u64,
    pub updated_at_ms: u64,
    #[serde(skip)]
    pub sync_requested: bool,
}

impl Default for TrackedSession {
    fn default() -> Self {
        Self {
            id: String::new(),
            source_id: String::new(),
            book_id: String::new(),
            remote_id: String::new(),
            episode_id: None,
            mode: SessionMode::Offline,
            duration: 0.0,
            start_time: 0.0,
            current_time: 0.0,
            synced_time: 0.0,
            synced_elapsed: 0.0,
            total_elapsed: 0.0,
            sync_enabled: true,
            closing: false,
            replay: false,
            started_at_ms: 0,
            updated_at_ms: 0,
            sync_requested: false,
        }
    }
}

impl TrackedSession {
    fn unsent_elapsed(&self) -> f64 {
        (self.total_elapsed - self.synced_elapsed).max(0.0)
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct SavedSessions {
    pub device_id: String,
    pub pending: Vec<TrackedSession>,
}

pub(super) struct SessionSync {
    pub device_id: String,
    pub active: Option<TrackedSession>,
    pub pending: VecDeque<TrackedSession>,
    pub(super) busy: HashSet<String>,
    failed: HashMap<String, Option<f64>>,
    attempts: HashMap<String, u32>,
    last_sync_at: Option<f64>,
    generation: u64,
}

impl Default for SessionSync {
    fn default() -> Self {
        Self {
            device_id: uuid::Uuid::new_v4().to_string(),
            active: None,
            pending: VecDeque::new(),
            busy: HashSet::new(),
            failed: HashMap::new(),
            attempts: HashMap::new(),
            last_sync_at: None,
            generation: 0,
        }
    }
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

enum SessionJob {
    SyncLive { payload: SessionSyncPayload },
    CloseLive { payload: Option<SessionSyncPayload> },
    SyncLocal { payload: LocalSessionPayload },
}

struct SessionDispatch {
    id: String,
    source_id: String,
    book_id: String,
    target_elapsed: f64,
    reported_time: f64,
    sync_enabled: bool,
    closing: bool,
    was_live: bool,
    local_fallback: Option<LocalSessionPayload>,
    job: SessionJob,
}

pub(super) fn close_orphaned_session(client: crate::api::Client, session_id: String) {
    background("close-orphan-session", async move {
        let _ = client.close_play_session(&session_id, None).await;
    });
}

impl State {
    pub(crate) fn device_info(&self) -> DeviceInfo {
        DeviceInfo::for_device(&self.sessions.device_id)
    }

    pub(super) fn apply_saved_sessions(&mut self, saved: SavedSessions) {
        let missing_id = saved.device_id.trim().is_empty();
        if !missing_id {
            self.sessions.device_id = saved.device_id;
        } else if self.sessions.device_id.trim().is_empty() {
            self.sessions.device_id = uuid::Uuid::new_v4().to_string();
        }
        self.sessions.generation += 1;
        self.sessions.busy.clear();
        self.sessions.failed.clear();
        self.sessions.attempts.clear();
        self.sessions.pending.clear();
        self.sessions.active = None;
        if self.progress_sync_enabled() {
            let mut seen = HashSet::new();
            for mut session in saved.pending {
                if session.id.is_empty()
                    || !session.sync_enabled
                    || session.total_elapsed <= 0.0
                    || !seen.insert(session.id.clone())
                {
                    continue;
                }
                session.closing = true;
                session.sync_requested = true;
                self.sessions.pending.push_back(session);
            }
        }
        if missing_id && self.storage.has_backend() {
            self.save_preferences();
        }
    }

    pub(super) fn snapshot_sessions(&self) -> SavedSessions {
        let mut pending = Vec::with_capacity(self.sessions.pending.len() + 1);
        let mut seen = HashSet::new();
        for session in &self.sessions.pending {
            if session.sync_enabled
                && session.total_elapsed > 0.0
                && seen.insert(session.id.clone())
            {
                let mut saved = session.clone();
                saved.closing = true;
                pending.push(saved);
            }
        }
        if let Some(active) = &self.sessions.active
            && active.sync_enabled
            && active.total_elapsed > 0.0
            && seen.insert(active.id.clone())
        {
            let mut saved = active.clone();
            saved.closing = true;
            pending.push(saved);
        }
        SavedSessions {
            device_id: self.sessions.device_id.clone(),
            pending,
        }
    }

    fn server_session_target(&self, book: &Book) -> Option<(String, String, String, f64)> {
        if book.source_kind == SourceKind::Server {
            let remote_id = book.remote_id.clone()?;
            Some((
                book.source_id.clone(),
                remote_id,
                book.id.clone(),
                book.duration,
            ))
        } else if book.source_kind == SourceKind::Local {
            let copy = self.server_copies.get(&book.id)?;
            let remote_id = copy.remote_id.clone()?;
            Some((
                copy.source_id.clone(),
                remote_id,
                copy.id.clone(),
                copy.duration,
            ))
        } else {
            None
        }
    }

    /// Starts tracking a new listening session for `book`, closing any previous active session.
    /// `session_id` is `Some` for a server stream opened via `/api/items/:id/play`, or `None`
    /// for offline/downloaded/local-twin playback.
    pub(super) fn start_listening_session(
        &mut self,
        book: &Book,
        session_id: Option<String>,
        start_pos: f64,
        now: f64,
    ) {
        self.close_active_session(now);
        let Some((source_id, remote_id, server_book_id, duration)) =
            self.server_session_target(book)
        else {
            return;
        };
        let sync_enabled = self.progress_sync_enabled() && self.source_allows_sync(&source_id);
        if session_id.is_none() && !sync_enabled {
            return;
        }
        let start = start_pos.clamp(0.0, duration.max(0.0));
        let mode = if session_id.is_some() {
            SessionMode::Live
        } else {
            SessionMode::Offline
        };
        let id = session_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let finished = self.is_finished(&server_book_id);
        let replay = finished && !crate::model::reached_end(start, duration);
        let timestamp = now_ms();
        self.sessions.active = Some(TrackedSession {
            id,
            source_id,
            book_id: server_book_id,
            remote_id,
            episode_id: book.episode_id.clone(),
            mode,
            duration,
            start_time: start,
            current_time: start,
            synced_time: start,
            synced_elapsed: 0.0,
            total_elapsed: 0.0,
            sync_enabled,
            closing: false,
            replay,
            started_at_ms: timestamp,
            updated_at_ms: timestamp,
            sync_requested: false,
        });
        if now.is_finite() {
            self.sessions.last_sync_at = Some(now);
        }
    }

    /// Ensures a loaded server book has an active listening session when resuming after a prior
    /// session closed (for example, replaying after finishing at the end of the book).
    pub(super) fn ensure_session_for_loaded(&mut self, now: f64) {
        if self.player.is_remote() {
            return;
        }
        let Some(book) = self.player.book().cloned() else {
            return;
        };
        let Some((_, _, server_book_id, _)) = self.server_session_target(&book) else {
            return;
        };
        if self
            .sessions
            .active
            .as_ref()
            .is_some_and(|active| active.book_id == server_book_id)
        {
            return;
        }
        let pos = self.player.position();
        self.start_listening_session(&book, None, pos, now);
    }

    pub(super) fn record_session_listening(&mut self, delta_secs: f64, now: f64) -> bool {
        let Some(book) = self.player.book() else {
            return false;
        };
        let pos = self.player.position();
        let finished = self.is_finished(&book.id);
        let matches =
            self.sessions.active.as_ref().is_some_and(|active| {
                self.library_id(&active.book_id) == self.library_id(&book.id)
            });
        if !matches {
            return false;
        }
        let Some(active) = &mut self.sessions.active else {
            return false;
        };
        active.current_time = pos.clamp(0.0, active.duration.max(0.0));
        if finished && !crate::model::reached_end(pos, active.duration) {
            active.replay = true;
        } else if !finished {
            active.replay = false;
        }
        let mut changed = false;
        if delta_secs.is_finite() && delta_secs > 0.0 && active.sync_enabled {
            active.total_elapsed += delta_secs;
            active.updated_at_ms = now_ms();
            changed = true;
        }
        let _ = now;
        changed
    }

    pub(super) fn sync_active_session(&mut self, now: f64, force: bool) {
        if !self.progress_sync_enabled() {
            return;
        }
        let Some(active) = &self.sessions.active else {
            return;
        };
        if !active.sync_enabled {
            return;
        }
        if !force
            && now.is_finite()
            && self
                .sessions
                .last_sync_at
                .is_some_and(|last| now - last < SESSION_SYNC_INTERVAL_SECS)
        {
            return;
        }
        let reported_time = self.session_reported_time(active);
        let unsent = active.unsent_elapsed();
        let pos_changed = (reported_time - active.synced_time).abs() >= 0.5;
        let should_sync = match active.mode {
            SessionMode::Live => unsent >= 0.01 || (force && pos_changed),
            SessionMode::Offline => {
                active.total_elapsed > 0.0 && (unsent >= 0.01 || (force && pos_changed))
            }
        };
        if !should_sync {
            return;
        }
        if now.is_finite() {
            self.sessions.last_sync_at = Some(now);
        }
        if let Some(active) = &mut self.sessions.active {
            active.sync_requested = true;
        }
        self.pump_sessions();
    }

    pub(super) fn close_active_session(&mut self, now: f64) {
        self.close_active_session_inner(now, None, true);
    }

    pub(super) fn close_active_session_at(&mut self, now: f64, final_position: Option<f64>) {
        self.close_active_session_inner(now, final_position, true);
    }

    pub(super) fn close_source_active_session(&mut self, source_id: &str) {
        if self
            .sessions
            .active
            .as_ref()
            .is_some_and(|active| active.source_id == source_id)
        {
            let now = self.player.last_clock();
            self.close_active_session_inner(now, None, false);
        }
    }

    fn close_active_session_inner(&mut self, now: f64, final_position: Option<f64>, pump: bool) {
        let delta = self.player.take_listened(now);
        self.record_session_listening(delta, now);
        let Some(mut active) = self.sessions.active.take() else {
            return;
        };
        if let Some(pos) = final_position {
            active.current_time = pos.clamp(0.0, active.duration.max(0.0));
        }
        active.closing = true;
        active.sync_requested = true;
        active.updated_at_ms = now_ms();
        let sync_enabled = active.sync_enabled && self.progress_sync_enabled();
        active.sync_enabled = sync_enabled;
        let keep = match active.mode {
            SessionMode::Live => true,
            SessionMode::Offline => sync_enabled && active.total_elapsed > 0.0,
        };
        if !keep {
            return;
        }
        self.enqueue_pending_session(active);
        if sync_enabled {
            self.save_preferences();
        }
        if pump {
            self.pump_sessions();
        }
    }

    fn enqueue_pending_session(&mut self, session: TrackedSession) {
        if let Some(existing) = self
            .sessions
            .pending
            .iter_mut()
            .find(|item| item.id == session.id)
        {
            *existing = session;
        } else {
            self.sessions.pending.push_back(session);
        }
    }

    pub(super) fn disable_session_sync(&mut self) {
        self.sessions.generation += 1;
        self.sessions.busy.clear();
        self.sessions.failed.clear();
        self.sessions.attempts.clear();
        self.sessions.last_sync_at = None;
        self.sessions.pending.clear();
        if let Some(active) = &mut self.sessions.active {
            match active.mode {
                SessionMode::Offline => self.sessions.active = None,
                SessionMode::Live => {
                    active.sync_enabled = false;
                    active.total_elapsed = 0.0;
                    active.synced_elapsed = 0.0;
                    active.sync_requested = false;
                }
            }
        }
    }

    pub(super) fn forget_sessions(&mut self, source_id: &str) {
        if self
            .sessions
            .active
            .as_ref()
            .is_some_and(|s| s.source_id == source_id)
        {
            self.sessions.active = None;
        }
        let dropped: Vec<String> = self
            .sessions
            .pending
            .iter()
            .filter(|s| s.source_id == source_id)
            .map(|s| s.id.clone())
            .collect();
        self.sessions.pending.retain(|s| s.source_id != source_id);
        for id in dropped {
            self.sessions.failed.remove(&id);
            self.sessions.attempts.remove(&id);
        }
        self.sessions.busy.remove(source_id);
        self.sessions.generation += 1;
    }

    pub(super) fn flush_sessions(&mut self) {
        self.sessions.failed.clear();
        self.sessions.attempts.clear();
        self.pump_sessions();
    }

    pub(super) fn poll_sessions(&mut self, now: f64) {
        if self.sessions.failed.is_empty() {
            return;
        }
        let before = self.sessions.failed.len();
        self.sessions
            .failed
            .retain(|_, retry| !retry.is_some_and(|due| due <= now));
        if self.sessions.failed.len() != before {
            self.pump_sessions();
        }
    }

    pub(super) fn finish_sessions_on_close(&mut self) {
        let clock = self.player.last_clock();
        self.close_active_session_inner(clock, None, false);
        self.flush_storage_on_close();
        #[cfg(not(target_arch = "wasm32"))]
        if self.handle.is_some() && self.network_status.online() {
            self.close_sessions_blocking();
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn close_sessions_blocking(&mut self) {
        let mut jobs = Vec::new();
        for session in &self.sessions.pending {
            if self.sessions.failed.contains_key(&session.id) {
                continue;
            }
            let Some(client) = self.client_for(&session.source_id) else {
                continue;
            };
            if let Some(dispatch) = self.build_dispatch(session) {
                jobs.push((client, dispatch));
            }
        }
        if jobs.is_empty() {
            return;
        }
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let _ = hobel::task::spawn("openaudible-close-sessions", move || {
            let completed: Vec<(String, String, f64, bool)> = pollster::block_on(async {
                let mut ok = Vec::new();
                for (client, dispatch) in jobs {
                    let result = match run_dispatch(&client, &dispatch).await {
                        Err(error)
                            if dispatch.was_live
                                && error == crate::api::status_error(404)
                                && dispatch.sync_enabled =>
                        {
                            match &dispatch.local_fallback {
                                Some(local) => client.sync_local_session(local).await,
                                None => Ok(()),
                            }
                        }
                        other => other,
                    };
                    if result.is_ok() {
                        ok.push((
                            dispatch.id,
                            dispatch.book_id,
                            dispatch.reported_time,
                            dispatch.sync_enabled,
                        ));
                    }
                }
                ok
            });
            let _ = done_tx.send(completed);
        });
        if let Ok(completed) = done_rx.recv_timeout(std::time::Duration::from_millis(1500))
            && !completed.is_empty()
        {
            for (id, book_id, reported_time, sync_enabled) in completed {
                self.sessions.pending.retain(|s| s.id != id);
                if sync_enabled {
                    self.acknowledge_session_progress(&book_id, reported_time);
                }
            }
            self.mark_prefs_dirty();
            self.flush_storage_on_close();
        }
    }

    pub(super) fn session_owns_progress_upload(&self, book_id: &str) -> bool {
        if !self.progress_sync_enabled() {
            return false;
        }
        if self.progress_blocks_session_override(book_id) {
            return false;
        }
        if let Some(active) = &self.sessions.active
            && active.book_id == book_id
            && active.sync_enabled
            && !self.sessions.failed.contains_key(&active.id)
            && (active.mode == SessionMode::Live
                || active.total_elapsed > 0.0
                || self.player.is_playing())
        {
            return true;
        }
        self.sessions.pending.iter().any(|pending| {
            pending.book_id == book_id
                && pending.sync_enabled
                && self.sessions.failed.get(&pending.id) != Some(&None)
                && (pending.mode == SessionMode::Live || pending.total_elapsed > 0.0)
        })
    }

    pub(super) fn unsent_sessions_for_source(
        &self,
        source_id: &str,
        already_counted: &HashSet<&str>,
    ) -> usize {
        if !self.progress_sync_enabled() {
            return 0;
        }
        let mut extra = HashSet::new();
        for session in self
            .sessions
            .pending
            .iter()
            .chain(self.sessions.active.iter())
        {
            if session.source_id == source_id
                && session.sync_enabled
                && session.total_elapsed > 0.0
                && session.unsent_elapsed() >= 0.01
                && !already_counted.contains(session.book_id.as_str())
            {
                extra.insert(session.book_id.as_str());
            }
        }
        extra.len()
    }

    fn session_reported_time(&self, session: &TrackedSession) -> f64 {
        if session.replay {
            self.replay_safe_server_time(&session.book_id, session.duration)
        } else {
            session.current_time.clamp(0.0, session.duration.max(0.0))
        }
    }

    fn next_session_dispatch(&mut self) -> Option<SessionDispatch> {
        let sync_enabled = self.progress_sync_enabled();
        let blocked =
            |source_id: &str, id: &str, sessions: &SessionSync, progress_busy: &HashSet<String>| {
                sessions.busy.contains(source_id)
                    || progress_busy.contains(source_id)
                    || sessions.failed.contains_key(id)
            };

        // First retire any empty/disabled pending entries that do not require an HTTP call.
        self.sessions.pending.retain(|session| {
            let needs_close_only = session.mode == SessionMode::Live
                && session.closing
                && (!sync_enabled || !session.sync_enabled);
            needs_close_only
                || (sync_enabled
                    && session.sync_enabled
                    && (session.total_elapsed > 0.0 || session.mode == SessionMode::Live))
        });

        for i in 0..self.sessions.pending.len() {
            let session = &self.sessions.pending[i];
            if blocked(
                &session.source_id,
                &session.id,
                &self.sessions,
                &self.progress.busy,
            ) || self.client_for(&session.source_id).is_none()
            {
                continue;
            }
            let session = self.sessions.pending[i].clone();
            if let Some(dispatch) = self.build_dispatch(&session) {
                return Some(dispatch);
            }
        }

        if sync_enabled
            && let Some(active) = &self.sessions.active
            && active.sync_enabled
            && active.sync_requested
            && !blocked(
                &active.source_id,
                &active.id,
                &self.sessions,
                &self.progress.busy,
            )
            && self.client_for(&active.source_id).is_some()
        {
            let active_clone = active.clone();
            if let Some(dispatch) = self.build_dispatch(&active_clone) {
                if let Some(active_mut) = &mut self.sessions.active {
                    active_mut.sync_requested = false;
                }
                return Some(dispatch);
            } else if let Some(active_mut) = &mut self.sessions.active {
                active_mut.sync_requested = false;
            }
        }
        None
    }

    pub(super) fn resolve_session_position(&mut self, id: &str, seconds: f64) {
        for session in self
            .sessions
            .pending
            .iter_mut()
            .chain(&mut self.sessions.active)
            .filter(|session| session.book_id == id)
        {
            session.current_time = seconds;
            session.sync_requested = true;
        }
    }

    fn build_dispatch(&self, session: &TrackedSession) -> Option<SessionDispatch> {
        let sync_enabled = session.sync_enabled
            && self.progress_sync_enabled()
            && self.source_allows_sync(&session.source_id);
        if sync_enabled
            && self
                .progress
                .prompts
                .iter()
                .any(|p| p.id == session.book_id)
        {
            return None;
        }
        let reported_time = self.session_reported_time(session);
        let delta = session.unsent_elapsed();
        let pos_changed = (reported_time - session.synced_time).abs() >= 0.5;
        let device_info = self.device_info();
        let local_payload = || LocalSessionPayload {
            id: session.id.clone(),
            library_item_id: session.remote_id.clone(),
            episode_id: session.episode_id.clone(),
            media_type: if session.episode_id.is_some() {
                "podcast"
            } else {
                "book"
            },
            duration: session.duration,
            play_method: if session.mode == SessionMode::Live {
                PLAY_METHOD_DIRECT_PLAY
            } else {
                PLAY_METHOD_LOCAL
            },
            media_player: "openaudible",
            device_info: device_info.clone(),
            start_time: session.start_time,
            current_time: reported_time,
            time_listening: session.total_elapsed,
            started_at: session.started_at_ms,
            updated_at: session.updated_at_ms.max(session.started_at_ms),
        };
        let needs_sync = delta >= 0.01 || pos_changed;

        let (job, local_fallback) = match (session.mode, session.closing, sync_enabled) {
            (SessionMode::Live, false, false) | (SessionMode::Offline, _, false) => return None,
            (SessionMode::Live, true, false) => (SessionJob::CloseLive { payload: None }, None),
            (SessionMode::Live, false, true) => {
                if !needs_sync {
                    return None;
                }
                let payload = SessionSyncPayload {
                    current_time: reported_time,
                    time_listened: delta,
                    duration: session.duration,
                };
                (
                    SessionJob::SyncLive { payload },
                    (session.total_elapsed > 0.0).then(local_payload),
                )
            }
            (SessionMode::Live, true, true) => {
                let payload = needs_sync.then_some(SessionSyncPayload {
                    current_time: reported_time,
                    time_listened: delta,
                    duration: session.duration,
                });
                let fallback = (session.total_elapsed > 0.0 && needs_sync).then(local_payload);
                (SessionJob::CloseLive { payload }, fallback)
            }
            (SessionMode::Offline, _, true) => {
                if session.total_elapsed <= 0.0 || !needs_sync {
                    return None;
                }
                (
                    SessionJob::SyncLocal {
                        payload: local_payload(),
                    },
                    None,
                )
            }
        };

        Some(SessionDispatch {
            id: session.id.clone(),
            source_id: session.source_id.clone(),
            book_id: session.book_id.clone(),
            target_elapsed: session.total_elapsed,
            reported_time,
            sync_enabled,
            closing: session.closing,
            was_live: session.mode == SessionMode::Live,
            local_fallback,
            job,
        })
    }

    pub(super) fn pump_sessions(&mut self) {
        if !self.network_status.online() || self.ui_dispatcher().is_none() {
            return;
        }
        while let Some(dispatch) = self.next_session_dispatch() {
            self.start_session_dispatch(dispatch);
        }
    }

    fn start_session_dispatch(&mut self, dispatch: SessionDispatch) {
        let Some(handle) = self.ui_dispatcher() else {
            return;
        };
        let Some(client) = self.client_for(&dispatch.source_id) else {
            return;
        };
        let source = dispatch.source_id.clone();
        let release = source.clone();
        let session_id = dispatch.id.clone();
        let generation = self.sessions.generation;
        self.sessions.busy.insert(source.clone());
        if !background("session-sync", async move {
            let result = run_dispatch(&client, &dispatch).await;
            handle.update_if(move |state, tx| {
                if generation != state.sessions.generation {
                    return false;
                }
                state.sessions.busy.remove(&source);
                state.session_finished(dispatch, result, tx);
                state.pump_sessions();
                state.pump_progress();
                true
            });
        }) {
            self.sessions.busy.remove(&release);
            self.sessions.failed.insert(session_id, None);
        }
    }

    fn session_finished(
        &mut self,
        dispatch: SessionDispatch,
        result: Result<(), Error>,
        tx: &mut Tx,
    ) {
        match result {
            Ok(()) => {
                self.sessions.attempts.remove(&dispatch.id);
                self.sessions.failed.remove(&dispatch.id);
                if dispatch.closing {
                    self.sessions.pending.retain(|s| s.id != dispatch.id);
                } else if let Some(active) = &mut self.sessions.active
                    && active.id == dispatch.id
                {
                    active.synced_elapsed = dispatch.target_elapsed;
                    active.synced_time = dispatch.reported_time;
                }
                if dispatch.sync_enabled {
                    self.acknowledge_session_progress(&dispatch.book_id, dispatch.reported_time);
                } else {
                    self.save_preferences();
                }
            }
            Err(error) if dispatch.was_live && error == crate::api::status_error(404) => {
                self.sessions.attempts.remove(&dispatch.id);
                self.sessions.failed.remove(&dispatch.id);
                let has_unsent_local = dispatch.local_fallback.is_some() && dispatch.sync_enabled;
                if let Some(pending) = self
                    .sessions
                    .pending
                    .iter_mut()
                    .find(|s| s.id == dispatch.id)
                {
                    if has_unsent_local {
                        pending.mode = SessionMode::Offline;
                        pending.sync_requested = true;
                    } else {
                        self.sessions.pending.retain(|s| s.id != dispatch.id);
                    }
                } else if let Some(active) = &mut self.sessions.active
                    && active.id == dispatch.id
                {
                    if has_unsent_local {
                        active.mode = SessionMode::Offline;
                        active.sync_requested = true;
                    } else {
                        self.sessions.active = None;
                    }
                }
                self.save_preferences();
            }
            Err(error) => self.session_failed(&dispatch, &error, tx),
        }
    }

    fn session_failed(&mut self, dispatch: &SessionDispatch, error: &Error, tx: &mut Tx) {
        let kind = classify(error);
        let attempts = {
            let count = self
                .sessions
                .attempts
                .entry(dispatch.id.clone())
                .or_insert(0);
            *count += 1;
            *count
        };
        let retry = (kind != FailureKind::Unauthorized && attempts < MAX_ATTEMPTS).then(|| {
            let due = tx.clock() + BACKOFF_SECONDS * 3f64.powi(attempts as i32 - 1);
            tx.wake_at(due);
            due
        });
        self.sessions.failed.insert(dispatch.id.clone(), retry);
        if let Some(active) = &mut self.sessions.active
            && active.id == dispatch.id
            && retry.is_some()
        {
            active.sync_requested = true;
        }
        if attempts == 1 && dispatch.sync_enabled {
            let message = match kind {
                FailureKind::Unauthorized => Some(crate::t!("toast.sign_in_reconnect")),
                FailureKind::Transient | FailureKind::Invalid => {
                    Some(crate::t!("toast.progress_save_failed"))
                }
                FailureKind::Offline => None,
            };
            if let Some(message) = message {
                self.toast(message, tx);
            }
        }
    }
}

async fn run_dispatch(
    client: &crate::api::Client,
    dispatch: &SessionDispatch,
) -> Result<(), Error> {
    match &dispatch.job {
        SessionJob::SyncLive { payload } => client.sync_play_session(&dispatch.id, payload).await,
        SessionJob::CloseLive { payload } => {
            client
                .close_play_session(&dispatch.id, payload.as_ref())
                .await
        }
        SessionJob::SyncLocal { payload } => client.sync_local_session(payload).await,
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "state_sessions_tests.rs"]
mod tests;
