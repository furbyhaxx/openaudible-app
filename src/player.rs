#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

use hobel::{MediaControls, Player, PlayerState, Waker};

use crate::api::{Client, PlaySession};
use crate::local::LocalTrack;
use crate::model::{Book, Bookmark, SleepTimer};

#[path = "player_local.rs"]
mod local;
#[path = "player_media.rs"]
mod media;

pub use local::{local_track_at, resolve_local_track_path};
use media::{PollOutcome, poll_player, track_at, track_position};

pub const RATES: [f32; 6] = [0.7, 1.0, 1.2, 1.5, 1.7, 2.0];
pub const MIN_RATE: f32 = 0.5;
pub const MAX_RATE: f32 = 3.5;

pub fn normalize_rate(rate: f32) -> f32 {
    if !rate.is_finite() {
        return 1.0;
    }
    let clamped = rate.clamp(MIN_RATE, MAX_RATE);
    (clamped * 20.0).round() / 20.0
}

pub(super) enum Source {
    Demo,
    Live {
        client: Client,
        session: PlaySession,
        track: usize,
        player: Player,
    },
    Local {
        tracks: Vec<LocalTrack>,
        track: usize,
        player: Player,
    },
}

enum Transport {
    Paused,
    Playing { clock: f64 },
}

#[derive(Clone, Copy)]
enum Timer {
    Off,
    Minutes { minutes: u32, due: f64 },
    Chapters { count: u32, end: f64 },
    Book { end: f64 },
}

pub(super) struct Active {
    pub(super) book: Book,
    pub(super) source: Source,
    transport: Transport,
    timer: Timer,
    pub(super) position: f64,
    pub(super) last_chapter: Option<usize>,
    pub(super) artwork: Option<Vec<u8>>,
}

/// What one poll changed: the play state, sleep timer, chapter or error (`status`), whether
/// the position crossed a whole second, and whether the sleep timer just stopped playback
/// (`slept`, which also keeps the queue from starting the next book).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tick {
    pub status: bool,
    pub second: bool,
    pub slept: bool,
}

/// How often the sleep-timer watchdog asks for a poll while a timer runs. Frames are not
/// drawn on a locked screen, so the timer cannot rely on them.
#[cfg(not(target_arch = "wasm32"))]
const WATCHDOG_INTERVAL: Duration = Duration::from_millis(500);

pub struct PlaybackController {
    pub(super) active: Option<Active>,
    pub(super) controls: MediaControls,
    wake: Option<Waker>,
    /// Alive while the watchdog thread should keep polling; dropping it stops the thread.
    watchdog: Option<Arc<()>>,
    pub rate: f32,
    pub skip: (u32, u32),
    pub error: Option<String>,
    failed_track: Option<LocalTrack>,
    /// Downloaded and cached server tracks; a stored track plays from disk instead of the network.
    pub(crate) files: crate::downloads::Store,
}

impl Default for PlaybackController {
    fn default() -> Self {
        Self {
            active: None,
            controls: MediaControls::new("OpenAudible"),
            wake: None,
            watchdog: None,
            rate: 1.0,
            skip: (15, 30),
            error: None,
            failed_track: None,
            files: crate::downloads::Store::default(),
        }
    }
}

impl PlaybackController {
    pub fn setup(&mut self, wake: Waker) {
        self.controls = MediaControls::new("OpenAudible");
        self.controls.set_waker(wake.clone());
        self.wake = Some(wake);
    }

    /// The local file whose playback just failed with a decode-type error, once.
    pub fn take_failed_track(&mut self) -> Option<LocalTrack> {
        self.failed_track.take()
    }

    pub fn book(&self) -> Option<&Book> {
        self.active.as_ref().map(|active| &active.book)
    }

    pub fn position(&self) -> f64 {
        self.active.as_ref().map_or(0.0, |active| active.position)
    }

