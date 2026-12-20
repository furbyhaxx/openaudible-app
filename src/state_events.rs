use hobel::Tx;
use std::collections::{HashMap, HashSet};

use super::State;
use super::progress::{Entry, Point};
use crate::api::Client;
use crate::api::events::{EventNotice, EventSubscription, RemoteProgress, ServerEvent};
use crate::model::Book;
use crate::sources::{SourceStatus, tag_server_book};

const INITIAL_BACKOFF_SECS: f64 = 2.0;
const MAX_BACKOFF_SECS: f64 = 30.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EventStatus {
    #[default]
    Idle,
    Connecting,
    Live,
    Reconnecting,
    AuthFailed,
}

#[derive(Clone, Copy, PartialEq)]
struct SeenProgress {
    point: Point,
    last_update: u64,
}

struct ActiveSubscription {
    generation: u64,
    handle: EventSubscription,
    connected: bool,
}

#[derive(Default)]
pub(super) struct EventSync {
    subs: HashMap<String, ActiveSubscription>,
    generations: HashMap<String, u64>,
    retry_due: HashMap<String, (u64, f64)>,
    auth_failed: HashSet<String>,
    needs_reconcile: HashSet<String>,
    last_progress: HashMap<String, SeenProgress>,
    pub(super) events_applied: u64,
    pub(super) reconnect_refreshes: u64,
}

impl EventSync {
    fn next_generation(&mut self, source_id: &str) -> u64 {
        let next = self.generations.entry(source_id.to_owned()).or_insert(0);
        *next += 1;
        *next
    }

    fn is_current(&self, source_id: &str, generation: u64) -> bool {
        self.subs
            .get(source_id)
            .is_some_and(|sub| sub.generation == generation)
    }

    fn status(&self, source_id: &str) -> EventStatus {
        if self.auth_failed.contains(source_id) {
            EventStatus::AuthFailed
        } else if let Some(sub) = self.subs.get(source_id) {
            if sub.connected {
                EventStatus::Live
            } else {
                EventStatus::Connecting
            }
        } else if self.retry_due.contains_key(source_id) {
            EventStatus::Reconnecting
        } else {
            EventStatus::Idle
        }
    }
}

impl State {
    pub fn event_status(&self, source_id: &str) -> EventStatus {
        self.events.status(source_id)
    }

    pub fn events_applied_count(&self) -> u64 {
        self.events.events_applied
    }

    pub fn event_reconciles_count(&self) -> u64 {
        self.events.reconnect_refreshes
    }

    #[cfg(test)]
    pub(super) fn current_event_generation(&self, source_id: &str) -> Option<u64> {
        self.events.subs.get(source_id).map(|sub| sub.generation)
    }

    fn source_eligible_for_events(&self, source_id: &str) -> bool {
        !self.demo_scene
            && !self.demo_mode
            && self.network_status.online()
            && self
                .server_sources
                .iter()
                .any(|s| s.id == source_id && s.enabled)
            && self.server_sessions.contains_key(source_id)
            && !self.events.auth_failed.contains(source_id)
    }

    pub(super) fn sync_event_subscriptions(&mut self, tx: &mut Tx) {
        if self.demo_scene
            || self.demo_mode
            || self.ui_dispatcher().is_none()
            || !self.network_status.online()
        {
            self.stop_all_events();
            return;
        }

        let eligible: Vec<String> = self
            .server_sources
            .iter()
            .filter(|s| self.source_eligible_for_events(&s.id))
            .map(|s| s.id.clone())
            .collect();

        let active_ids: Vec<String> = self.events.subs.keys().cloned().collect();
        for id in active_ids {
            if !eligible.iter().any(|e| e == &id) {
                self.stop_source_events(&id);
            }
        }
        self.events
            .retry_due
            .retain(|id, _| eligible.iter().any(|e| e == id));

        for id in eligible {
            if !self.events.subs.contains_key(&id) && !self.events.retry_due.contains_key(&id) {
                self.start_source_events(&id, tx);
            }
        }
    }

    pub(super) fn stop_source_events(&mut self, source_id: &str) {
        self.events.next_generation(source_id);
        self.events.retry_due.remove(source_id);
        if let Some(sub) = self.events.subs.remove(source_id) {
            sub.handle.close();
        }
    }

    pub(super) fn stop_all_events(&mut self) {
        let ids: Vec<String> = self
            .events
            .subs
            .keys()
            .chain(self.events.retry_due.keys())
            .cloned()
            .collect();
        for id in ids {
            self.stop_source_events(&id);
        }
        self.events.needs_reconcile.clear();
    }

    pub(super) fn clear_source_events(&mut self, source_id: &str) {
        self.stop_source_events(source_id);
        self.events.auth_failed.remove(source_id);
        self.events.needs_reconcile.remove(source_id);
        let prefix = format!("{source_id}:");
        self.events
            .last_progress
            .retain(|id, _| !id.starts_with(&prefix));
    }

