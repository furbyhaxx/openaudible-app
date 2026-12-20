use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use hobel::Tx;
use serde::{Deserialize, Serialize};

use super::{State, storage::background};
use crate::{model::Book, sources::SourceKind};

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct SavedPositions {
    disabled: bool,
    last_book: Option<String>,
    books: HashMap<String, Entry>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    title: String,
    duration: f64,
    local: Point,
    baseline: Point,
    pending: bool,
    mark: Option<bool>,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Point {
    seconds: f64,
    finished: bool,
}

impl Point {
    fn from_book(book: &Book) -> Self {
        Self {
            seconds: book.position,
            finished: book.finished,
        }
    }

    fn matches(self, other: Self) -> bool {
        (self.seconds - other.seconds).abs() < 1.0 && self.finished == other.finished
    }

    fn apply(self, book: &mut Book) {
        book.position = self.seconds.clamp(0.0, book.duration);
        book.finished = self.finished;
    }
}

impl Entry {
    fn new(book: &Book) -> Self {
        let local = Point::from_book(book);
        Self {
            title: book.title.clone(),
            duration: book.duration,
            local,
            baseline: local,
            pending: false,
            mark: None,
        }
    }

    fn conflict(&self, remote: Point) -> bool {
        !remote.matches(self.baseline) && !remote.matches(self.local)
    }
}

#[derive(Default)]
pub(super) struct ProgressSync {
    pub(super) saved: SavedPositions,
    pub(super) last: Option<(String, i64, f64)>,
    checks: VecDeque<String>,
    busy: bool,
    failed: Vec<String>,
    prompt: Option<PositionPrompt>,
    play: Option<(String, Option<f64>)>,
    generation: u64,
}

pub(crate) struct PositionPrompt {
    id: String,
    pub title: String,
    pub device: Option<String>,
    pub local: f64,
    pub remote: f64,
    finished: bool,
    resume: bool,
}

impl State {
    pub fn progress_sync_enabled(&self) -> bool {
        !self.progress.saved.disabled
    }

    pub fn set_progress_sync(&mut self, enabled: bool, _tx: &mut Tx) {
        if enabled == self.progress_sync_enabled() {
            return;
        }
        self.progress.saved.disabled = !enabled;
        self.progress.generation += 1;
        self.progress.busy = false;
        self.progress.last = None;
        self.progress.checks.clear();
        self.progress.failed.clear();
        self.progress.prompt = None;
        self.progress.play = None;
        for entry in self.progress.saved.books.values_mut() {
            entry.pending = false;
            entry.mark = None;
        }
        self.flush_storage();
        if enabled {
            self.check_current_position();
        }
    }

    pub(super) fn forget_positions(&mut self, source: &str) {
        let prefix = format!("{source}:");
        self.progress
            .saved
            .books
            .retain(|id, _| !id.starts_with(&prefix));
        self.progress.checks.retain(|id| !id.starts_with(&prefix));
        if self
            .progress
            .saved
            .last_book
            .as_ref()
            .is_some_and(|id| id.starts_with(&prefix))
        {
            self.progress.saved.last_book = None;
        }
        self.dismiss_position();
    }

    pub(super) fn restore_position(&self, book: &mut Book) {
        if let Some(entry) = self.progress.saved.books.get(&book.id) {
            entry.local.apply(book);
        } else if !self.progress_sync_enabled() {
            book.position = 0.0;
            book.finished = false;
        }
    }

    pub(super) fn sync_explicit_progress(&mut self, id: String, position: f64, finished: bool) {
        let Some(mut book) = self.book(&id).cloned() else {
            return;
        };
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
            self.store_point(&book, point, Some(finished));
        }
    }

    pub(super) fn sync_progress(&mut self, now: f64, force: bool) {
        let Some(book) = self.player.book() else {
            return;
        };
        if book.source_kind == SourceKind::Demo {
            return;
        }
        let position = self.player.position();
        let local = book.source_kind == SourceKind::Local || !self.progress_sync_enabled();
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
        } else {
            if self.progress.saved.last_book.as_ref() != Some(&book.id) {
                self.progress.saved.last_book = Some(book.id.clone());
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
        let entry = self
            .progress
            .saved
            .books
            .entry(book.id.clone())
            .or_insert_with(|| Entry::new(book));
        let replay = point.finished && !crate::model::reached_end(point.seconds, book.duration);
        entry.local = point;
        if enabled && (!replay || mark.is_some()) {
            entry.pending = !point.matches(entry.baseline) || mark.is_some();
            entry.mark = mark.or(entry.mark);
        }
        self.progress.failed.retain(|id| id != &book.id);
        self.save_preferences();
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
        self.progress.play = Some((id.to_owned(), at));
        true
    }

    fn request_position(&mut self, book: &Book) -> bool {
        if book.source_kind != SourceKind::Server
            || !self.progress_sync_enabled()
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
        self.progress.failed.retain(|id| id != &book.id);
        self.pump_progress();
        true
    }

    pub(super) fn flush_progress(&mut self) {
        self.progress.failed.clear();
        self.pump_progress();
    }

    fn pump_progress(&mut self) {
        if self.progress.busy || !self.progress_sync_enabled() || !self.network_status.online() {
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let id = self.progress.checks.pop_front().or_else(|| {
            self.progress
                .saved
                .books
                .iter()
                .find(|(id, entry)| entry.pending && !self.progress.failed.contains(id))
                .map(|(id, _)| id.clone())
        });
        let Some(id) = id else { return };
        let Some((source, remote_id)) = id.split_once(':') else {
            return;
        };
        let Some(client) = self.client_for(source).filter(|_| {
            self.server_sources
                .iter()
                .any(|s| s.id == source && s.enabled)
        }) else {
            self.progress.failed.push(id);
            self.pump_progress();
            return;
        };
        let Some(snapshot) = self.progress.saved.books.get(&id).cloned() else {
            return;
        };
        let generation = self.progress.generation;
        let remote_id = remote_id.to_owned();
        self.progress.busy = background("compare-progress", async move {
            let result = client.read_position(&remote_id).await;
            let mut device = None;
            let result = match result {
                Ok((seconds, finished, updated)) => {
                    let remote = Point {
                        seconds: seconds.clamp(0.0, snapshot.duration),
                        finished: finished || crate::model::reached_end(seconds, snapshot.duration),
                    };
                    if snapshot.conflict(remote) && updated != 0 {
                        device = client.listening_device(&remote_id, seconds, updated).await;
                    }
                    Ok(remote)
                }
                Err(err) => Err(err),
            };
            handle.update_if(move |state, tx| {
                if generation != state.progress.generation {
                    return false;
                }
                state.progress.busy = false;
                if state.progress.saved.books.contains_key(&id) {
                    match result {
                        Ok(remote) => state.compare_position(id, remote, device, tx),
                        Err(_) => {
                            state.progress.failed.push(id.clone());
                            state.finish_check(&id, tx);
                        }
                    }
                }
                state.pump_progress();
                true
            });
        });
    }

    fn compare_position(&mut self, id: String, remote: Point, device: Option<String>, tx: &mut Tx) {
        let entry = &self.progress.saved.books[&id];
        if entry.conflict(remote) {
            let loaded = self.is_loaded(&id);
            let local = if loaded {
                self.player.position()
            } else {
                entry.local.seconds
            };
            let resume = loaded && self.player.is_playing();
            if resume {
                self.player.pause();
            }
            self.progress.prompt = Some(PositionPrompt {
                id,
                title: entry.title.clone(),
                device,
                local,
                remote: remote.seconds,
                finished: remote.finished,
                resume,
            });
            self.progress.busy = true;
            return;
        }
        if entry.pending && !remote.matches(entry.local) {
            self.send_position(id.clone());
        } else if let Some(entry) = self.progress.saved.books.get_mut(&id) {
            entry.baseline = remote;
            entry.pending = false;
            entry.mark = None;
            self.save_preferences();
        }
        self.finish_check(&id, tx);
    }

    fn send_position(&mut self, id: String) {
        let Some((source, remote_id)) = id.split_once(':') else {
            return;
        };
        let (Some(handle), Some(client)) = (self.handle.clone(), self.client_for(source)) else {
            return;
        };
        let remote_id = remote_id.to_owned();
        let entry = self.progress.saved.books[&id].clone();
        let generation = self.progress.generation;
        self.progress.busy = background("progress", async move {
            let result = client
                .sync_progress(&remote_id, entry.local.seconds, entry.duration, entry.mark)
                .await;
            handle.update_if(move |state, tx| {
                if generation != state.progress.generation {
                    return false;
                }
                state.progress.busy = false;
                if let Some(current) = state.progress.saved.books.get_mut(&id) {
                    if result.is_ok() {
                        current.baseline = entry.local;
                        current.pending = !current.local.matches(entry.local);
                        if current.mark == entry.mark {
                            current.mark = None;
                        }
                        state.save_preferences();
                    } else {
                        state.progress.failed.push(id);
                        state.toast(crate::t!("toast.progress_save_failed"), tx);
                    }
                }
                state.pump_progress();
                true
            });
        });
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
                self.play_checked(&id, at, tx);
            }
        }
    }

    pub(crate) fn position_prompt(&self) -> Option<&PositionPrompt> {
        self.progress.prompt.as_ref()
    }

    pub(crate) fn dismiss_position(&mut self) {
        if let Some(prompt) = self.progress.prompt.take() {
            self.progress.failed.push(prompt.id);
            self.progress.busy = false;
        }
        self.progress.play = None;
        self.pump_progress();
    }

    pub(crate) fn resolve_position(&mut self, use_remote: bool, tx: &mut Tx) {
        let Some(prompt) = self.progress.prompt.take() else {
            return;
        };
        self.progress.busy = false;
        let id = prompt.id;
        let Some(entry) = self.progress.saved.books.get_mut(&id) else {
            return;
        };
        entry.baseline = Point {
            seconds: prompt.remote,
            finished: prompt.finished,
        };
        entry.pending = !use_remote;
        if use_remote {
            entry.local = entry.baseline;
            entry.mark = None;
        } else {
            entry.local.seconds = prompt.local;
        }
        let point = entry.local;
        self.save_preferences();
        if self.is_loaded(&id) && use_remote {
            self.player.seek(point.seconds);
        }
        if let Some((source, _)) = id.split_once(':')
            && let Some(books) = self.source_books.get_mut(source)
            && let Some(book) = books.iter_mut().find(|book| book.id == id)
        {
            point.apply(book);
        }
        if let Some(&idx) = self.book_index.get(&id) {
            point.apply(&mut Arc::make_mut(&mut self.books)[idx]);
        }
        if let Some(detail) = self.detail_cache.get_mut(&id) {
            point.apply(detail);
        }
        if let Some((target, at)) = &mut self.progress.play
            && target == &id
            && use_remote
        {
            *at = Some(point.seconds);
        }
        if prompt.resume && self.progress.play.is_none() {
            self.resume_checked(tx);
        }
        self.finish_check(&id, tx);
        self.pump_progress();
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
}