    pub fn is_playing(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| matches!(active.transport, Transport::Playing { .. }))
    }

    pub fn sleep_timer(&self) -> SleepTimer {
        match self.active.as_ref().map(|active| &active.timer) {
            Some(Timer::Minutes { minutes, .. }) => SleepTimer::Minutes(*minutes),
            Some(Timer::Chapters { count, .. }) => SleepTimer::EndOfChapters(*count),
            Some(Timer::Book { .. }) => SleepTimer::EndOfBook,
            _ => SleepTimer::Off,
        }
    }

    pub fn sleep_timer_remaining(&self, now: f64) -> Option<f64> {
        let active = self.active.as_ref()?;
        match active.timer {
            Timer::Off => None,
            Timer::Minutes { due, .. } => Some((due - now).max(0.0)),
            Timer::Chapters { end, .. } | Timer::Book { end } => {
                Some(((end - active.position).max(0.0)) / f64::from(self.rate.max(0.1)))
            }
        }
    }

    pub fn chapter_index(&self) -> Option<usize> {
        self.active
            .as_ref()
            .and_then(|active| active.book.chapter_at(active.position))
    }

    pub fn chapter_bounds(&self) -> Option<(f64, f64)> {
        let active = self.active.as_ref()?;
        let index = active.book.chapter_at(active.position)?;
        let ch = &active.book.chapters[index];
        Some((ch.start, ch.end.max(ch.start + 1.0)))
    }

    /// The book being streamed from a server: its tracks and the index playing now.
    pub fn streaming(&self) -> Option<(&Book, &[crate::api::AudioTrack], usize)> {
        let active = self.active.as_ref()?;
        match &active.source {
            Source::Live { session, track, .. } => {
                Some((&active.book, &session.audio_tracks, *track))
            }
            _ => None,
        }
    }

    /// Moves the playing stream onto its just-downloaded file at the same position, so the
    /// rest of the track no longer depends on the network. Returns whether it switched.
    pub fn adopt_cached(&mut self, book_id: &str, track_index: usize) -> bool {
        let Some(active) = &self.active else { return false };
        let Source::Live { session, track, .. } = &active.source else { return false };
        if active.book.id != book_id || *track != track_index {
            return false;
        }
        let Some(path) = self.files.cached_track(book_id, track_index) else { return false };
        let offset = session.audio_tracks[track_index].start_offset;
        let playing = self.is_playing();
        let position = self.position();
        let Ok(replacement) = self.open_local_path(&path.to_string_lossy(), (position - offset).max(0.0))
        else {
            return false;
        };
        if playing {
            replacement.play();
        }
        if let Some(Active { source: Source::Live { player, .. }, .. }) = &mut self.active {
            *player = replacement;
        }
        true
    }

    pub fn just_finished(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| !self.is_playing() && a.book.duration > 0.0 && a.position >= a.book.duration)
    }

    pub fn load_demo(&mut self, book: Book, now: f64, play: bool) {
        let position = resume_position(&book);
        self.activate(book, Source::Demo, position, now, play);
    }

    pub fn play_book(
        &mut self,
        book: Book,
        client: Client,
        session: PlaySession,
        position: Option<f64>,
        now: f64,
    ) -> Result<(), crate::api::Error> {
        let position = position
            .unwrap_or_else(|| resume_position(&book))
            .clamp(0.0, book.duration);
        let track = track_at(&session, position);
        let player = self.open_track(&book.id, &client, &session, track, position)?;
        self.activate(
            book,
            Source::Live {
                client,
                session,
                track,
                player,
            },
            position,
            now,
            true,
        );
        Ok(())
    }

    pub fn play_local_book(
        &mut self,
        book: Book,
        tracks: Vec<LocalTrack>,
        resolved_path: String,
        track_index: usize,
        position: Option<f64>,
        now: f64,
    ) -> Result<(), String> {
        if tracks.is_empty() {
            return Err("This local audiobook has no playable audio files.".into());
        }
        let position = position
            .unwrap_or_else(|| resume_position(&book))
            .clamp(0.0, book.duration.max(0.0));
        let track = track_index.min(tracks.len() - 1);
        let offset = tracks[track].start_offset;
        let player = self.open_local_path(&resolved_path, (position - offset).max(0.0))?;
        self.activate(
            book,
            Source::Local {
                tracks,
                track,
                player,
            },
            position,
            now,
            true,
        );
        Ok(())
    }

    fn activate(&mut self, book: Book, source: Source, position: f64, now: f64, play: bool) {
        self.error = None;
        self.failed_track = None;
        // A clock timer belongs to the listener, not to one book, so it survives the queue
        // moving on; chapter and book timers end with their book.
        let timer = match self.active.as_ref().map(|active| active.timer) {
            Some(timer @ Timer::Minutes { .. }) => timer,
            _ => Timer::Off,
        };
        self.active = Some(Active {
            book,
            source,
            position,
            transport: Transport::Paused,
            timer,
            artwork: None,
            last_chapter: None,
        });
        if play {
            self.play(now);
        }
        self.publish_metadata();
        self.sync_watchdog();
    }

    /// Keeps a background thread polling while a sleep timer runs: a locked screen draws no
    /// frames, so without it a timer would only take effect once the screen is unlocked.
    fn sync_watchdog(&mut self) {
        let needed = self.is_playing()
            && self
                .active
                .as_ref()
                .is_some_and(|active| !matches!(active.timer, Timer::Off));
        if !needed {
            self.watchdog = None;
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.watchdog.is_none()
            && let Some(wake) = self.wake.clone()
        {
            let token = Arc::new(());
            let alive = Arc::downgrade(&token);
            let spawned = std::thread::Builder::new()
                .name("sleep-timer".into())
                .spawn(move || {
                    loop {
                        std::thread::sleep(WATCHDOG_INTERVAL);
                        if alive.strong_count() == 0 {
                            break;
                        }
                        wake();
                    }
                });
            if spawned.is_ok() {
                self.watchdog = Some(token);
            }
        }
    }

    pub fn stop(&mut self) {
        self.active = None;
        self.error = None;
        self.watchdog = None;
        self.controls.stop();
    }

    pub fn toggle_play(&mut self, now: f64) {
        if self.is_playing() {
            self.pause();
        } else {
            self.play(now);
        }
    }

    pub fn play(&mut self, now: f64) {
        if self.is_playing() || self.active.is_none() {
            return;
        }
        if self
            .book()
            .is_some_and(|book| book.duration > 0.0 && self.position() >= book.duration)
        {
            self.seek(0.0);
        }
        if let Some(active) = &mut self.active {
            if let Some(player) = active.source.player() {
                player.play();
            }
            active.transport = Transport::Playing { clock: now };
        }
        self.publish_status();
        self.sync_watchdog();
    }

    pub fn pause(&mut self) {
        if let Some(active) = &mut self.active {
            if let Some(player) = active.source.player() {
                if !player.is_seeking() && matches!(player.state(), PlayerState::Playing) {
                    active.position = track_position(&active.source)
                        .unwrap_or(active.position)
                        .min(active.book.duration.max(active.position));
                }
                player.pause();
            }
            active.transport = Transport::Paused;
            self.publish_status();
            self.sync_watchdog();
        }
    }

    pub fn seek(&mut self, position: f64) {
        if !position.is_finite() {
            return;
        }
        let Some(active) = &self.active else { return };
        let position = position.clamp(0.0, active.book.duration.max(0.0));
        let playing = self.is_playing();
        let previous_chapter = self.chapter_index();
        let replacement = match &active.source {
            Source::Live {
                client,
                session,
                track,
                player,
            } => {
                let next = track_at(session, position);
                if next == *track {
                    player.seek((position - session.audio_tracks[next].start_offset).max(0.0));
                    None
                } else {
                    match self.open_track(&active.book.id, client, session, next, position) {
                        Ok(player) => Some((next, player)),
                        Err(error) => {
                            self.error = Some(error.to_string());
                            return;
                        }
                    }
                }
            }
            Source::Local {
                tracks,
                track,
                player,
            } => {
                let next = local_track_at(tracks, position);
                if next == *track {
                    player.seek((position - tracks[next].start_offset).max(0.0));
                    None
                } else {
                    match self.open_local_track(&tracks[next], position) {
                        Ok(player) => Some((next, player)),
                        Err(error) => {
                            self.error = Some(error);
                            return;
                        }
                    }
                }
            }
            Source::Demo => None,
        };
        let active = self.active.as_mut().expect("active playback");
        if let Some((next, replacement)) = replacement {
            if playing {
                replacement.play();
            }
            match &mut active.source {
                Source::Live { track, player, .. } | Source::Local { track, player, .. } => {
                    *track = next;
                    *player = replacement;
                }
                Source::Demo => {}
            }
        }
        active.position = position;
        if self.chapter_index() != previous_chapter {
            self.publish_metadata();
        }
        self.publish_status();
    }

    pub fn skip_back(&mut self) {
        self.seek(self.position() - f64::from(self.skip.0));
    }

    pub fn skip_forward(&mut self) {
        self.seek(self.position() + f64::from(self.skip.1));
    }

    pub fn set_skip(&mut self, skip: (u32, u32)) {
        self.skip = skip;
        self.controls
            .set_skip_intervals(f64::from(skip.0), f64::from(skip.1));
    }

    pub fn set_rate(&mut self, rate: f32) {
        let rate = normalize_rate(rate);
        self.rate = rate;
        if let Some(player) = self.active.as_ref().and_then(|a| a.source.player()) {
            player.set_rate(rate);
        }
        self.publish_status();
    }

    pub fn jump_to_chapter(&mut self, index: usize) {
        if let Some(chapter) = self.book().and_then(|book| book.chapters.get(index)) {
            self.seek(chapter.start);
        }
    }

    pub fn set_sleep_timer(&mut self, timer: SleepTimer, now: f64) {
        let index = self.chapter_index();
        if let Some(active) = &mut self.active {
            active.timer = match timer {
                SleepTimer::Off => Timer::Off,
                SleepTimer::Minutes(minutes) => {
                    let minutes = minutes.clamp(1, 24 * 60);
                    Timer::Minutes {
                        minutes,
                        due: now + f64::from(minutes) * 60.0,
                    }
                }
                SleepTimer::EndOfChapters(count) => {
                    let count = count.max(1);
                    let end = if active.book.chapters.is_empty() {
                        active.book.duration
                    } else {
                        let start_idx = index.unwrap_or(0);
                        let target_idx =
                            (start_idx + (count as usize).saturating_sub(1)).min(active.book.chapters.len() - 1);
                        active.book.chapters[target_idx].end
                    };
                    Timer::Chapters { count, end }
                }
                SleepTimer::EndOfBook => Timer::Book {
                    end: active.book.duration,
                },
            };
        }
        self.sync_watchdog();
    }

    pub fn add_bookmark(
        &self,
        title: impl Into<String>,
        note: impl Into<String>,
    ) -> Option<Bookmark> {
        let book = self.book()?;
        Some(Bookmark {
            library_item_id: book.id.clone(),
            time: self.position(),
            title: title.into(),
            note: note.into(),
        })
    }

    pub fn set_artwork(&mut self, id: &str, bytes: &[u8]) {
        if let Some(active) = &mut self.active
            && active.book.id == id
        {
            active.artwork = Some(bytes.to_vec());
            self.publish_metadata();
        }
    }

    pub fn next_wake(&self, now: f64) -> Option<f64> {
        let active = self.active.as_ref()?;
        let timer = match active.timer {
            Timer::Minutes { due, .. } => Some(due),
            _ => None,
        };
        if !self.is_playing()
            || active
                .source
                .player()
                .is_some_and(|player| player.state() == PlayerState::Loading)
        {
            return timer;
        }
        let due = now
            + ((active.position.floor() + 1.0 - active.position) / f64::from(self.rate)).max(0.05);
        Some(timer.map_or(due, |timer| timer.min(due)))
    }

    pub fn poll_tick(&mut self, now: f64) -> Tick {
        let before = (self.is_playing(), self.sleep_timer(), self.chapter_index());
        let second = self.position().floor();
        let previous_error = self.error.is_some();
        for action in self.controls.take_actions() {
            self.action(action, now);
        }
        let Some(active) = &mut self.active else {
            return Tick::default();
        };
        let mut track_end = None;
        let mut failed_reason = None;
        let mut failed_file = None;
        let mut pause_ready = false;
        if let Transport::Playing { clock } = &mut active.transport {
            match &active.source {
                Source::Demo => {
                    active.position = (active.position
                        + (now - *clock).max(0.0) * f64::from(self.rate))
                    .min(active.book.duration);
                    *clock = now;
                }
                Source::Live {
                    player,
                    session,
                    track,
                    ..
                } => {
                    let next_offset = session.audio_tracks.get(*track + 1).map(|t| t.start_offset);
                    match poll_player(player, &active.source, active.position, active.book.duration, next_offset) {
                        PollOutcome::Position(pos) => active.position = pos,
                        PollOutcome::Ended(next) => track_end = Some(next),
                        PollOutcome::PauseReady => pause_ready = true,
                        PollOutcome::Failed(msg) => failed_reason = Some(msg),
                        PollOutcome::None => {}
                    }
                }
                Source::Local {
                    player,
                    tracks,
                    track,
                } => {
                    let next_offset = tracks.get(*track + 1).map(|t| t.start_offset);
                    match poll_player(player, &active.source, active.position, active.book.duration, next_offset) {
                        PollOutcome::Position(pos) => active.position = pos,
                        PollOutcome::Ended(next) => track_end = Some(next),
                        PollOutcome::PauseReady => pause_ready = true,
                        PollOutcome::Failed(msg) => {
                            if crate::playable::is_unplayable_reason(&msg) {
                                failed_file = Some(tracks[*track].clone());
                            }
                            failed_reason = Some(msg);
                        }
                        PollOutcome::None => {}
                    }
                }
            }
        }
        if let Some(reason) = failed_reason {
            self.error = Some(reason);
            if let Some(file) = failed_file {
                self.failed_track = Some(file);
            }
            active.transport = Transport::Paused;
        } else if pause_ready {
            active.transport = Transport::Paused;
        }
        if let Some(next) = track_end {
            active.position = next.unwrap_or(active.book.duration);
        }
        let timer_end = match active.timer {
            Timer::Off => false,
            Timer::Minutes { due, .. } => now >= due,
            Timer::Chapters { end, .. } | Timer::Book { end } => active.position >= end,
        };
        if timer_end {
            if let Timer::Chapters { end, .. } | Timer::Book { end } = active.timer {
                active.position = end;
            }
            active.timer = Timer::Off;
        }
        let end = active.book.duration > 0.0 && active.position >= active.book.duration;
        let slept = timer_end && self.is_playing();
        if timer_end || (end && self.is_playing()) {
            let target = self.position();
            self.pause();
            if timer_end || end {
                self.seek(target);
            }
        } else if let Some(Some(next)) = track_end {
            self.seek(next);
        }
        if self
            .active
            .as_ref()
            .is_some_and(|active| active.last_chapter != self.chapter_index())
        {
            self.publish_metadata();
        }
        let after = (self.is_playing(), self.sleep_timer(), self.chapter_index());
        if before.0 != after.0 {
            self.publish_status();
        }
        self.sync_watchdog();
        Tick {
            status: before != after || previous_error != self.error.is_some(),
            second: second != self.position().floor(),
            slept,
        }
    }

    fn open_track(
        &self,
        book_id: &str,
        client: &Client,
        session: &PlaySession,
        track_index: usize,
        position: f64,
    ) -> Result<Player, crate::api::Error> {
        let track = &session.audio_tracks[track_index];
        if let Some(path) = self.files.cached_track(book_id, track_index) {
            return self
                .open_local_path(&path.to_string_lossy(), (position - track.start_offset).max(0.0))
                .map_err(crate::api::Error::from);
        }
        let stream = client.stream(&track.content_url)?;
        #[cfg(not(target_arch = "wasm32"))]
        let player = Player::request(stream.url)
            .header("Authorization", stream.authorization)
            .audio();
        #[cfg(target_arch = "wasm32")]
        let player = Player::audio(stream.url);
        if let Some(wake) = &self.wake {
            player.set_waker(wake.clone());
        }
        player.set_rate(self.rate);
        if position > track.start_offset {
            player.seek(position - track.start_offset);
        }
        Ok(player)
    }

    fn open_local_track(&self, track: &LocalTrack, position: f64) -> Result<Player, String> {
        let path = resolve_local_track_path(track)?;
        self.open_local_path(&path, (position - track.start_offset).max(0.0))
    }

    fn open_local_path(&self, path: &str, seek_secs: f64) -> Result<Player, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (path, seek_secs);
            Err("Local audio playback is not available in the browser.".into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let player = Player::audio(hobel::MediaSource::File(PathBuf::from(path)));
            if let Some(wake) = &self.wake {
                player.set_waker(wake.clone());
            }
            player.set_rate(self.rate);
            if seek_secs > 0.0 {
                player.seek(seek_secs);
            }
            Ok(player)
        }
    }
}

impl Source {
    pub(super) fn player(&self) -> Option<&Player> {
        match self {
            Self::Demo => None,
            Self::Live { player, .. } | Self::Local { player, .. } => Some(player),
        }
    }
}

/// Where playback starts: at the saved position, or from the beginning once the book was
/// heard to the end. A finished book replayed half-way resumes where the replay stopped.
fn resume_position(book: &Book) -> f64 {
    if crate::model::reached_end(book.position, book.duration) {
        0.0
    } else {
        book.position.clamp(0.0, book.duration.max(0.0))
    }
}