    pub(super) fn on_server_catalog_refreshed(&mut self, source_id: &str, tx: &mut Tx) {
        self.events.auth_failed.remove(source_id);
        self.events.needs_reconcile.remove(source_id);
        self.events.retry_due.remove(source_id);
        self.stale_server_sources.remove(source_id);
        self.clear_missing_server_covers(Some(source_id));
        self.sync_active_player_metadata(Some(source_id));
        self.attach_active_artwork();
        self.sync_event_subscriptions(tx);
    }

    pub(super) fn poll_events(&mut self, now: f64, tx: &mut Tx) -> bool {
        if self.events.retry_due.is_empty()
            || !self.network_status.online()
            || self.demo_mode
            || self.demo_scene
        {
            return false;
        }
        let ready: Vec<String> = self
            .events
            .retry_due
            .iter()
            .filter_map(|(id, (_, due))| (*due <= now).then(|| id.clone()))
            .collect();
        if ready.is_empty() {
            return false;
        }
        let mut changed = false;
        for id in ready {
            if self.source_eligible_for_events(&id) && !self.events.subs.contains_key(&id) {
                self.start_source_events(&id, tx);
                changed = true;
            } else {
                self.events.retry_due.remove(&id);
            }
        }
        changed
    }

    fn start_source_events(&mut self, source_id: &str, tx: &mut Tx) {
        let Some(handle) = self.ui_dispatcher() else {
            return;
        };
        let Some(session) = self.server_sessions.get(source_id).cloned() else {
            return;
        };
        let Ok(client) = Client::authorized(&session) else {
            return;
        };
        if let Some(old) = self.events.subs.remove(source_id) {
            old.handle.close();
        }
        let generation = self.events.next_generation(source_id);
        let sid = source_id.to_owned();
        let cb_handle = handle.clone();
        let Some(sub) = client.subscribe_events(move |notice| {
            let sid = sid.clone();
            cb_handle.clone().update_if(move |state, tx| {
                state.handle_event_notice(&sid, generation, notice, tx)
            });
        }) else {
            return;
        };
        self.events.subs.insert(
            source_id.to_owned(),
            ActiveSubscription {
                generation,
                handle: sub,
                connected: false,
            },
        );
        let _ = tx;
    }
    pub(super) fn handle_event_notice(
        &mut self,
        source_id: &str,
        generation: u64,
        notice: EventNotice,
        tx: &mut Tx,
    ) -> bool {
        if !self.events.is_current(source_id, generation) {
            return false;
        }
        if !self.source_eligible_for_events(source_id) {
            self.stop_source_events(source_id);
            return true;
        }
        match notice {
            EventNotice::Connected => {
                self.events.retry_due.remove(source_id);
                if let Some(sub) = self.events.subs.get_mut(source_id) {
                    sub.connected = true;
                }
                if (self.events.needs_reconcile.remove(source_id)
                    || self.stale_server_sources.contains(source_id))
                    && !self.source_requests.contains_key(source_id)
                {
                    self.refresh_server_source(source_id, tx);
                    self.events.reconnect_refreshes += 1;
                }
                true
            }
            EventNotice::Events(batch) => {
                let mut changed = false;
                for event in batch {
                    changed |= self.apply_server_event(source_id, event, tx);
                }
                changed
            }
            EventNotice::AuthFailed(_) => {
                self.stop_source_events(source_id);
                self.events.auth_failed.insert(source_id.to_owned());
                self.events.needs_reconcile.remove(source_id);
                self.source_statuses.insert(
                    source_id.to_owned(),
                    SourceStatus::Error(crate::t!("toast.sign_in_reconnect").into()),
                );
                self.toast(crate::t!("toast.sign_in_reconnect"), tx);
                true
            }
            EventNotice::Disconnected => {
                self.events.next_generation(source_id);
                if let Some(sub) = self.events.subs.remove(source_id) {
                    sub.handle.close();
                }
                self.events.needs_reconcile.insert(source_id.to_owned());
                let attempts = self
                    .events
                    .retry_due
                    .get(source_id)
                    .map_or(0, |(n, _)| *n)
                    .saturating_add(1);
                let delay = (INITIAL_BACKOFF_SECS * 2f64.powi((attempts - 1).min(4) as i32))
                    .min(MAX_BACKOFF_SECS);
                let due = tx.clock() + delay;
                self.events
                    .retry_due
                    .insert(source_id.to_owned(), (attempts, due));
                tx.wake_at(due);
                true
            }
        }
    }

    pub(super) fn reconcile_catalog_progress(&mut self, book: &Book) {
        let remote = Point::from_book(book);
        self.events.last_progress.insert(
            book.id.clone(),
            SeenProgress {
                point: remote,
                last_update: book.last_listened_at,
            },
        );
        let playing_this = self.is_loaded(&book.id) && self.player.is_playing();
        if let Some(entry) = self.progress.saved.books.get_mut(&book.id) {
            if !entry.pending
                && entry.mark.is_none()
                && entry.local.matches(entry.baseline)
                && !playing_this
                && !remote.matches(entry.baseline)
            {
                entry.baseline = remote;
                entry.local = remote;
                entry.refresh_pending();
            }
        }
    }

    pub fn apply_server_event(&mut self, source_id: &str, event: ServerEvent, tx: &mut Tx) -> bool {
        let Some(cfg) = self
            .server_sources
            .iter()
            .find(|s| s.id == source_id && s.enabled)
            .cloned()
        else {
            return false;
        };

        match event {
            ServerEvent::ItemsAdded(items) => {
                let mut changed = false;
                for item in items {
                    if !item_matches_library(
                        item.library_id.as_deref(),
                        item.media_type.as_deref(),
                        cfg.library_id.as_deref(),
                    ) || item.is_missing
                        || item.is_invalid
                    {
                        continue;
                    }
                    let mut book = tag_server_book(item.book, source_id, &cfg.name);
                    if let Some(existing) = self
                        .source_books
                        .get_mut(source_id)
                        .and_then(|books| books.iter_mut().find(|b| b.id == book.id))
                    {
                        if book_metadata_eq(existing, &book) {
                            continue;
                        }
                        apply_metadata_preserving_progress(existing, &book);
                        changed = true;
                    } else {
                        if self.progress_sync_enabled()
                            && let Some(prog) = &item.progress
                        {
                            let pos = prog.current_time.clamp(0.0, book.duration);
                            book.position = pos;
                            book.finished =
                                prog.is_finished || crate::model::reached_end(pos, book.duration);
                            book.last_listened_at = prog.last_update;
                            self.events.last_progress.insert(
                                book.id.clone(),
                                SeenProgress {
                                    point: Point::from_book(&book),
                                    last_update: prog.last_update,
                                },
                            );
                        }
                        self.restore_position(&mut book);
                        self.source_books
                            .entry(source_id.to_owned())
                            .or_default()
                            .push(book);
                        changed = true;
                    }
                }
                if changed {
                    self.update_ready_count(source_id);
                    self.rebuild_merged_catalog();
                    self.events.events_applied += 1;
                }
                changed
            }
            ServerEvent::ItemsUpdated(items) => {
                let mut changed = false;
                let mut updated_details: Vec<Book> = Vec::new();
                for item in items {
                    if !item_matches_library(
                        item.library_id.as_deref(),
                        item.media_type.as_deref(),
                        cfg.library_id.as_deref(),
                    ) {
                        continue;
                    }
                    let mut book = tag_server_book(item.book, source_id, &cfg.name);
                    if let Some(existing) = self
                        .source_books
                        .get_mut(source_id)
                        .and_then(|books| books.iter_mut().find(|b| b.id == book.id))
                    {
                        if book_metadata_eq(existing, &book) {
                            continue;
                        }
                        apply_metadata_preserving_progress(existing, &book);
                        updated_details.push(existing.clone());
                        changed = true;
                    } else if !item.is_missing && !item.is_invalid {
                        self.restore_position(&mut book);
                        self.source_books
                            .entry(source_id.to_owned())
                            .or_default()
                            .push(book);
                        changed = true;
                    }
                }
                for updated in updated_details {
                    let visible = self.library_id(&updated.id).to_owned();
                    for key in [updated.id.as_str(), visible.as_str()] {
                        if let Some(detail) = self.detail_cache.get_mut(key) {
                            apply_metadata_preserving_progress(detail, &updated);
                        }
                        if updated.has_cover {
                            self.covers_missing.remove(key);
                        }
                    }
                }
                if changed {
                    self.update_ready_count(source_id);
                    self.rebuild_merged_catalog();
                    self.sync_active_player_metadata(Some(source_id));
                    self.attach_active_artwork();
                    self.events.events_applied += 1;
                }
                changed
            }
            ServerEvent::ItemsRemoved(removed) => {
                let mut changed = false;
                for rem in removed {
                    if rem.library_id.as_deref().is_some_and(|lib| {
                        cfg.library_id
                            .as_deref()
                            .is_some_and(|wanted| lib != wanted)
                    }) {
                        continue;
                    }
                    let full_id = format!("{source_id}:{}", rem.id);
                    if let Some(list) = self.source_books.get_mut(source_id) {
                        let before = list.len();
                        list.retain(|b| b.id != full_id);
                        if list.len() != before {
                            changed = true;
                            self.detail_cache.remove(&full_id);
                            self.progress.prompts.retain(|p| p.id != full_id);
                            self.events.last_progress.remove(&full_id);
                        }
                    }
                }
                if changed {
                    self.update_ready_count(source_id);
                    self.rebuild_merged_catalog();
                    self.events.events_applied += 1;
                }
                changed
            }
            ServerEvent::ProgressUpdated(updates) => {
                if !self.progress_sync_enabled() {
                    return false;
                }
                let mut changed = false;
                for upd in updates {
                    changed |= self.reconcile_remote_progress(source_id, upd, tx);
                }
                changed
            }
            ServerEvent::SessionClosed(_) | ServerEvent::LibraryScanFinished { .. } => false,
        }
    }

    fn reconcile_remote_progress(
        &mut self,
        source_id: &str,
        upd: RemoteProgress,
        tx: &mut Tx,
    ) -> bool {
        let full_id = format!("{source_id}:{}", upd.library_item_id);
        let Some(source_book) = self
            .source_books
            .get(source_id)
            .and_then(|books| books.iter().find(|b| b.id == full_id))
            .cloned()
        else {
            return false;
        };
        let duration = source_book.duration.max(upd.duration);
        let clamped = upd.current_time.clamp(0.0, duration);
        let remote = Point {
            seconds: clamped,
            finished: upd.is_finished || crate::model::reached_end(clamped, duration),
        };
        if let Some(seen) = self.events.last_progress.get(&full_id) {
            if seen.point.matches(remote)
                && (upd.last_update == 0 || upd.last_update <= seen.last_update)
            {
                return false;
            }
            if upd.last_update != 0 && upd.last_update < seen.last_update {
                return false;
            }
        }
        self.events.last_progress.insert(
            full_id.clone(),
            SeenProgress {
                point: remote,
                last_update: upd.last_update,
            },
        );

        let loaded = self.is_loaded(&full_id);
        let playing = loaded && self.player.is_playing();
        let live_point = if loaded {
            Some(Point {
                seconds: self.player.position(),
                finished: self.is_finished(&full_id),
            })
        } else {
            None
        };

        if let Some(entry) = self.progress.saved.books.get_mut(&full_id) {
            if let Some(live) = live_point
                && entry.mark.is_none()
                && (playing || !entry.local.matches(live))
            {
                entry.local = live;
                entry.refresh_pending();
            }
            if remote.matches(entry.baseline)
                || self
                    .progress
                    .last_sent
                    .get(&full_id)
                    .is_some_and(|sent| sent.matches(remote))
            {
                entry.baseline = remote;
                entry.refresh_pending();
                return false;
            }
            let has_local_work = entry.pending || entry.mark.is_some() || playing;
            if has_local_work {
                if entry.intent().is_some_and(|intent| remote.matches(intent))
                    || (entry.mark.is_none() && remote.matches(entry.local))
                {
                    entry.baseline = remote;
                    if entry.intent().is_some_and(|intent| remote.matches(intent)) {
                        entry.mark = None;
                    }
                    entry.refresh_pending();
                    self.save_preferences();
                    return false;
                }
                self.compare_position(full_id, remote, upd.device_name, tx);
                self.events.events_applied += 1;
                return true;
            }
            entry.baseline = remote;
            entry.local = remote;
            entry.refresh_pending();
            self.apply_point_timestamp(&full_id, remote, upd.last_update);
            if loaded {
                self.player.seek(remote.seconds);
            }
            self.save_preferences();
            self.events.events_applied += 1;
            return true;
        }

        let source_point = Point::from_book(&source_book);
        if let Some(live) = live_point
            && (playing || !live.matches(source_point))
        {
            if remote.matches(live) {
                let mut entry = Entry::new(&source_book);
                entry.baseline = remote;
                entry.local = remote;
                self.progress.saved.books.insert(full_id, entry);
                return false;
            }
            let mut entry = Entry::new(&source_book);
            entry.baseline = source_point;
            entry.local = live;
            entry.refresh_pending();
            self.progress.saved.books.insert(full_id.clone(), entry);
            self.compare_position(full_id, remote, upd.device_name, tx);
            self.events.events_applied += 1;
            return true;
        }

        if remote.matches(source_point) && upd.last_update <= source_book.last_listened_at {
            return false;
        }

        let mut entry = Entry::new(&source_book);
        entry.baseline = remote;
        entry.local = remote;
        self.progress.saved.books.insert(full_id.clone(), entry);
        self.apply_point_timestamp(&full_id, remote, upd.last_update);
        if loaded {
            self.player.seek(remote.seconds);
        }
        self.save_preferences();
        self.events.events_applied += 1;
        true
    }

    fn update_ready_count(&mut self, source_id: &str) {
        if matches!(
            self.source_statuses.get(source_id),
            Some(SourceStatus::Ready { .. })
        ) {
            let count = self.source_books.get(source_id).map_or(0, Vec::len);
            self.source_statuses
                .insert(source_id.to_owned(), SourceStatus::Ready { count });
            self.server_catalog_counts
                .insert(source_id.to_owned(), count);
            self.update_last_online_catalog_count();
        }
    }
}

fn item_matches_library(
    event_library: Option<&str>,
    media_type: Option<&str>,
    wanted_library: Option<&str>,
) -> bool {
    if media_type.is_some_and(|mt| mt != "book") {
        return false;
    }
    match (event_library, wanted_library) {
        (Some(got), Some(wanted)) => got == wanted,
        _ => true,
    }
}

fn book_metadata_eq(a: &Book, b: &Book) -> bool {
    a.title == b.title
        && a.author == b.author
        && a.authors == b.authors
        && a.narrators == b.narrators
        && a.series_entries == b.series_entries
        && a.narrator == b.narrator
        && a.description == b.description
        && a.series == b.series
        && a.genres == b.genres
        && a.year == b.year
        && a.language == b.language
        && a.ebook_only == b.ebook_only
        && (a.duration - b.duration).abs() < 0.01
        && a.has_cover == b.has_cover
        && a.chapter_count == b.chapter_count
        && a.added_at == b.added_at
        && (b.chapters.is_empty()
            || (a.chapters.len() == b.chapters.len()
                && a.chapters.iter().zip(&b.chapters).all(|(x, y)| {
                    x.title == y.title
                        && (x.start - y.start).abs() < 0.01
                        && (x.end - y.end).abs() < 0.01
                })))
}

fn apply_metadata_preserving_progress(target: &mut Book, incoming: &Book) {
    target.title.clone_from(&incoming.title);
    target.author.clone_from(&incoming.author);
    target.authors.clone_from(&incoming.authors);
    target.narrators.clone_from(&incoming.narrators);
    target.series_entries.clone_from(&incoming.series_entries);
    target.narrator.clone_from(&incoming.narrator);
    target.description.clone_from(&incoming.description);
    target.series.clone_from(&incoming.series);
    target.genres.clone_from(&incoming.genres);
    target.year.clone_from(&incoming.year);
    target.language.clone_from(&incoming.language);
    target.ebook_only = incoming.ebook_only;
    target.duration = incoming.duration;
    target.has_cover = incoming.has_cover;
    target.chapter_count = incoming.chapter_count;
    target.added_at = incoming.added_at;
    if !incoming.chapters.is_empty() {
        target.chapters.clone_from(&incoming.chapters);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::events::EventItem;
    use crate::sources::{ServerSourceConfig, SourceKind};
    use hobel::test::TestApp;

    fn sample_book(id: &str, title: &str, duration: f64) -> Book {
        let mut book = crate::model::demo_books().remove(0);
        book.id = id.into();
        book.remote_id = Some(id.into());
        book.source_id = String::new();
        book.source_name = String::new();
        book.source_kind = SourceKind::Server;
        book.title = title.into();
        book.duration = duration;
        book.position = 0.0;
        book.finished = false;
        book.last_listened_at = 0;
        book
    }

    fn connected_app() -> TestApp<State> {
        let mut state = State::default();
        state.onboarding.open = false;
        state.server_sources.push(ServerSourceConfig {
            auth_kind: crate::sources::ServerAuthKind::Password,
            user_context: None,
            media_type: "book".into(),
            id: "srv-1".into(),
            name: "ABS".into(),
            server: "http://abs".into(),
            username: "qa-a".into(),
            library_id: Some("lib-1".into()),
            library_name: Some("Audiobooks".into()),
            enabled: true,
        });
        state.server_sessions.insert(
            "srv-1".into(),
            crate::model::AuthSession {
                refresh_token: None,
                is_admin: Default::default(),
                server: "http://abs".into(),
                username: "qa-a".into(),
                token: "tok".into(),
            },
        );
        let b1 = tag_server_book(sample_book("b1", "Book One", 300.0), "srv-1", "ABS");
        let b2 = tag_server_book(sample_book("b2", "Book Two", 300.0), "srv-1", "ABS");
        state.source_books.insert("srv-1".into(), vec![b1, b2]);
        state
            .source_statuses
            .insert("srv-1".into(), SourceStatus::Ready { count: 2 });
        state.rebuild_merged_catalog();
        let mut app = TestApp::phone(state, crate::spec().view);
        app.settle();
        app
    }

    #[test]
    fn duplicate_events_coalesce_to_one_change_and_preserve_local_edits() {
        let mut app = connected_app();

        // User starts playing b1 and moves locally to 42s (unsent).
        app.runtime_mut().update(|s, _tx| {
            let b1 = s.book("srv-1:b1").unwrap().clone();
            s.player.load_demo(b1, 0.0, true);
            s.player.seek(42.0);
            s.sync_progress(1.0, true);
        });

        // Client B adds b3, updates b2 progress, and deletes b2? First add b3 and update b2 progress.
        let b3_event = EventItem {
            library_id: Some("lib-1".into()),
            media_type: Some("book".into()),
            is_missing: false,
            is_invalid: false,
            book: sample_book("b3", "Book Three", 240.0),
            progress: None,
        };
        app.runtime_mut().update(move |s, tx| {
            assert!(s.apply_server_event(
                "srv-1",
                ServerEvent::ItemsAdded(vec![b3_event.clone()]),
                tx
            ));
            // Replay exact duplicate add -> no-op.
            assert!(!s.apply_server_event("srv-1", ServerEvent::ItemsAdded(vec![b3_event]), tx));

            let prog_b2 = RemoteProgress {
                library_item_id: "b2".into(),
                current_time: 95.0,
                duration: 300.0,
                is_finished: false,
                last_update: 5_000,
                device_name: Some("Browser".into()),
            };
            assert!(s.apply_server_event(
                "srv-1",
                ServerEvent::ProgressUpdated(vec![prog_b2.clone()]),
                tx
            ));
            // Replay exact duplicate progress -> no-op.
            assert!(!s.apply_server_event(
                "srv-1",
                ServerEvent::ProgressUpdated(vec![prog_b2]),
                tx
            ));
        });

        assert_eq!(app.state().books.len(), 3);
        assert_eq!(app.state().book("srv-1:b2").unwrap().position, 95.0);
        assert_eq!(app.state().events_applied_count(), 2);

        // Client B sends conflicting progress on actively playing b1 (180s vs local 42s).
        // Local work must NOT be overwritten; conflict prompt opens instead.
        app.runtime_mut().update(|s, tx| {
            let prog_b1 = RemoteProgress {
                library_item_id: "b1".into(),
                current_time: 180.0,
                duration: 300.0,
                is_finished: false,
                last_update: 6_000,
                device_name: Some("Phone".into()),
            };
            assert!(s.apply_server_event(
                "srv-1",
                ServerEvent::ProgressUpdated(vec![prog_b1.clone()]),
                tx
            ));
            // Replaying duplicate conflict event does not apply again.
            assert!(!s.apply_server_event(
                "srv-1",
                ServerEvent::ProgressUpdated(vec![prog_b1]),
                tx
            ));
        });
        assert!((app.state().player.position() - 42.0).abs() < 0.01);
        assert!(app.state().position_prompt().is_some());
        assert_eq!(app.state().events_applied_count(), 3);

        // Client B deletes b3 -> removed once, duplicate remove is no-op.
        app.runtime_mut().update(|s, tx| {
            let rem = crate::api::events::RemovedItem {
                id: "b3".into(),
                library_id: Some("lib-1".into()),
            };
            assert!(s.apply_server_event(
                "srv-1",
                ServerEvent::ItemsRemoved(vec![rem.clone()]),
                tx
            ));
            assert!(!s.apply_server_event("srv-1", ServerEvent::ItemsRemoved(vec![rem]), tx));
        });
        assert_eq!(app.state().books.len(), 2);
        assert!(app.state().book("srv-1:b3").is_none());
        assert_eq!(app.state().events_applied_count(), 4);
    }

    #[test]
    fn disabled_sync_ignores_progress_events_and_sign_out_clears_subscription_state() {
        let mut app = connected_app();
        app.runtime_mut().update(|s, tx| {
            s.set_progress_sync(false, tx);
            let prog = RemoteProgress {
                library_item_id: "b2".into(),
                current_time: 120.0,
                duration: 300.0,
                is_finished: true,
                last_update: 10_000,
                device_name: None,
            };
            assert!(!s.apply_server_event("srv-1", ServerEvent::ProgressUpdated(vec![prog]), tx));
        });
        let b2 = app.state().book("srv-1:b2").unwrap();
        assert_eq!(b2.position, 0.0);
        assert!(!b2.finished);

        // Sign out clears event state and rejects late callbacks with stale generation.
        app.runtime_mut().update(|s, tx| {
            s.request_sign_out("srv-1");
            s.confirm_account_action(tx);
            assert_eq!(s.event_status("srv-1"), EventStatus::Idle);
            assert!(!s.handle_event_notice("srv-1", 999, EventNotice::Connected, tx));
        });
    }

    #[test]
    fn reconnect_catalog_refresh_reconciles_clean_entries_without_clobbering_pending() {
        let mut app = connected_app();
        // b1 has pending local progress 50s; b2 is clean at baseline 0s.
        app.runtime_mut().update(|s, _tx| {
            let b1 = s.book("srv-1:b1").unwrap().clone();
            s.player.load_demo(b1, 0.0, false);
            s.player.seek(50.0);
            s.sync_progress(1.0, true);
            let mut b2 = s.book("srv-1:b2").unwrap().clone();
            b2.position = 10.0;
            let entry_b2 = Entry::new(&b2);
            s.progress.saved.books.insert(b2.id.clone(), entry_b2);
        });

        // Simulate missed server changes reconciled during apply_server_catalog on reconnect.
        let mut srv_b1 = sample_book("b1", "Book One", 300.0);
        srv_b1.position = 120.0;
        let mut srv_b2 = sample_book("b2", "Book Two", 300.0);
        srv_b2.position = 88.0;
        srv_b2.last_listened_at = 9_999;

        app.runtime_mut().update(|s, _| {
            let b1 = tag_server_book(srv_b1, "srv-1", "ABS");
            let b2 = tag_server_book(srv_b2, "srv-1", "ABS");
            s.reconcile_catalog_progress(&b1);
            s.reconcile_catalog_progress(&b2);
            let mut b1_copy = b1;
            let mut b2_copy = b2;
            s.restore_position(&mut b1_copy);
            s.restore_position(&mut b2_copy);
            assert_eq!(b1_copy.position, 50.0, "pending local edit preserved");
            assert_eq!(
                b2_copy.position, 88.0,
                "clean entry reconciled on reconnect"
            );
        });
    }

    #[test]
    fn disconnect_schedules_bounded_backoff_and_auth_failed_stops_without_spinning() {
        let mut app = connected_app();
        app.runtime_mut().update(|s, tx| {
            let gen1 = s.events.next_generation("srv-1");
            insert_dummy_sub(&mut s.events, "srv-1", gen1);
            assert_eq!(s.event_status("srv-1"), EventStatus::Connecting);
            assert!(s.handle_event_notice("srv-1", gen1, EventNotice::Connected, tx));
            assert_eq!(s.event_status("srv-1"), EventStatus::Live);

            // Unexpected disconnect moves to Reconnecting and marks needs_reconcile.
            assert!(s.handle_event_notice("srv-1", gen1, EventNotice::Disconnected, tx));
            assert_eq!(s.event_status("srv-1"), EventStatus::Reconnecting);
            assert!(s.events.needs_reconcile.contains("srv-1"));
            let (_, due1) = s.events.retry_due["srv-1"];
            assert!((due1 - (tx.clock() + INITIAL_BACKOFF_SECS)).abs() < 0.1);

            // AuthFailed stops immediately and sets Error status without retry.
            let gen2 = s.events.next_generation("srv-1");
            insert_dummy_sub(&mut s.events, "srv-1", gen2);
            assert!(s.handle_event_notice(
                "srv-1",
                gen2,
                EventNotice::AuthFailed("Invalid token".into()),
                tx
            ));
            assert_eq!(s.event_status("srv-1"), EventStatus::AuthFailed);
            assert!(!s.events.retry_due.contains_key("srv-1"));
            assert!(matches!(
                s.source_statuses.get("srv-1"),
                Some(SourceStatus::Error(_))
            ));

            // Catalog refresh clears AuthFailed and needs_reconcile.
            s.on_server_catalog_refreshed("srv-1", tx);
            assert_ne!(s.event_status("srv-1"), EventStatus::AuthFailed);
            assert!(!s.events.needs_reconcile.contains("srv-1"));
        });
    }

    #[test]
    fn live_abs_events_subscribe_reconcile_and_unsubscribe() {
        let Ok(password) = std::env::var("OPENAUDIBLE_TEST_PASSWORD") else {
            return;
        };
        if password.is_empty() {
            return;
        }
        let server = std::env::var("OPENAUDIBLE_TEST_SERVER").unwrap();
        let username = std::env::var("OPENAUDIBLE_TEST_USERNAME").unwrap();
        let (username, password) = std::env::var("OA_QA_B_USERNAME")
            .and_then(|u| std::env::var("OA_QA_B_PASSWORD").map(|p| (u, p)))
            .unwrap_or((username, password));
        let wanted = std::env::var("OPENAUDIBLE_TEST_SERVER_LIBRARY").ok();

        let (account, library, books) = pollster::block_on(async {
            let acc = Client::new(&server)
                .unwrap()
                .login(&username, &password)
                .await
                .unwrap();
            let c = Client::authorized(&acc.session).unwrap();
            let lib = c
                .fetch_libraries()
                .await
                .unwrap()
                .into_iter()
                .find(|l| {
                    l.media_type == "book" && wanted.as_ref().is_none_or(|name| &l.name == name)
                })
                .unwrap();
            let mut b = c.fetch_library_items(&lib.id).await.unwrap();
            b.retain(|book| book.duration > 25.0);
            if let Some(book) = b.first() {
                c.sync_progress(&book.id, book.duration, book.duration, Some(true))
                    .await
                    .unwrap();
                assert!(c.read_position(&book.id).await.unwrap().1);
                c.sync_progress(&book.id, 12.0, book.duration, Some(false))
                    .await
                    .unwrap();
                let (position, finished, _) = c.read_position(&book.id).await.unwrap();
                assert_eq!((position, finished), (12.0, false));
            }
            for book in b.iter().take(2) {
                c.sync_progress(&book.id, 0.0, book.duration, Some(false))
                    .await
                    .unwrap();
            }
            let acc = c.authorize().await.unwrap();
            (acc, lib, b)
        });
        assert!(books.len() >= 2);
        let client_b = Client::authorized(&account.session).unwrap();

        let mut state = State::default();
        state.onboarding.open = false;
        let srv_id =
            state.add_server_source_from_catalog("Live QA".into(), account, library, books);
        let book_a_id = state.books[0].id.clone();
        let book_b_id = state.books[1].id.clone();
        let remote_a = state.book(&book_a_id).unwrap().remote_id.clone().unwrap();
        let remote_b = state.book(&book_b_id).unwrap().remote_id.clone().unwrap();
        let dur_a = state.book(&book_a_id).unwrap().duration;
        let dur_b = state.book(&book_b_id).unwrap().duration;

        let mut app = TestApp::phone(state, crate::spec().view);
        app.settle();

        // Play book A locally at 7s (unsent) while listening to real ABS events.
        app.runtime_mut().update(|s, _tx| {
            let book_a = s.book(&book_a_id).unwrap().clone();
            s.player.load_demo(book_a, 0.0, true);
            s.player.seek(7.0);
            s.sync_progress(1.0, true);
        });

        let (tx, rx) = std::sync::mpsc::channel::<EventNotice>();
        let sub = client_b
            .subscribe_events(move |notice| {
                let _ = tx.send(notice);
            })
            .unwrap();

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        let mut connected = false;
        while std::time::Instant::now() < deadline {
            if let Ok(EventNotice::Connected) =
                rx.recv_timeout(std::time::Duration::from_millis(200))
            {
                connected = true;
                break;
            }
        }
        assert!(connected, "expected live ABS Socket.IO init");

        // Client B updates book B progress to 19.0s on the real ABS server.
        pollster::block_on(client_b.sync_progress(&remote_b, 19.0, dur_b, Some(false))).unwrap();

        let mut applied_b = false;
        let mut last_b_events = Vec::new();
        let ev_deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while std::time::Instant::now() < ev_deadline {
            if let Ok(EventNotice::Events(evs)) =
                rx.recv_timeout(std::time::Duration::from_millis(200))
            {
                let mut did_b = false;
                app.runtime_mut().update(|s, tx| {
                    for ev in &evs {
                        did_b |= s.apply_server_event(&srv_id, ev.clone(), tx);
                    }
                });
                last_b_events = evs;
                if did_b && (app.state().book(&book_b_id).unwrap().position - 19.0).abs() < 0.5 {
                    applied_b = true;
                    break;
                }
            }
        }
        assert!(applied_b, "book B should reflect live ABS progress event");
        assert!(
            (app.state().player.position() - 7.0).abs() < 0.1,
            "playing book A local edit must stay intact"
        );

        // Replaying the exact same live server event batch produces zero extra changes.
        let count_before_replay = app.state().events_applied_count();
        let replay_srv = srv_id.clone();
        app.runtime_mut().update(move |s, tx| {
            for ev in last_b_events {
                assert!(!s.apply_server_event(&replay_srv, ev, tx));
            }
        });
        assert_eq!(app.state().events_applied_count(), count_before_replay);

        // Client B updates book A remotely while Client A is playing it at 7.0s -> conflict prompt, no overwrite.
        pollster::block_on(client_b.sync_progress(&remote_a, 24.0, dur_a, Some(false))).unwrap();
        let mut got_conflict = false;
        let conflict_deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while std::time::Instant::now() < conflict_deadline {
            if let Ok(EventNotice::Events(evs)) =
                rx.recv_timeout(std::time::Duration::from_millis(200))
            {
                app.runtime_mut().update(|s, tx| {
                    for ev in evs {
                        s.apply_server_event(&srv_id, ev, tx);
                    }
                });
                if app.state().position_prompt().is_some() {
                    got_conflict = true;
                    break;
                }
            }
        }
        assert!(
            got_conflict,
            "conflicting live event on playing book must open PositionPrompt"
        );
        assert!((app.state().player.position() - 7.0).abs() < 0.1);

        // Restore book A and B back to 0.0 on the QA lab server, then close subscription.
        let _ = pollster::block_on(client_b.sync_progress(&remote_a, 0.0, dur_a, Some(false)));
        let _ = pollster::block_on(client_b.sync_progress(&remote_b, 0.0, dur_b, Some(false)));
        sub.close();
        // Verify revoked/bad token triggers AuthFailed from real ABS server.
        let (bad_tx, bad_rx) = std::sync::mpsc::channel::<EventNotice>();
        let bad_client = Client::authorized(&crate::model::AuthSession {
            refresh_token: None,
            is_admin: Default::default(),
            server,
            username,
            token: "invalid.token.here".into(),
        })
        .unwrap();
        let bad_sub = bad_client
            .subscribe_events(move |notice| {
                let _ = bad_tx.send(notice);
            })
            .unwrap();
        let mut got_auth_failed = false;
        let bad_deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < bad_deadline {
            if let Ok(EventNotice::AuthFailed(_)) =
                bad_rx.recv_timeout(std::time::Duration::from_millis(200))
            {
                got_auth_failed = true;
                break;
            }
        }
        assert!(got_auth_failed, "invalid token must trigger AuthFailed");
        bad_sub.close();
    }

    fn insert_dummy_sub(events: &mut EventSync, source_id: &str, generation: u64) {
        let client = Client::authorized(&crate::model::AuthSession {
            refresh_token: None,
            is_admin: Default::default(),
            server: "http://127.0.0.1:1".into(),
            username: "qa".into(),
            token: "t".into(),
        })
        .unwrap();
        let sub = client.subscribe_events(|_| {}).unwrap();
        sub.close();
        events.subs.insert(
            source_id.into(),
            ActiveSubscription {
                generation,
                handle: sub,
                connected: false,
            },
        );
    }
}
